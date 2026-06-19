//! deno_core: V8 plus a tokio-integrated event loop and the op/extension system, factored as an
//! embeddable Rust crate. It's the same V8 ssr_rs links — but where ssr_rs *seals* the isolate
//! (only `add_global_fn`), deno_core hands us the full `HandleScope`, the op system, and — the point
//! of this crate — the à-la-carte **host extensions** (`deno_web`/`deno_url`/`deno_crypto`/...). This
//! is the deno equivalent of mounting `boa_runtime` (capability matrix F17): bare deno_core ships
//! only `queueMicrotask` + a core console; the Web platform lives in extension crates you mount.
//!
//! We mount `deno_webidl` + `deno_console` + `deno_url` + `deno_web` + `deno_crypto` and a small
//! **bootstrap** extension (`rsh_runtime`) whose `esm_entry_point` installs each extension's exports
//! onto `globalThis` — deno_core registers the modules but does not wire globals (that is the
//! runtime's job; in real Deno it's `deno_runtime`'s bootstrap). The result: the SSR isolate has the
//! real Web platform (URL, TextEncoder, structuredClone, timers, crypto, streams, ...) instead of
//! pure-ECMAScript only. Timers/async resolve when the host drives `run_event_loop` (see `pump`).
//!
//! Version-lock (F16/F17): deno_core pins an exact `v8`, and the `deno_*` extension crates release in
//! lockstep with deno_core. The published extensions skipped deno_core 0.345/0.346, so we pin
//! **deno_core 0.344.1** — the newest version in the v8-135 window (unifies with ssr_rs 135.1.1 in one
//! workspace) that a full extension set targets. All extension versions are pinned in Cargo.toml.

use std::rc::Rc;
use std::sync::Arc;

use anyhow::{anyhow, Context as _};
use deno_core::error::ModuleLoaderError;
use deno_core::{
    resolve_import, v8, FastString, JsRuntime, ModuleLoadResponse, ModuleLoader, ModuleSource,
    ModuleSourceCode, ModuleSpecifier, ModuleType, PollEventLoopOptions, RequestedModuleType,
    ResolutionKind, RuntimeOptions,
};
use deno_web::{BlobStore, TimersPermission};
use host_core::{Bundle, RenderOutput, RenderRequest, SsrEngine};

/// Minimal module loader for runtime `import("data:...")`. deno_core loads extension ESM with an
/// internal loader during init; this one only sees *runtime* imports. It matters for two reasons:
/// `import()` of a `data:` URL becomes a real resolved module (so `dynamic import()` works), and —
/// more importantly — an *unhandled* "module loading is not supported" rejection is **fatal to
/// `run_event_loop`**: the suite's sync `dynamic import() parses` probe fires one, which would abort
/// the loop mid-pump and leave every timer/async probe unresolved. Supporting data: URLs removes it.
struct DataUrlModuleLoader;

impl ModuleLoader for DataUrlModuleLoader {
    fn resolve(
        &self,
        specifier: &str,
        referrer: &str,
        _kind: ResolutionKind,
    ) -> Result<ModuleSpecifier, ModuleLoaderError> {
        Ok(resolve_import(specifier, referrer)?)
    }

    fn load(
        &self,
        specifier: &ModuleSpecifier,
        _maybe_referrer: Option<&ModuleSpecifier>,
        _is_dyn_import: bool,
        _requested_module_type: RequestedModuleType,
    ) -> ModuleLoadResponse {
        let result = if specifier.scheme() == "data" {
            match decode_data_url(specifier.as_str()) {
                Some(src) => Ok(ModuleSource::new(
                    ModuleType::JavaScript,
                    ModuleSourceCode::String(FastString::from(src)),
                    specifier,
                    None,
                )),
                None => Err(ModuleLoaderError::NotFound),
            }
        } else {
            Err(ModuleLoaderError::NotFound)
        };
        ModuleLoadResponse::Sync(result)
    }
}

/// Decode a `data:[<mediatype>][;base64],<data>` URL body to JS source. Handles the percent-encoded
/// form the URL parser produces (e.g. `export%20default%201`); base64 data URLs aren't needed here.
fn decode_data_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("data:")?;
    let comma = rest.find(',')?;
    let (meta, data) = (&rest[..comma], &rest[comma + 1..]);
    if meta.rsplit(';').next() == Some("base64") {
        return None;
    }
    Some(percent_decode(data))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Allow-all permissions for the in-process host. The Web-platform ops gate a few capabilities
/// (high-resolution time now; network/file reads once `deno_fetch` is added) behind a permission
/// trait. In-process SSR trusts its own bundle, so we grant everything.
struct HostPermissions;

impl TimersPermission for HostPermissions {
    #[inline]
    fn allow_hrtime(&mut self) -> bool {
        true
    }
}

deno_core::extension!(
    rsh_runtime,
    // Load order: the bootstrap imports from each of these, so they must init first.
    deps = [deno_webidl, deno_console, deno_url, deno_web, deno_crypto],
    esm_entry_point = "ext:rsh_runtime/bootstrap.js",
    esm = ["bootstrap.js"],
    // The Web-platform ops borrow the permission object out of OpState; put it in place before any
    // JS (the bootstrap, then the bundle) can call `performance.now()` / a timer.
    state = |state| {
        state.put(HostPermissions);
    },
);

pub struct DenoEngine {
    // One persistent runtime, like engine-v8's persistent `Ssr`: the bundle is evaluated once in
    // `load` and the same isolate/global serves every render, so `globalThis.ssr_render` stays put.
    runtime: JsRuntime,
    // The deno_web timer ops register against a tokio reactor; that reactor must exist (the runtime's
    // context must be *entered*) whenever JS runs, not only while the loop is pumped — the probe
    // calls `setTimeout` from a plain render, outside any loop. So the engine owns one persistent
    // current-thread runtime: entered around every JS call (registration), driven by `pump` (firing).
    tokio_rt: tokio::runtime::Runtime,
}

impl Default for DenoEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DenoEngine {
    pub fn new() -> Self {
        let tokio_rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("build current-thread tokio runtime for the deno event loop");
        // Mounting the extensions evaluates their ESM at construction (no snapshot), and the
        // `rsh_runtime` entry point installs the Web globals. After `new`, the isolate already has
        // URL/TextEncoder/crypto/... — the bundle (and the probe) see a real Web platform. Build it
        // inside the tokio context in case an extension touches a reactor-backed op at init.
        let runtime = {
            let _guard = tokio_rt.enter();
            JsRuntime::new(RuntimeOptions {
                module_loader: Some(Rc::new(DataUrlModuleLoader)),
                extensions: vec![
                    deno_webidl::deno_webidl::init(),
                    deno_console::deno_console::init(),
                    deno_url::deno_url::init(),
                    deno_web::deno_web::init::<HostPermissions>(Arc::new(BlobStore::default()), None),
                    deno_crypto::deno_crypto::init(None),
                    rsh_runtime::init(),
                ],
                ..Default::default()
            })
        };
        Self { runtime, tokio_rt }
    }
}

impl DenoEngine {
    /// Drive the event loop to quiescence: timers fire, async ops (e.g. `crypto.subtle.digest`)
    /// resolve, and queued microtasks drain. This is the host loop the *bare* engines lack — what
    /// lets deno (alone among the embeddable engines) actually run `setTimeout`/`crypto.subtle` to
    /// completion. A sync SSR render needs none of this; the cost is paid only when async is in play.
    pub fn pump(&mut self) {
        let Self { runtime, tokio_rt } = self;
        let r = tokio_rt.block_on(runtime.run_event_loop(PollEventLoopOptions::default()));
        if let Err(e) = r {
            eprintln!("[deno pump] run_event_loop error: {e}");
        }
    }
}

impl SsrEngine for DenoEngine {
    fn name(&self) -> &'static str {
        "deno (deno_core)"
    }

    fn load(&mut self, bundle: &Bundle) -> anyhow::Result<()> {
        let source = bundle.source()?.into_owned();
        // Enter the tokio context: the bundle (or, in the probe, a later render) may register timers.
        let _guard = self.tokio_rt.enter();
        // Classic script (the bundle is an IIFE assigning globals), not an ES module — so no
        // module loader is needed; `execute_script` runs it and the IIFE sets globalThis.ssr_render.
        self.runtime
            .execute_script("bundle", source)
            .map_err(|e| anyhow!("deno_core: bundle eval failed: {e}"))?;
        Ok(())
    }

    fn render(&mut self, req: &RenderRequest) -> anyhow::Result<RenderOutput> {
        let props = serde_json::to_string(&req.props)?;
        // Timer/async ops invoked from JS register against the reactor — enter the context so a
        // `setTimeout` from inside the render (the probe's async-start) doesn't abort across the FFI.
        let _guard = self.tokio_rt.enter();
        let scope = &mut self.runtime.handle_scope();
        let context = scope.get_current_context();
        let global = context.global(scope);

        // Pass the props JSON as a real v8 string argument rather than interpolating it into source
        // — no escaping, and it matches how the other engines hand `ssr_render` its string.
        let key = v8::String::new(scope, "ssr_render").ok_or_else(|| anyhow!("deno: alloc failed"))?;
        let func: v8::Local<v8::Function> = global
            .get(scope, key.into())
            .ok_or_else(|| anyhow!("deno: globalThis.ssr_render missing"))?
            .try_into()
            .map_err(|_| anyhow!("deno: globalThis.ssr_render is not a function"))?;
        let recv: v8::Local<v8::Value> = v8::undefined(scope).into();
        let arg: v8::Local<v8::Value> = v8::String::new(scope, &props)
            .ok_or_else(|| anyhow!("deno: alloc props failed"))?
            .into();

        let tc = &mut v8::TryCatch::new(scope);
        let json = match func.call(tc, recv, &[arg]) {
            Some(v) => v.to_rust_string_lossy(tc),
            None => {
                let msg = match tc.exception() {
                    Some(e) => e.to_rust_string_lossy(tc),
                    None => "ssr_render threw".to_string(),
                };
                return Err(anyhow!("deno: ssr_render threw: {msg}"));
            }
        };

        serde_json::from_str(&json)
            .with_context(|| format!("deno: bundle did not return {{head, body}} JSON (got: {json:.200})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn bundle() -> Bundle {
        Bundle::Path(PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../app/dist/ssr/entry-server.js"
        )))
    }

    fn explorer_request() -> RenderRequest {
        RenderRequest {
            url: "/".into(),
            props: serde_json::json!({
                "viewport": { "cx": -0.6, "cy": 0.0, "scale": 0.0045, "maxIter": 300, "width": 900, "height": 600 },
                "image": "data:image/png;base64,iVBORw0KGgo=",
                "discoveries": [{
                    "id": 1, "name": "seahorse valley", "cx": -0.743, "cy": 0.131,
                    "scale": 0.00001, "maxIter": 500, "createdMs": 1_699_999_000_000u64,
                    "mine": true, "thumb": "data:image/png;base64,iVBORw0KGgo="
                }],
                "serverTimeMs": 1_700_000_000_000u64,
            }),
        }
    }

    #[test]
    fn renders_svelte_app_with_props() {
        let mut engine = DenoEngine::new();
        engine.load(&bundle()).expect("deno load bundle");
        let out = engine.render(&explorer_request()).expect("deno render");
        assert!(out.body.contains("Mandelbrot Explorer"), "body was:\n{}", out.body);
        assert!(out.body.contains("seahorse valley"), "props did not cross deno_core");
    }

    /// The mounted extensions installed the Web platform on globalThis — proving the bootstrap
    /// entry point ran. A bare deno_core (no extensions) has none of these.
    #[test]
    fn web_platform_globals_present() {
        let mut engine = DenoEngine::new();
        let probe = r#"
            JSON.stringify({
                url: new URL('https://a.com/p?x=1').searchParams.get('x'),
                enc: new TextEncoder().encode('hi').length,
                b64: btoa('hi'),
                clone: structuredClone({a:1}).a,
                uuid: /^[0-9a-f-]{36}$/.test(crypto.randomUUID()),
            })
        "#;
        engine
            .runtime
            .execute_script("probe", probe)
            .expect("web globals eval");
        // If any global were missing the eval above would have thrown; reaching here is the assertion.
    }
}

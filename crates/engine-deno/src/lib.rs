//! deno_core: V8 plus a tokio-integrated event loop and the op/extension system, factored as an
//! embeddable Rust crate. It's the same V8 ssr_rs links — but where ssr_rs *seals* the isolate
//! (only `add_global_fn`), deno_core hands us the full `HandleScope` and, crucially, the op system
//! (`#[op2]` fast-calls, `OpState`) and à-la-carte host extensions (`deno_web`/`deno_fetch`/
//! `deno_crypto`). That makes it the strongest base for both the Rust<->JS boundary (capability
//! matrix F15) and the host platform — V8's reach without Bun's bulk.
//!
//! v1 proves parity: it renders the same SSR contract synchronously (load bundle → call
//! `globalThis.ssr_render(propsJson)` → `{head, body}`). The event loop and op-backed host live
//! on top of this once parity holds.
//!
//! deno_core version-locks its v8 dependency, so the crate is pinned to the 0.342–0.345 line
//! where v8 resolves to `^135.1.0` and unifies with ssr_rs's 135.1.1 in one workspace (Cargo.toml).

use anyhow::{anyhow, Context as _};
use deno_core::{v8, JsRuntime, RuntimeOptions};
use host_core::{Bundle, RenderOutput, RenderRequest, SsrEngine};

pub struct DenoEngine {
    // One persistent runtime, like engine-v8's persistent `Ssr`: the bundle is evaluated once in
    // `load` and the same isolate/global serves every render, so `globalThis.ssr_render` stays put.
    runtime: JsRuntime,
}

impl Default for DenoEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DenoEngine {
    pub fn new() -> Self {
        // deno_core inits the V8 platform itself (once per process, internally). A bare runtime
        // with default options has the core ops but no host globals — exactly the pure-ECMAScript
        // surface the bundle targets (F9), same as QuickJS/Boa run it shim-free.
        Self {
            runtime: JsRuntime::new(RuntimeOptions::default()),
        }
    }
}

impl DenoEngine {
    /// Drain the microtask queue (Promise reactions). deno_core runs V8 with an *explicit*
    /// microtask policy — the event loop normally performs the checkpoint — so for a sync probe
    /// we drain it ourselves at the V8 level. This pumps microtasks only; timers and I/O need the
    /// full `run_event_loop` (tokio), which is the host-loop the bare engines lack by design.
    pub fn pump(&mut self) {
        let scope = &mut self.runtime.handle_scope();
        scope.perform_microtask_checkpoint();
    }
}

impl SsrEngine for DenoEngine {
    fn name(&self) -> &'static str {
        "deno (deno_core)"
    }

    fn load(&mut self, bundle: &Bundle) -> anyhow::Result<()> {
        let source = bundle.source()?.into_owned();
        // Classic script (the bundle is an IIFE assigning globals), not an ES module — so no
        // module loader is needed; `execute_script` runs it and the IIFE sets globalThis.ssr_render.
        self.runtime
            .execute_script("bundle", source)
            .map_err(|e| anyhow!("deno_core: bundle eval failed: {e}"))?;
        Ok(())
    }

    fn render(&mut self, req: &RenderRequest) -> anyhow::Result<RenderOutput> {
        let props = serde_json::to_string(&req.props)?;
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
}

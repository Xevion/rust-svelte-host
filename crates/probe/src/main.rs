//! Cross-engine capability harness. Feature-gated like the server (one engine per build), so
//! `just probe` runs it once per engine against the SAME `probes/suite.js` through the same
//! contract the SSR bundle uses (`globalThis.ssr_render` / the `SSR` entry object). It runs
//! the synchronous probe sweep, then the async sweep — kicking off promises/timers/IO, driving
//! the engine's job queue, and reading back what resolved. Emits one JSON object per engine
//! that `probes/aggregate.mjs` folds into the matrix.
//!
//! The async sweep is where the engines genuinely differ. A bare engine has the *language*
//! (promises, async/await) but no host *event loop*: nothing fires `.then` callbacks or timers
//! unless we pump. So we pump explicitly — QuickJS/Boa via their job queue, V8/ssr_rs by handing
//! back a Promise so its `render_to_string` busy-pumps the microtask queue. Timers and I/O have
//! no host facility at all on the bare engines, which is exactly the limit we're proving.

use host_core::{RenderRequest, SsrEngine};
use serde_json::{json, Value};

fn main() {
    // Uniform 16 MB stack so Boa's recursive interpreter doesn't overflow; harmless elsewhere.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
        .expect("spawn probe thread")
        .join()
        .expect("probe thread");
}

#[allow(dead_code)] // unused in the engine-less stub build
fn suite_path() -> std::path::PathBuf {
    std::env::var("RSH_PROBE")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../probes/suite.js").to_string())
        .into()
}

/// Call `ssr_render` with a phase object, parse the JSON payload the suite packs into `head`.
#[allow(dead_code)] // unused in the engine-less stub build
fn phase(engine: &mut dyn SsrEngine, props: Value) -> Value {
    let req = RenderRequest { url: "/probe".into(), props };
    match engine.render(&req) {
        Ok(out) => serde_json::from_str(&out.head).unwrap_or(Value::Null),
        Err(e) => json!({ "__error": e.to_string() }),
    }
}

fn emit(sync: Value, async_results: Value) {
    let doc = json!({ "engine": ENGINE_NAME, "sync": sync, "async": async_results });
    println!("{doc}");
}

#[cfg(all(feature = "quickjs", not(any(feature = "v8", feature = "boa"))))]
fn run() {
    let mut engine = engine_quickjs::QuickJsEngine::new().expect("quickjs init");
    engine.load(&host_core::Bundle::Path(suite_path())).expect("load suite");
    let sync = phase(&mut engine, json!({ "phase": "sync" }));
    phase(&mut engine, json!({ "phase": "async-start" }));
    engine.pump();
    let async_results = phase(&mut engine, json!({ "phase": "async-collect" }));
    emit(sync, async_results);
}

#[cfg(all(feature = "boa", not(any(feature = "v8", feature = "quickjs"))))]
fn run() {
    let mut engine = engine_boa::BoaEngine::new();
    engine.load(&host_core::Bundle::Path(suite_path())).expect("load suite");
    let sync = phase(&mut engine, json!({ "phase": "sync" }));
    phase(&mut engine, json!({ "phase": "async-start" }));
    engine.pump();
    let async_results = phase(&mut engine, json!({ "phase": "async-collect" }));
    emit(sync, async_results);
}

#[cfg(feature = "v8")]
fn run() {
    let mut engine = engine_v8::V8Engine::new();
    engine.load(&host_core::Bundle::Path(suite_path())).expect("load suite");
    let sync = phase(&mut engine, json!({ "phase": "sync" }));
    phase(&mut engine, json!({ "phase": "async-start" }));
    // No explicit pump: ssr_rs exposes no microtask hook, so the collect phase returns a
    // Promise and ssr_rs's render_to_string busy-pumps the queue until it resolves — which
    // also drains the start phase's queued microtasks. Persisting the isolate (see engine-v8)
    // is what makes the start phase's state survive into this call.
    let async_results = phase(&mut engine, json!({ "phase": "async-collect", "promise": true }));
    emit(sync, async_results);
}

#[cfg(all(feature = "deno", not(any(feature = "v8", feature = "quickjs", feature = "boa"))))]
fn run() {
    // deno_core is V8-based but, unlike ssr_rs, exposes a sync microtask pump — so it drives the
    // async sweep like QuickJS/Boa (pump, then collect), not via the Promise-return trick.
    let mut engine = engine_deno::DenoEngine::new();
    engine.load(&host_core::Bundle::Path(suite_path())).expect("load suite");
    let sync = phase(&mut engine, json!({ "phase": "sync" }));
    phase(&mut engine, json!({ "phase": "async-start" }));
    engine.pump();
    let async_results = phase(&mut engine, json!({ "phase": "async-collect" }));
    emit(sync, async_results);
}

#[cfg(all(
    feature = "stub",
    not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno"))
))]
fn run() {
    // No JS engine — the stub renders canned output. Emit an empty result so the aggregator can
    // show it as the no-engine baseline rather than failing.
    emit(json!([]), json!({}));
}

#[cfg(feature = "v8")]
const ENGINE_NAME: &str = "v8 (ssr_rs)";
#[cfg(all(feature = "quickjs", not(feature = "v8")))]
const ENGINE_NAME: &str = "quickjs (rquickjs)";
#[cfg(all(feature = "boa", not(any(feature = "v8", feature = "quickjs"))))]
const ENGINE_NAME: &str = "boa";
#[cfg(all(feature = "deno", not(any(feature = "v8", feature = "quickjs", feature = "boa"))))]
const ENGINE_NAME: &str = "deno (deno_core)";
#[cfg(all(
    feature = "stub",
    not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno"))
))]
const ENGINE_NAME: &str = "stub";

#[cfg(not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno", feature = "stub")))]
compile_error!("enable exactly one engine feature: stub | quickjs | boa | deno | v8");

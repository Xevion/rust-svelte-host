//! V8 via ssr_rs. Heaviest to compile; `!Send` (one isolate per thread). ssr_rs reads the object named by the entry
//! point (our Vite `output.name` is "SSR") and calls its render; `render_to_string(Some(json))`
//! forwards the props string, so props cross the boundary on this path too.

use std::sync::Once;

use anyhow::{anyhow, Context};
use host_core::{Bundle, RenderOutput, RenderRequest, SsrEngine};
use ssr_rs::Ssr;

static PLATFORM: Once = Once::new();

pub struct V8Engine {
    // One isolate, built once in `load` and reused across renders. ssr_rs's `Ssr<'static,
    // 'static>` is its documented persistent form; `render_to_string(&mut self)` is meant to
    // be called repeatedly. Re-creating it per render (the old path) threw away the heap and
    // any queued microtasks every call — a wrapper artifact, not a V8 limit. Persisting keeps
    // state across renders and lets V8's microtask queue drive promises.
    ssr: Option<Ssr<'static, 'static>>,
}

impl Default for V8Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl V8Engine {
    pub fn new() -> Self {
        // V8's platform must be initialized exactly once per process.
        PLATFORM.call_once(Ssr::create_platform);
        Self { ssr: None }
    }
}

impl SsrEngine for V8Engine {
    fn name(&self) -> &'static str {
        "v8 (ssr_rs)"
    }

    fn load(&mut self, bundle: &Bundle) -> anyhow::Result<()> {
        let source = bundle.source()?.into_owned();
        // `;SSR` reads the IIFE's global (Vite `output.name`); the bundle body runs once here.
        let ssr = Ssr::from(source, "SSR").map_err(|e| anyhow!("ssr_rs init failed: {e:?}"))?;
        self.ssr = Some(ssr);
        Ok(())
    }

    fn render(&mut self, req: &RenderRequest) -> anyhow::Result<RenderOutput> {
        let ssr = self.ssr.as_mut().context("v8: bundle not loaded")?;
        let props = serde_json::to_string(&req.props)?;
        let json = ssr
            .render_to_string(Some(props.as_str()))
            .map_err(|e| anyhow!("ssr_rs render failed: {e:?}"))?;
        serde_json::from_str(&json).with_context(|| {
            format!("v8: bundle did not return {{head, body}} JSON (got: {json:.200})")
        })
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
        let mut engine = V8Engine::new();
        engine.load(&bundle()).expect("v8 load bundle");
        let out = engine.render(&explorer_request()).expect("v8 render");
        // The gallery only renders if the discoveries array crossed ssr_rs.
        assert!(out.body.contains("Mandelbrot Explorer"), "body was:\n{}", out.body);
        assert!(out.body.contains("seahorse valley"), "props did not cross ssr_rs");
    }
}

/// Proof that `setTimeout` is host-provided, not a V8 (or ECMAScript) feature. The capability
/// probe reports `setTimeout` absent on the ssr_rs path — but that is because ssr_rs ships no
/// timer global and runs no event loop, NOT because V8 can't do timers. `setTimeout` has never
/// been part of V8; the embedder wires it (the HTML spec in browsers, libuv in Node, Bun's loop
/// in Bun). Here we link the same V8 ssr_rs uses, wire `setTimeout` in a few lines against the
/// raw `v8` crate, drive a trivial host loop, and watch V8 fire the callback.
#[cfg(test)]
mod v8_timers_are_host_wired {
    use std::cell::RefCell;

    thread_local! {
        // The host's timer queue. `setTimeout` pushes the JS callback here; the host loop below
        // drains it. This is the embedder's job — the same shape as Blink / libuv / Bun's loop.
        static TIMERS: RefCell<Vec<v8::Global<v8::Function>>> = const { RefCell::new(Vec::new()) };
    }

    // Non-capturing callback (V8 requires it); state lives in the thread-local queue.
    fn host_set_timeout(
        scope: &mut v8::HandleScope,
        args: v8::FunctionCallbackArguments,
        _rv: v8::ReturnValue<v8::Value>,
    ) {
        if let Ok(f) = v8::Local::<v8::Function>::try_from(args.get(0)) {
            let g = v8::Global::new(scope, f);
            TIMERS.with(|t| t.borrow_mut().push(g));
        }
    }

    #[test]
    fn host_wired_set_timeout_fires() {
        super::PLATFORM.call_once(ssr_rs::Ssr::create_platform);

        let isolate = &mut v8::Isolate::new(Default::default());
        let scope = &mut v8::HandleScope::new(isolate);
        let context = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, context);
        let global = context.global(scope);

        // Wire a host setTimeout onto the global. ~5 lines — this is all ssr_rs would need.
        let name = v8::String::new(scope, "setTimeout").unwrap();
        let func = v8::Function::new(scope, host_set_timeout).unwrap();
        global.set(scope, name.into(), func.into()).unwrap();

        // JS schedules a timer. The trailing expression reads `fired` straight after scheduling:
        // it must still be false, proving the callback did not run synchronously.
        let src = v8::String::new(
            scope,
            "globalThis.fired = false; setTimeout(function () { globalThis.fired = true; }, 0); globalThis.fired",
        )
        .unwrap();
        let script = v8::Script::compile(scope, src, None).unwrap();
        let before = script.run(scope).unwrap().boolean_value(scope);
        assert!(!before, "timer callback must not run until the host drives its loop");

        // The host event loop: drain the queue, invoking each stored callback. V8 runs the JS.
        let timers: Vec<_> = TIMERS.with(|t| t.borrow_mut().drain(..).collect());
        assert_eq!(timers.len(), 1, "setTimeout should have queued exactly one callback");
        let recv = v8::undefined(scope).into();
        for g in timers {
            let f = v8::Local::new(scope, g);
            f.call(scope, recv, &[]);
        }

        let key = v8::String::new(scope, "fired").unwrap();
        let fired = global.get(scope, key.into()).unwrap().boolean_value(scope);
        assert!(fired, "V8 ran the host-wired timer callback once the host drove its loop");
    }
}

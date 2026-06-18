//! QuickJS via rquickjs. Interpreter, no JIT, tiny footprint. Run shim-free, so this
//! path shows what QuickJS actually needs, not what we patched.
//! `.catch(&ctx)` turns an opaque `Error::Exception` into the real JS message + stack.

use anyhow::anyhow;
use host_core::{Bundle, RenderOutput, RenderRequest, SsrEngine};
use rquickjs::{CatchResultExt, Context, Function, Runtime};

pub struct QuickJsEngine {
    context: Context,
    // Context refcounts the runtime, but keep it owned so the runtime's lifetime is
    // unambiguously tied to the engine.
    _runtime: Runtime,
}

impl QuickJsEngine {
    pub fn new() -> anyhow::Result<Self> {
        let runtime = Runtime::new().map_err(|e| anyhow!("quickjs runtime init: {e}"))?;
        let context = Context::full(&runtime).map_err(|e| anyhow!("quickjs context init: {e}"))?;
        Ok(Self {
            context,
            _runtime: runtime,
        })
    }
}

impl QuickJsEngine {
    /// Drain the job queue (Promise reactions / microtasks). QuickJS schedules `.then`
    /// callbacks as "pending jobs"; nothing fires them unless the host pumps — there is no
    /// timer or I/O loop. Bounded so a runaway job can't hang a caller. This is the entire
    /// async story for a bare engine: microtasks run, but only because we drive them.
    pub fn pump(&mut self) {
        for _ in 0..100_000 {
            match self._runtime.execute_pending_job() {
                Ok(true) => continue,
                Ok(false) => break,
                Err(_) => continue,
            }
        }
    }
}

impl SsrEngine for QuickJsEngine {
    fn name(&self) -> &'static str {
        "quickjs (rquickjs)"
    }

    fn load(&mut self, bundle: &Bundle) -> anyhow::Result<()> {
        let source = bundle.source()?.into_owned();
        self.context.with(|ctx| {
            ctx.eval::<(), _>(source)
                .catch(&ctx)
                .map_err(|e| anyhow!("quickjs eval (bundle assigns globalThis.ssr_render): {e}"))
        })
    }

    fn render(&mut self, req: &RenderRequest) -> anyhow::Result<RenderOutput> {
        let props = serde_json::to_string(&req.props)?;
        let json = self.context.with(|ctx| -> anyhow::Result<String> {
            let render: Function = ctx
                .globals()
                .get("ssr_render")
                .catch(&ctx)
                .map_err(|e| anyhow!("quickjs get globalThis.ssr_render: {e}"))?;
            render
                .call((props,))
                .catch(&ctx)
                .map_err(|e| anyhow!("quickjs call ssr_render: {e}"))
        })?;
        serde_json::from_str(&json)
            .map_err(|e| anyhow!("quickjs: ssr_render returned non-{{head,body}} JSON: {e}"))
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
    fn renders_svelte_app_shim_free() {
        let mut engine = QuickJsEngine::new().expect("engine");
        engine.load(&bundle()).expect("load bundle");
        let out = engine.render(&explorer_request()).expect("render");
        // The bundle evals in a bare Context and the sync render, including the gallery's
        // hand-built URLs, needs no Web-API or async_hooks shim.
        assert!(out.body.contains("Mandelbrot Explorer"), "body was:\n{}", out.body);
        assert!(out.body.contains("seahorse valley"), "gallery did not render");
    }
}

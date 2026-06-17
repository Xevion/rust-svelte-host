//! Boa: a pure-Rust JS engine. No FFI, Send + Sync, interpreter-only.
//!
//! Renders Svelte 5 SSR against boa_engine git `main` (the 0.21.1 release aborts,
//! upstream #5351). Boa is a recursive tree-walking interpreter: the deeply-nested
//! compiled bundle overflows a default (~2 MB) thread stack and aborts via SIGABRT,
//! which catch_unwind cannot recover. So the host runs the engine on a large-stack
//! thread (>=4 MB; 8-16 MB for headroom). Context is !Send, so it lives on that thread.

use anyhow::anyhow;
use boa_engine::{js_string, Context, JsValue, Source};
use host_core::{Bundle, RenderOutput, RenderRequest, SsrEngine};

pub struct BoaEngine {
    context: Context,
}

impl Default for BoaEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl BoaEngine {
    pub fn new() -> Self {
        Self {
            context: Context::default(),
        }
    }
}

impl SsrEngine for BoaEngine {
    fn name(&self) -> &'static str {
        "boa"
    }

    fn load(&mut self, bundle: &Bundle) -> anyhow::Result<()> {
        let source = bundle.source()?;
        self.context
            .eval(Source::from_bytes(source.as_bytes()))
            .map_err(|e| anyhow!("boa: bundle eval failed: {e}"))?;
        Ok(())
    }

    fn render(&mut self, req: &RenderRequest) -> anyhow::Result<RenderOutput> {
        let props = serde_json::to_string(&req.props)?;
        let render = self
            .context
            .global_object()
            .get(js_string!("ssr_render"), &mut self.context)
            .map_err(|e| anyhow!("boa: lookup ssr_render: {e}"))?;
        let render = render
            .as_callable()
            .ok_or_else(|| anyhow!("boa: globalThis.ssr_render is not a function"))?
            .clone();
        let arg = JsValue::from(js_string!(props.as_str()));
        let result = render
            .call(&JsValue::undefined(), &[arg], &mut self.context)
            .map_err(|e| anyhow!("boa: ssr_render threw: {e}"))?;
        let json = result
            .to_string(&mut self.context)
            .map_err(|e| anyhow!("boa: result.toString: {e}"))?
            .to_std_string_escaped();
        serde_json::from_str(&json)
            .map_err(|e| anyhow!("boa: ssr_render did not return {{head, body}} JSON: {e}"))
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

    #[test]
    fn renders_svelte_app() {
        // Boa needs a large-stack thread (the module contract); spawning one here makes the
        // test reproducible without RUST_MIN_STACK. Context is !Send, so the engine is
        // created, loaded, and run entirely inside the thread.
        let out = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let mut engine = BoaEngine::new();
                engine.load(&bundle()).expect("boa load bundle");
                engine
                    .render(&RenderRequest {
                        url: "/".into(),
                        props: serde_json::json!({ "name": "Boa" }),
                    })
                    .expect("boa render")
            })
            .expect("spawn boa render thread")
            .join()
            .expect("boa render thread");
        assert!(out.body.contains("Hello Boa"), "body was:\n{}", out.body);
    }
}

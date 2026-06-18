//! V8 via ssr_rs. Heaviest to compile; `!Send` (one isolate per thread). ssr_rs reads the object named by the entry
//! point (our Vite `output.name` is "SSR") and calls its render; `render_to_string(Some(json))`
//! forwards the props string, so props cross the boundary on this path too.

use std::sync::Once;

use anyhow::{anyhow, Context};
use host_core::{Bundle, RenderOutput, RenderRequest, SsrEngine};
use ssr_rs::Ssr;

static PLATFORM: Once = Once::new();

pub struct V8Engine {
    source: Option<String>,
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
        Self { source: None }
    }
}

impl SsrEngine for V8Engine {
    fn name(&self) -> &'static str {
        "v8 (ssr_rs)"
    }

    fn load(&mut self, bundle: &Bundle) -> anyhow::Result<()> {
        self.source = Some(bundle.source()?.into_owned());
        Ok(())
    }

    fn render(&mut self, req: &RenderRequest) -> anyhow::Result<RenderOutput> {
        let source = self.source.as_ref().context("v8: bundle not loaded")?;
        let props = serde_json::to_string(&req.props)?;
        // A fresh isolate per render, so it re-evals the bundle each time.
        let mut ssr =
            Ssr::from(source.clone(), "SSR").map_err(|e| anyhow!("ssr_rs init failed: {e:?}"))?;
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

//! The contract between the Rust host and the embedded JS engine.

use std::borrow::Cow;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Everything the JS side needs to render one route: a URL and JSON-serializable props.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RenderRequest {
    pub url: String,
    pub props: serde_json::Value,
}

/// The result of Svelte 5's `render()`: `{ head, body }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RenderOutput {
    pub head: String,
    pub body: String,
}

/// Where the server bundle comes from: read from disk in dev (hot-swappable),
/// embedded in the binary for a self-contained release.
#[derive(Debug, Clone)]
pub enum Bundle {
    Path(PathBuf),
    Embedded(&'static str),
}

impl Bundle {
    pub fn source(&self) -> std::io::Result<Cow<'static, str>> {
        match self {
            Bundle::Path(p) => Ok(Cow::Owned(std::fs::read_to_string(p)?)),
            Bundle::Embedded(s) => Ok(Cow::Borrowed(s)),
        }
    }
}

/// Load a bundle, call its `ssr_render(propsJson)`, parse `{ head, body }` back.
///
/// `&mut self` because embedded engines hold single-threaded VM state; the host keeps
/// one instance per worker thread (V8 isolates are `!Send`).
pub trait SsrEngine {
    fn name(&self) -> &'static str;
    fn load(&mut self, bundle: &Bundle) -> anyhow::Result<()>;
    fn render(&mut self, req: &RenderRequest) -> anyhow::Result<RenderOutput>;
}

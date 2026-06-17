//! The Rust host harness: owns the socket, loads the Svelte bundle, and renders it
//! through an embedded JS engine (chosen at compile time). The render path is
//! thread-local because V8 has `!Send` isolates - one
//! instance per worker thread.

use std::cell::RefCell;
use std::net::SocketAddr;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;

use axum::extract::Query;
use axum::response::Html;
use axum::routing::get;
use axum::Router;
use host_core::{Bundle, RenderOutput, RenderRequest, SsrEngine};
use serde::Deserialize;
use tower_http::services::ServeDir;

#[derive(Deserialize)]
struct IndexQuery {
    name: Option<String>,
}

async fn index(Query(q): Query<IndexQuery>) -> Html<String> {
    let name = q.name.unwrap_or_else(|| "world".into());
    let req = RenderRequest {
        url: "/".into(),
        props: serde_json::json!({ "name": name }),
    };
    let html = match render(&req) {
        Ok(out) => page(&out, &req),
        Err(e) => {
            format!("<!doctype html><meta charset=utf-8><pre>SSR error ({ENGINE_NAME}):\n{e:#}</pre>")
        }
    };
    Html(html)
}

thread_local! {
    static ENGINE: RefCell<Option<Box<dyn SsrEngine>>> = const { RefCell::new(None) };
}

fn make_engine() -> Box<dyn SsrEngine> {
    #[cfg(feature = "v8")]
    {
        Box::new(engine_v8::V8Engine::new())
    }
    #[cfg(all(feature = "quickjs", not(feature = "v8")))]
    {
        Box::new(engine_quickjs::QuickJsEngine::new().expect("quickjs init"))
    }
    #[cfg(all(feature = "boa", not(any(feature = "v8", feature = "quickjs"))))]
    {
        Box::new(engine_boa::BoaEngine::new())
    }
    #[cfg(all(
        feature = "stub",
        not(any(feature = "v8", feature = "quickjs", feature = "boa"))
    ))]
    {
        Box::new(StubEngine)
    }
}

#[cfg(feature = "v8")]
const ENGINE_NAME: &str = "v8 (ssr_rs)";
#[cfg(all(feature = "quickjs", not(feature = "v8")))]
const ENGINE_NAME: &str = "quickjs (rquickjs)";
#[cfg(all(feature = "boa", not(any(feature = "v8", feature = "quickjs"))))]
const ENGINE_NAME: &str = "boa";
#[cfg(all(
    feature = "stub",
    not(any(feature = "v8", feature = "quickjs", feature = "boa"))
))]
const ENGINE_NAME: &str = "stub (no JS executed)";

#[cfg(not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "stub")))]
compile_error!("enable exactly one engine feature: stub | quickjs | boa | v8");

/// A no-op engine: proves the HTTP harness without compiling any JS engine.
#[cfg(all(
    feature = "stub",
    not(any(feature = "v8", feature = "quickjs", feature = "boa"))
))]
struct StubEngine;
#[cfg(all(
    feature = "stub",
    not(any(feature = "v8", feature = "quickjs", feature = "boa"))
))]
impl SsrEngine for StubEngine {
    fn name(&self) -> &'static str {
        ENGINE_NAME
    }
    fn load(&mut self, _bundle: &Bundle) -> anyhow::Result<()> {
        Ok(())
    }
    fn render(&mut self, _req: &RenderRequest) -> anyhow::Result<RenderOutput> {
        Ok(RenderOutput {
            head: "<title>stub</title>".into(),
            body: "<p>stub engine, no JS executed. Build with --features quickjs|v8|boa.</p>".into(),
        })
    }
}

fn bundle_path() -> PathBuf {
    std::env::var("RSH_BUNDLE").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../app/dist/ssr/entry-server.js"
        ))
    })
}

fn client_dir() -> PathBuf {
    std::env::var("RSH_CLIENT").map(PathBuf::from).unwrap_or_else(|_| {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/dist/client"))
    })
}

/// Debug reads the bundle from disk per request (a Vite rebuild needs no cargo rebuild);
/// release embeds it so the binary is self-contained.
fn bundle() -> Bundle {
    #[cfg(debug_assertions)]
    {
        Bundle::Path(bundle_path())
    }
    #[cfg(not(debug_assertions))]
    {
        Bundle::Embedded(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../app/dist/ssr/entry-server.js"
        )))
    }
}

/// Contain a JS-level panic (e.g. Boa on a bundle it can't handle) so it becomes a 500
/// rather than a dead worker. Note: a stack-overflow abort is NOT catchable here.
fn render(req: &RenderRequest) -> anyhow::Result<RenderOutput> {
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        ENGINE.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                let mut engine = make_engine();
                engine.load(&bundle())?;
                *slot = Some(engine);
            } else if cfg!(debug_assertions) {
                // Dev: re-eval the bundle each request so .svelte edits appear on refresh.
                slot.as_mut().unwrap().load(&bundle())?;
            }
            slot.as_mut().unwrap().render(req)
        })
    }))
    .unwrap_or_else(|_| Err(anyhow::anyhow!("engine panicked during render (caught)")))
}

/// Wrap `{head, body}` in a document. Props are inlined for hydration; the `</`
/// escape stops a string prop from closing the inline script early.
fn page(out: &RenderOutput, req: &RenderRequest) -> String {
    let props = serde_json::to_string(&req.props)
        .unwrap_or_else(|_| "{}".into())
        .replace("</", "<\\/");
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<link rel="stylesheet" href="/client/entry-client.css" />
{head}
</head>
<body>
<div id="app">{body}</div>
<script>window.__PROPS__ = {props};</script>
<script type="module" src="/client/entry-client.js"></script>
</body>
</html>"#,
        head = out.head,
        body = out.body,
        props = props,
    )
}

fn main() -> anyhow::Result<()> {
    // 16 MB worker stack: Boa's recursive interpreter overflows the ~2 MB default on the
    // compiled bundle, and that overflow aborts the process (uncatchable).
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(16 * 1024 * 1024)
        .build()?
        .block_on(run())
}

async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let app = Router::new()
        .route("/", get(index))
        .nest_service("/client", ServeDir::new(client_dir()));

    let addr = SocketAddr::from(([127, 0, 0, 1], 3000));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("rust-svelte-host on http://{addr}  (engine: {ENGINE_NAME})");
    axum::serve(listener, app).await?;
    Ok(())
}

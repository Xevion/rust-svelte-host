//! The Rust host for the Mandelbrot Explorer. Owns the socket, the fractal compute, and
//! the server-side state (saved "discoveries"); reaches into an embedded JS engine only to
//! turn props into {head, body}. Engine choice is a compile-time feature. The render path
//! is thread-local because V8 has !Send isolates.

use std::cell::RefCell;
use std::net::SocketAddr;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use axum::extract::{Query, State};
use axum::http::header;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use host_core::{Bundle, RenderOutput, RenderRequest, SsrEngine};
use mandelbrot::{encode_png, render_data_uri, render_rgba, Viewport};
use serde::{Deserialize, Serialize};
use tower_http::services::ServeDir;
use uuid::Uuid;

/// Canonical size of the server-rendered main image; the client swaps to `/region.png`
/// at its real display size once hydrated.
const SSR_W: u32 = 900;
const SSR_H: u32 = 600;
const THUMB_W: u32 = 180;
const THUMB_H: u32 = 120;
/// Most-recent discoveries embedded in first paint; caps the props payload crossing the
/// Rust->engine boundary, since each thumb is an inline data-URI.
const GALLERY_MAX: usize = 12;
const DEFAULT_CX: f64 = -0.6;
const DEFAULT_CY: f64 = 0.0;
const DEFAULT_SCALE: f64 = 0.0045;
const DEFAULT_ITER: u32 = 300;
const MAX_ITER_CAP: u32 = 2000;
const SID_COOKIE: &str = "sid";

struct AppState {
    discoveries: RwLock<Vec<Discovery>>,
    next_id: AtomicU64,
}

/// A saved viewport. `thumb` is rendered once at save time and cached. `session` is who
/// saved it (drives `mine`).
#[derive(Clone)]
struct Discovery {
    id: u64,
    name: String,
    cx: f64,
    cy: f64,
    scale: f64,
    max_iter: u32,
    created_ms: u64,
    session: String,
    thumb: String,
}

/// A discovery with `mine` resolved for the requesting session.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiscoveryView {
    id: u64,
    name: String,
    cx: f64,
    cy: f64,
    scale: f64,
    max_iter: u32,
    created_ms: u64,
    mine: bool,
    thumb: String,
}

impl DiscoveryView {
    fn of(d: &Discovery, sid: &str) -> Self {
        Self {
            id: d.id,
            name: d.name.clone(),
            cx: d.cx,
            cy: d.cy,
            scale: d.scale,
            max_iter: d.max_iter,
            created_ms: d.created_ms,
            mine: d.session == sid,
            thumb: d.thumb.clone(),
        }
    }
}

#[derive(Deserialize)]
struct ViewQuery {
    cx: Option<f64>,
    cy: Option<f64>,
    scale: Option<f64>,
    iter: Option<u32>,
}

#[derive(Deserialize)]
struct RegionQuery {
    cx: Option<f64>,
    cy: Option<f64>,
    scale: Option<f64>,
    iter: Option<u32>,
    w: Option<u32>,
    h: Option<u32>,
}

#[derive(Deserialize)]
struct SaveBody {
    name: String,
    cx: f64,
    cy: f64,
    scale: f64,
    iter: Option<u32>,
}

fn viewport(cx: f64, cy: f64, scale: f64, max_iter: u32, width: u32, height: u32) -> Viewport {
    Viewport {
        cx,
        cy,
        scale: scale.abs().max(1e-15),
        width: width.clamp(16, 1600),
        height: height.clamp(16, 1200),
        max_iter: max_iter.clamp(1, MAX_ITER_CAP),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn session(jar: &CookieJar) -> (String, bool) {
    match jar.get(SID_COOKIE) {
        Some(c) => (c.value().to_string(), false),
        None => (Uuid::new_v4().to_string(), true),
    }
}

fn with_session(jar: CookieJar, sid: &str, is_new: bool) -> CookieJar {
    if !is_new {
        return jar;
    }
    let mut c = Cookie::new(SID_COOKIE, sid.to_string());
    c.set_http_only(true);
    c.set_same_site(SameSite::Lax);
    c.set_path("/");
    jar.add(c)
}

/// `GET /`: the true-SSR path. Renders the requested region + the discoveries gallery into
/// a complete page; works with JS disabled and is correct for any deep-linked URL.
async fn index(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
    Query(q): Query<ViewQuery>,
) -> (CookieJar, Html<String>) {
    let (sid, is_new) = session(&jar);
    let cx = q.cx.unwrap_or(DEFAULT_CX);
    let cy = q.cy.unwrap_or(DEFAULT_CY);
    let scale = q.scale.unwrap_or(DEFAULT_SCALE);
    let iter = q.iter.unwrap_or(DEFAULT_ITER).clamp(1, MAX_ITER_CAP);

    let image = render_data_uri(&viewport(cx, cy, scale, iter, SSR_W, SSR_H));
    let discoveries: Vec<DiscoveryView> = {
        let list = state.discoveries.read().unwrap();
        list.iter()
            .rev()
            .take(GALLERY_MAX)
            .map(|d| DiscoveryView::of(d, &sid))
            .collect()
    };

    let props = serde_json::json!({
        "viewport": { "cx": cx, "cy": cy, "scale": scale, "maxIter": iter, "width": SSR_W, "height": SSR_H },
        "image": image,
        "discoveries": discoveries,
        "session": sid,
        "newSession": is_new,
        "serverTimeMs": now_ms(),
    });
    let req = RenderRequest { url: "/".into(), props };
    let html = match render(&req) {
        Ok(out) => page(&out, &req),
        Err(e) => format!(
            "<!doctype html><meta charset=utf-8><pre>SSR error ({ENGINE_NAME}):\n{e:#}</pre>"
        ),
    };
    (with_session(jar, &sid, is_new), Html(html))
}

/// `GET /region.png`: the interaction path. The host serving fractal compute directly, no
/// engine in the loop; the client points an `<img>` here as it pans/zooms.
async fn region_png(Query(q): Query<RegionQuery>) -> Response {
    let vp = viewport(
        q.cx.unwrap_or(DEFAULT_CX),
        q.cy.unwrap_or(DEFAULT_CY),
        q.scale.unwrap_or(DEFAULT_SCALE),
        q.iter.unwrap_or(DEFAULT_ITER),
        q.w.unwrap_or(SSR_W),
        q.h.unwrap_or(SSR_H),
    );
    let png = encode_png(&render_rgba(&vp), vp.width, vp.height);
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        png,
    )
        .into_response()
}

/// `POST /discoveries`: mutate the server-owned store. Renders + caches a thumbnail,
/// returns the canonical record so the client can reconcile its optimistic insert.
async fn save_discovery(
    State(state): State<Arc<AppState>>,
    jar: CookieJar,
    Json(body): Json<SaveBody>,
) -> (CookieJar, Json<DiscoveryView>) {
    let (sid, is_new) = session(&jar);
    let iter = body.iter.unwrap_or(DEFAULT_ITER).clamp(1, MAX_ITER_CAP);
    let mut name: String = body.name.trim().chars().take(60).collect();
    if name.is_empty() {
        name = "untitled".into();
    }
    // Frame the thumbnail to the same field of view the user saw (scale is per-pixel, so a
    // narrower image needs a proportionally larger scale).
    let thumb = render_data_uri(&viewport(
        body.cx,
        body.cy,
        body.scale * SSR_W as f64 / THUMB_W as f64,
        iter.min(200),
        THUMB_W,
        THUMB_H,
    ));
    let d = Discovery {
        id: state.next_id.fetch_add(1, Ordering::Relaxed),
        name,
        cx: body.cx,
        cy: body.cy,
        scale: body.scale,
        max_iter: iter,
        created_ms: now_ms(),
        session: sid.clone(),
        thumb,
    };
    let view = DiscoveryView::of(&d, &sid);
    state.discoveries.write().unwrap().push(d);
    (with_session(jar, &sid, is_new), Json(view))
}

// One engine instance per worker thread, built lazily on first request.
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
    #[cfg(all(feature = "deno", not(any(feature = "v8", feature = "quickjs", feature = "boa"))))]
    {
        Box::new(engine_deno::DenoEngine::new())
    }
    #[cfg(all(
        feature = "stub",
        not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno"))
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
#[cfg(all(feature = "deno", not(any(feature = "v8", feature = "quickjs", feature = "boa"))))]
const ENGINE_NAME: &str = "deno (deno_core)";
#[cfg(all(
    feature = "stub",
    not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno"))
))]
const ENGINE_NAME: &str = "stub (no JS executed)";

#[cfg(not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno", feature = "stub")))]
compile_error!("enable exactly one engine feature: stub | quickjs | boa | deno | v8");

/// A no-op engine: proves the HTTP harness without compiling any JS engine.
#[cfg(all(
    feature = "stub",
    not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno"))
))]
struct StubEngine;
#[cfg(all(
    feature = "stub",
    not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno"))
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

/// Wrap `{head, body}` in a document. Props are inlined for hydration; the `</` escape
/// stops a discovery name from closing the inline script early.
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

    let state = Arc::new(AppState {
        discoveries: RwLock::new(Vec::new()),
        next_id: AtomicU64::new(1),
    });

    let app = Router::new()
        .route("/", get(index))
        .route("/region.png", get(region_png))
        .route("/discoveries", post(save_discovery))
        .nest_service("/client", ServeDir::new(client_dir()))
        .with_state(state);

    let addr = SocketAddr::from(([127, 0, 0, 1], 3000));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("rust-svelte-host on http://{addr}  (engine: {ENGINE_NAME})");
    axum::serve(listener, app).await?;
    Ok(())
}

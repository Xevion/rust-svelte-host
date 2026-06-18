//! Cross-engine SSR benchmark. Feature-gated like the server (one engine per build), so
//! `just bench` runs it once per engine and the numbers line up against the same workload:
//! a realistic explorer render: a ~100 KB fractal data-URI prop plus a gallery of
//! thumbnails, which is where the props-boundary cost actually shows up.

use std::time::{Duration, Instant};

use host_core::{Bundle, RenderRequest, RenderOutput, SsrEngine};
use mandelbrot::{render_data_uri, Viewport};

const WARMUP: usize = 20;
const ITERS: usize = 200;

fn main() {
    // Uniform 16 MB stack so Boa's recursive interpreter doesn't overflow; harmless elsewhere.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
        .expect("spawn bench thread")
        .join()
        .expect("bench thread");
}

fn run() {
    let bundle = bundle();
    let req = explorer_request();

    let t = Instant::now();
    let mut engine = make_engine();
    let init = t.elapsed();

    let t = Instant::now();
    engine.load(&bundle).expect("load bundle");
    let eval = t.elapsed();

    let rss = rss_kb();

    for _ in 0..WARMUP {
        engine.render(&req).expect("warmup render");
    }
    let mut samples: Vec<Duration> = Vec::with_capacity(ITERS);
    for _ in 0..ITERS {
        let t = Instant::now();
        let out: RenderOutput = engine.render(&req).expect("render");
        samples.push(t.elapsed());
        std::hint::black_box(&out);
    }
    samples.sort_unstable();

    let pct = |q: f64| samples[((samples.len() as f64 * q) as usize).min(samples.len() - 1)];
    let mean = samples.iter().sum::<Duration>() / samples.len() as u32;

    println!("engine: {ENGINE_NAME}");
    println!("  cold init        : {init:?}");
    println!("  bundle eval      : {eval:?}");
    println!("  render mean      : {mean:?}");
    println!("  render p50 / p99 : {:?} / {:?}", pct(0.50), pct(0.99));
    println!("  render min       : {:?}", samples[0]);
    println!("  resident (VmRSS) : {} MB", rss / 1024);
    println!(
        "JSON {{\"engine\":\"{ENGINE_NAME}\",\"init_us\":{},\"eval_us\":{},\"p50_us\":{},\"p99_us\":{},\"mean_us\":{},\"rss_mb\":{}}}",
        init.as_micros(),
        eval.as_micros(),
        pct(0.50).as_micros(),
        pct(0.99).as_micros(),
        mean.as_micros(),
        rss / 1024,
    );
}

/// A realistic render request: a full-size fractal image plus six gallery thumbnails, all
/// real PNG data-URIs, so the JSON the engine parses and the body it serializes are the
/// same order of magnitude as a live request.
fn explorer_request() -> RenderRequest {
    let image = render_data_uri(&vp(-0.6, 0.0, 0.0045, 900, 600, 300));
    let thumb = render_data_uri(&vp(-0.743, 0.131, 0.0003, 180, 120, 200));
    let discoveries: Vec<_> = (0..6)
        .map(|i| {
            serde_json::json!({
                "id": i, "name": format!("spot {i}"), "cx": -0.743, "cy": 0.131,
                "scale": 0.00001, "maxIter": 500, "createdMs": 1_700_000_000_000u64,
                "mine": i % 2 == 0, "thumb": thumb,
            })
        })
        .collect();
    RenderRequest {
        url: "/".into(),
        props: serde_json::json!({
            "viewport": { "cx": -0.6, "cy": 0.0, "scale": 0.0045, "maxIter": 300, "width": 900, "height": 600 },
            "image": image,
            "discoveries": discoveries,
            "serverTimeMs": 1_700_000_000_000u64,
        }),
    }
}

fn vp(cx: f64, cy: f64, scale: f64, width: u32, height: u32, max_iter: u32) -> Viewport {
    Viewport { cx, cy, scale, width, height, max_iter }
}

fn bundle() -> Bundle {
    let path = std::env::var("RSH_BUNDLE").unwrap_or_else(|_| {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/dist/ssr/entry-server.js").to_string()
    });
    Bundle::Path(path.into())
}

/// Resident set size in KB from /proc/self/status (Linux).
fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(0)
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
const ENGINE_NAME: &str = "stub";

#[cfg(not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "deno", feature = "stub")))]
compile_error!("enable exactly one engine feature: stub | quickjs | boa | deno | v8");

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
        Ok(RenderOutput::default())
    }
}

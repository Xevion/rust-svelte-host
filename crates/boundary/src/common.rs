//! Engine-agnostic pieces: the data we hand across the membrane, the JS that reads it back,
//! and the timing/report helpers. The per-engine modules differ only in *how* the buffer and
//! the host object reach JS — the JS itself is identical, which is the point.

use std::time::Instant;

/// Struct count for the zero-copy access experiments. Large enough that per-element cost is
/// the signal and per-call overhead washes out.
pub const N: usize = 200_000;

/// Iterations for the host-call overhead probe (each is one JS->Rust crossing).
pub const HN: usize = 200_000;

const WARMUP: usize = 20;
const ITERS: usize = 60;

/// The struct we expose. `#[repr(C)]` so the byte offsets the JS accessors hard-code are the
/// real Rust layout: x@0 (f64), y@8 (f64), iter@16 (u32), pad to a 24-byte stride.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    pub iter: u32,
    pub _pad: u32,
}

pub const STRIDE: usize = std::mem::size_of::<Point>(); // 24

#[inline]
fn iter_at(i: usize) -> u32 {
    (i % 1000) as u32
}

/// What every variant must sum to — proves the JS actually read our bytes, not garbage.
pub fn expected_iter_sum() -> f64 {
    (0..N).map(|i| iter_at(i) as u64).sum::<u64>() as f64
}

/// Array-of-structs: one contiguous `[Point; N]` worth of bytes, the natural `#[repr(C)]` layout.
/// Read in JS via a DataView at `i*24 + fieldOffset`.
pub fn aos_bytes() -> Vec<u8> {
    let mut b = vec![0u8; N * STRIDE];
    for i in 0..N {
        let o = i * STRIDE;
        b[o..o + 8].copy_from_slice(&(i as f64 * 0.5).to_le_bytes());
        b[o + 8..o + 16].copy_from_slice(&(-(i as f64)).to_le_bytes());
        b[o + 16..o + 20].copy_from_slice(&iter_at(i).to_le_bytes());
    }
    b
}

pub const SOA_YS_OFF: usize = N * 8;
pub const SOA_ITERS_OFF: usize = N * 16;

/// Struct-of-arrays: all x's, then all y's, then all iters. Each field is a contiguous run, so
/// JS can overlay a typed-array view (`Uint32Array(buf, itersOff, N)`) that V8 inline-caches.
pub fn soa_bytes() -> Vec<u8> {
    let mut b = vec![0u8; N * 20];
    for i in 0..N {
        b[i * 8..i * 8 + 8].copy_from_slice(&(i as f64 * 0.5).to_le_bytes());
        b[SOA_YS_OFF + i * 8..SOA_YS_OFF + i * 8 + 8].copy_from_slice(&(-(i as f64)).to_le_bytes());
        b[SOA_ITERS_OFF + i * 4..SOA_ITERS_OFF + i * 4 + 4].copy_from_slice(&iter_at(i).to_le_bytes());
    }
    b
}

/// Reads `__buf` (AoS), `__soa` (SoA), `__n`; returns the iter-sum so Rust can verify.
/// `__soa`'s iters live at `__n*16` (see SOA_ITERS_OFF).
pub const JS_STRUCT: &str = r#"
class PointView {
  constructor(dv) { this._dv = dv; this._o = 0; }
  get x() { return this._dv.getFloat64(this._o, true); }
  get y() { return this._dv.getFloat64(this._o + 8, true); }
  get iter() { return this._dv.getUint32(this._o + 16, true); }
}
function sumA1_dataview() {
  const dv = new DataView(globalThis.__buf), n = globalThis.__n;
  let s = 0;
  for (let i = 0; i < n; i++) s += dv.getUint32(i * 24 + 16, true);
  return s;
}
function sumA2_accessor() {
  const dv = new DataView(globalThis.__buf), n = globalThis.__n, p = new PointView(dv);
  let s = 0;
  for (let i = 0; i < n; i++) { p._o = i * 24; s += p.iter; }
  return s;
}
function sumA3_typed() {
  const n = globalThis.__n, iters = new Uint32Array(globalThis.__soa, n * 16, n);
  let s = 0;
  for (let i = 0; i < n; i++) s += iters[i];
  return s;
}
function buildA4_copy() {
  const dv = new DataView(globalThis.__buf), n = globalThis.__n, objs = new Array(n);
  for (let i = 0; i < n; i++) {
    const o = i * 24;
    objs[i] = { x: dv.getFloat64(o, true), y: dv.getFloat64(o + 8, true), iter: dv.getUint32(o + 16, true) };
  }
  globalThis.__objs = objs;
  return objs.length;
}
function sumA4_access() {
  const objs = globalThis.__objs, n = objs.length;
  let s = 0;
  for (let i = 0; i < n; i++) s += objs[i].iter;
  return s;
}
"#;

/// Reads `__host` (Rust-backed), `__hn`. `handle()` exercises the host both ways (read method/
/// header, mutate status/headers/discoveries); `benchHost`/`benchJs` isolate the crossing cost.
pub const JS_HOST: &str = r#"
function handle() {
  const m = __host.method();
  __host.setStatus(m === 'GET' ? 201 : 405);
  __host.setHeader('x-engine', 'rust');
  const ua = __host.reqHeader('user-agent');
  __host.addDiscovery('seahorse valley via ' + (ua || 'unknown'));
  return 'handled ' + m;
}
function benchHost() {
  const n = globalThis.__hn;
  for (let i = 0; i < n; i++) __host.noop();
}
let __jsCounter = 0;
function jsNoop() { __jsCounter++; }
function benchJs() {
  const n = globalThis.__hn;
  for (let i = 0; i < n; i++) jsNoop();
  return __jsCounter;
}
"#;

/// Per-request state shared with JS. The request fields JS reads; the response fields JS mutates
/// *by calling Rust* — after `handle()` returns we read these back to prove the mutation was live,
/// not a replayed command bag.
pub struct HostState {
    pub method: String,
    pub req_headers: Vec<(String, String)>,
    pub status: u16,
    pub resp_headers: Vec<(String, String)>,
    pub discoveries: Vec<String>,
    pub noop_calls: u64,
}

impl HostState {
    pub fn new() -> Self {
        Self {
            method: "GET".into(),
            req_headers: vec![("user-agent".into(), "boundary-probe/1.0".into())],
            status: 200,
            resp_headers: Vec::new(),
            discoveries: Vec::new(),
            noop_calls: 0,
        }
    }

    pub fn req_header(&self, name: &str) -> Option<&str> {
        self.req_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub struct Timing {
    pub p50_ns: f64,
    pub mean_ns: f64,
    pub min_ns: f64,
}

/// Warm up, then time `f` `ITERS` times. Returns the timing and `f`'s last return value (the
/// checksum) so the caller can assert correctness.
pub fn time_it(mut f: impl FnMut() -> f64) -> (Timing, f64) {
    let mut last = 0.0;
    for _ in 0..WARMUP {
        last = f();
    }
    let mut samples = Vec::with_capacity(ITERS);
    for _ in 0..ITERS {
        let t = Instant::now();
        last = f();
        samples.push(t.elapsed().as_nanos() as f64);
        std::hint::black_box(last);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    (
        Timing {
            p50_ns: samples[samples.len() / 2],
            mean_ns: mean,
            min_ns: samples[0],
        },
        last,
    )
}

pub struct AccessRow {
    pub variant: &'static str,
    pub zero_copy: bool,
    /// ns per element (loop time / N), the comparable number.
    pub per_elem_ns: f64,
    pub correct: bool,
}

pub struct HostReport {
    pub mutation_ok: bool,
    pub status: u16,
    pub resp_header: String,
    pub discovery: String,
    pub returned: String,
    /// ns per JS->Rust crossing.
    pub host_call_ns: f64,
    /// ns per pure-JS call (the floor, no crossing).
    pub js_call_ns: f64,
}

pub fn print_report(engine: &str, access: &[AccessRow], host: Option<&HostReport>) {
    println!("\n=== boundary: {engine} ===");
    println!("\nA. zero-copy struct access  (sum one u32 field over {N} structs)");
    println!("   {:<26} {:>10} {:>12}  {}", "variant", "zero-copy", "ns/elem", "ok");
    for r in access {
        println!(
            "   {:<26} {:>10} {:>12.3}  {}",
            r.variant,
            if r.zero_copy { "yes" } else { "no" },
            r.per_elem_ns,
            if r.correct { "ok" } else { "WRONG" },
        );
    }
    if let Some(h) = host {
        println!("\nB. live host object  (genuine JS->Rust, not a command proxy)");
        println!(
            "   mutation proof : {} (status={}, header=[{}], discovery=[{}])",
            if h.mutation_ok { "PASS" } else { "FAIL" },
            h.status,
            h.resp_header,
            h.discovery,
        );
        println!("   handle() returned: {:?}", h.returned);
        println!("   per JS->Rust call : {:.1} ns", h.host_call_ns);
        println!("   per pure-JS call  : {:.1} ns  (floor)", h.js_call_ns);
        println!("   crossing overhead : {:.1} ns", h.host_call_ns - h.js_call_ns);
    }
}

//! Rust<->JS boundary harness. Feature-gated like bench/probe (one engine per build). Two
//! experiments per engine:
//!   A. zero-copy struct access — hand JS a Rust-owned buffer with no copy, then measure the
//!      cost of reading one field across 200k structs four ways (DataView, class getter,
//!      typed-array view, copy-once-to-plain-object).
//!   B. live host object — bind a JS object whose methods are Rust functions over real host
//!      state, and prove `host.setStatus(201)` in JS mutates the Rust struct during the call
//!      (genuine JS->Rust, not a returned command bag), plus the per-crossing overhead.

// Most of `common` is exercised only by an engine module; the stub build uses none of it.
#[allow(dead_code)]
mod common;

#[cfg(feature = "v8")]
mod v8x;
#[cfg(all(feature = "quickjs", not(feature = "v8")))]
mod quickjs;
#[cfg(all(feature = "boa", not(any(feature = "v8", feature = "quickjs"))))]
mod boa;

fn main() {
    // 16 MB stack so Boa's recursive interpreter doesn't overflow; harmless for v8/quickjs.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
        .expect("spawn boundary thread")
        .join()
        .expect("boundary thread");
}

#[cfg(feature = "v8")]
fn run() {
    v8x::run();
}

#[cfg(all(feature = "quickjs", not(feature = "v8")))]
fn run() {
    quickjs::run();
}

#[cfg(all(feature = "boa", not(any(feature = "v8", feature = "quickjs"))))]
fn run() {
    boa::run();
}

#[cfg(all(feature = "stub", not(any(feature = "v8", feature = "quickjs", feature = "boa"))))]
fn run() {
    println!("boundary: stub build has no engine — run with --features v8 | quickjs | boa");
}

#[cfg(not(any(feature = "v8", feature = "quickjs", feature = "boa", feature = "stub")))]
compile_error!("enable exactly one engine feature: stub | quickjs | boa | v8");

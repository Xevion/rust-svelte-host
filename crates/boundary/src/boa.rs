//! Boa: pure-Rust interpreter. Two findings live here, not just numbers.
//!
//! 1. No external/zero-copy buffer path. `JsArrayBuffer::from_byte_block` takes Boa's own
//!    64-byte-aligned vec, which lives in Boa's GC heap — so handing it Rust bytes is a *copy
//!    into managed memory*, not a borrow of Rust-owned memory the way V8's backing store and
//!    QuickJS's `from_source` are. There is no `from_source_immutable` analogue.
//! 2. Host object deferred. Boa's native functions use a trace-aware closure API (captured GC
//!    values must be traced); binding plain Rust state is doable but is a different shape than
//!    V8's `External` and QuickJS's free closures, so we leave the host object out here and
//!    measure only struct access — which is enough to place the interpreter on the curve.

use aligned_vec::{AVec, ConstAlign};
use boa_engine::{object::builtins::JsArrayBuffer, Context, JsString, JsValue, Source};

use crate::common::{self, AccessRow};

fn set_buffer(ctx: &mut Context, name: &str, bytes: Vec<u8>) {
    let block: AVec<u8, ConstAlign<64>> = AVec::from_slice(0, &bytes);
    let buf = JsArrayBuffer::from_byte_block(block, ctx).expect("boa array buffer");
    ctx.global_object()
        .set(JsString::from(name), JsValue::from(buf), false, ctx)
        .expect("set buffer global");
}

fn time_call(ctx: &mut Context, name: &str) -> (common::Timing, f64) {
    let f = ctx
        .global_object()
        .get(JsString::from(name), ctx)
        .expect("get fn")
        .as_callable()
        .expect("callable")
        .clone();
    common::time_it(|| {
        let r = f.call(&JsValue::undefined(), &[], ctx).expect("call");
        r.to_number(ctx).unwrap_or(0.0)
    })
}

pub fn run() {
    let mut context = Context::default();
    let ctx = &mut context;

    ctx.global_object()
        .set(JsString::from("__n"), common::N as i32, false, ctx)
        .expect("set __n");
    set_buffer(ctx, "__buf", common::aos_bytes());
    set_buffer(ctx, "__soa", common::soa_bytes());
    ctx.eval(Source::from_bytes(common::JS_STRUCT)).expect("eval struct js");

    let expected = common::expected_iter_sum();
    let n = common::N as f64;
    let mut rows = Vec::new();

    let (t, sum) = time_call(ctx, "sumA1_dataview");
    rows.push(AccessRow { variant: "A1 AoS + DataView", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: sum == expected });
    let (t, sum) = time_call(ctx, "sumA2_accessor");
    rows.push(AccessRow { variant: "A2 AoS + class getter", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: sum == expected });
    let (t, sum) = time_call(ctx, "sumA3_typed");
    rows.push(AccessRow { variant: "A3 SoA + TypedArray", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: sum == expected });
    let (t, len) = time_call(ctx, "buildA4_copy");
    rows.push(AccessRow { variant: "A4 copy-once: build", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: len == n });
    let (t, sum) = time_call(ctx, "sumA4_access");
    rows.push(AccessRow { variant: "A4 copy-once: access", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: sum == expected });

    common::print_report("boa", &rows, None);
    println!("   note: zero-copy column is 'no' for every row — Boa copied the buffer into its GC");
    println!("         heap (no external-buffer path). Host object deferred (trace-aware native fns).");
}

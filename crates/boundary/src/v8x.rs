//! V8 via raw rusty_v8 (the same crate ssr_rs links). We bypass ssr_rs here because its `Ssr`
//! seals the isolate/context; the only hook it exposes is `add_global_fn`. To hand JS a
//! zero-copy backing store and bind a host object with `External`-carried Rust state, we drive
//! v8 directly — the same shape the V8-timer proof in engine-v8 already uses.

use std::ffi::c_void;
use std::sync::Once;

use crate::common::{self, AccessRow, HostReport, HostState};

static PLATFORM: Once = Once::new();

fn init_platform() {
    PLATFORM.call_once(|| {
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
    });
}

fn set_val(scope: &mut v8::HandleScope, global: v8::Local<v8::Object>, name: &str, val: v8::Local<v8::Value>) {
    let key = v8::String::new(scope, name).unwrap();
    global.set(scope, key.into(), val);
}

fn set_int(scope: &mut v8::HandleScope, global: v8::Local<v8::Object>, name: &str, n: i32) {
    let v = v8::Integer::new(scope, n);
    set_val(scope, global, name, v.into());
}

/// Wrap a Rust-owned `Vec<u8>` as a V8 ArrayBuffer with no copy: V8 adopts the allocation and
/// frees it via the backing store's deleter when the buffer is collected.
fn set_buffer(scope: &mut v8::HandleScope, global: v8::Local<v8::Object>, name: &str, bytes: Vec<u8>) {
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
    set_val(scope, global, name, ab.into());
}

fn eval(scope: &mut v8::HandleScope, src: &str) {
    let code = v8::String::new(scope, src).unwrap();
    let script = v8::Script::compile(scope, code, None).unwrap();
    script.run(scope).unwrap();
}

fn get_fn<'s>(scope: &mut v8::HandleScope<'s>, global: v8::Local<v8::Object>, name: &str) -> v8::Local<'s, v8::Function> {
    let key = v8::String::new(scope, name).unwrap();
    global.get(scope, key.into()).unwrap().try_into().unwrap()
}

/// Time `name()` (a nullary global JS fn) and return (timing, last numeric return).
fn time_call(scope: &mut v8::HandleScope, global: v8::Local<v8::Object>, name: &str) -> (common::Timing, f64) {
    let f = get_fn(scope, global, name);
    let recv: v8::Local<v8::Value> = v8::undefined(scope).into();
    common::time_it(|| {
        let r = f.call(scope, recv, &[]).unwrap();
        r.number_value(scope).unwrap_or(0.0)
    })
}

/// Recover the `&mut HostState` an `External` carries. Sound here: V8 calls are synchronous and
/// single-threaded, so no two callbacks alias the state at once, and the state outlives the run.
fn host_mut<'a>(args: &v8::FunctionCallbackArguments) -> &'a mut HostState {
    let ext = v8::Local::<v8::External>::try_from(args.data()).unwrap();
    unsafe { &mut *(ext.value() as *mut HostState) }
}

fn cb_method(scope: &mut v8::HandleScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let st = host_mut(&args);
    let s = v8::String::new(scope, &st.method).unwrap();
    rv.set(s.into());
}

fn cb_req_header(scope: &mut v8::HandleScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let st = host_mut(&args);
    let name = args.get(0).to_rust_string_lossy(scope);
    if let Some(v) = st.req_header(&name) {
        let s = v8::String::new(scope, v).unwrap();
        rv.set(s.into());
    }
}

fn cb_set_status(scope: &mut v8::HandleScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let code = args.get(0).integer_value(scope).unwrap_or(200);
    host_mut(&args).status = code as u16;
}

fn cb_set_header(scope: &mut v8::HandleScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let name = args.get(0).to_rust_string_lossy(scope);
    let val = args.get(1).to_rust_string_lossy(scope);
    host_mut(&args).resp_headers.push((name, val));
}

fn cb_add_discovery(scope: &mut v8::HandleScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    let name = args.get(0).to_rust_string_lossy(scope);
    host_mut(&args).discoveries.push(name);
}

fn cb_noop(_scope: &mut v8::HandleScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue<v8::Value>) {
    host_mut(&args).noop_calls += 1;
}

fn bind<'s>(
    scope: &mut v8::HandleScope<'s>,
    obj: v8::Local<'s, v8::Object>,
    ext: v8::Local<'s, v8::External>,
    name: &str,
    cb: impl v8::MapFnTo<v8::FunctionCallback>,
) {
    let f = v8::Function::builder(cb).data(ext.into()).build(scope).unwrap();
    let key = v8::String::new(scope, name).unwrap();
    obj.set(scope, key.into(), f.into());
}

/// Build a plain JS object whose methods are Rust closures over `*mut HostState`. Each method's
/// `External` data is the live pointer, so `host.setStatus(201)` in JS mutates our Rust struct
/// during the call — no serialization, no command bag.
fn build_host<'s>(scope: &mut v8::HandleScope<'s>, ptr: *mut HostState) -> v8::Local<'s, v8::Object> {
    let obj = v8::Object::new(scope);
    let ext = v8::External::new(scope, ptr as *mut c_void);
    bind(scope, obj, ext, "method", cb_method);
    bind(scope, obj, ext, "reqHeader", cb_req_header);
    bind(scope, obj, ext, "setStatus", cb_set_status);
    bind(scope, obj, ext, "setHeader", cb_set_header);
    bind(scope, obj, ext, "addDiscovery", cb_add_discovery);
    bind(scope, obj, ext, "noop", cb_noop);
    obj
}

pub fn run() {
    init_platform();
    let isolate = &mut v8::Isolate::new(Default::default());
    let scope = &mut v8::HandleScope::new(isolate);
    let context = v8::Context::new(scope, Default::default());
    let scope = &mut v8::ContextScope::new(scope, context);
    let global = context.global(scope);

    set_int(scope, global, "__n", common::N as i32);
    set_int(scope, global, "__hn", common::HN as i32);
    set_buffer(scope, global, "__buf", common::aos_bytes());
    set_buffer(scope, global, "__soa", common::soa_bytes());
    eval(scope, common::JS_STRUCT);
    eval(scope, common::JS_HOST);

    let expected = common::expected_iter_sum();
    let n = common::N as f64;
    let mut rows = Vec::new();

    let (t, sum) = time_call(scope, global, "sumA1_dataview");
    rows.push(AccessRow { variant: "A1 AoS + DataView", zero_copy: true, per_elem_ns: t.p50_ns / n, correct: sum == expected });

    let (t, sum) = time_call(scope, global, "sumA2_accessor");
    rows.push(AccessRow { variant: "A2 AoS + class getter", zero_copy: true, per_elem_ns: t.p50_ns / n, correct: sum == expected });

    let (t, sum) = time_call(scope, global, "sumA3_typed");
    rows.push(AccessRow { variant: "A3 SoA + TypedArray", zero_copy: true, per_elem_ns: t.p50_ns / n, correct: sum == expected });

    let (t, len) = time_call(scope, global, "buildA4_copy");
    rows.push(AccessRow { variant: "A4 copy-once: build", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: len == n });
    let (t, sum) = time_call(scope, global, "sumA4_access");
    rows.push(AccessRow { variant: "A4 copy-once: access", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: sum == expected });

    // Live host object. Keep the state on the stack; the External points at it for the whole run.
    let mut host = HostState::new();
    let host_obj = build_host(scope, &mut host as *mut HostState);
    set_val(scope, global, "__host", host_obj.into());

    let handle = get_fn(scope, global, "handle");
    let recv: v8::Local<v8::Value> = v8::undefined(scope).into();
    let ret = handle.call(scope, recv, &[]).unwrap().to_rust_string_lossy(scope);

    let mutation_ok = host.status == 201
        && host.resp_headers.iter().any(|(k, v)| k == "x-engine" && v == "rust")
        && host.discoveries.first().is_some_and(|d| d.contains("seahorse valley"));
    let resp_header = host.resp_headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ");
    let discovery = host.discoveries.first().cloned().unwrap_or_default();

    let (th, _) = time_call(scope, global, "benchHost");
    let (tj, _) = time_call(scope, global, "benchJs");
    let hn = common::HN as f64;

    let report = HostReport {
        mutation_ok,
        status: host.status,
        resp_header,
        discovery,
        returned: ret,
        host_call_ns: th.p50_ns / hn,
        js_call_ns: tj.p50_ns / hn,
    };

    common::print_report("v8 (rusty_v8)", &rows, Some(&report));
}

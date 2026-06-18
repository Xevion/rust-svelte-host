//! QuickJS via rquickjs. The boundary story here is the opposite ergonomics of V8: native
//! functions are *capturing Rust closures*, so a host method just closes over an
//! `Rc<RefCell<HostState>>` — no `External`, no raw pointers. Buffers go zero-copy through
//! `ArrayBuffer::from_source`, which hands QuickJS the Rust allocation with a drop callback.

use std::cell::RefCell;
use std::rc::Rc;

use rquickjs::{ArrayBuffer, Context, Function, Object, Runtime};

use crate::common::{self, AccessRow, HostReport, HostState};

pub fn run() {
    let rt = Runtime::new().expect("quickjs runtime");
    let ctx = Context::full(&rt).expect("quickjs context");

    let (rows, report) = ctx.with(|ctx| {
        let g = ctx.globals();
        g.set("__n", common::N as u32).unwrap();
        g.set("__hn", common::HN as u32).unwrap();

        // Zero-copy: QuickJS adopts these Vecs and drops them via JS_NewArrayBuffer's free callback.
        g.set("__buf", ArrayBuffer::from_source(ctx.clone(), common::aos_bytes()).unwrap()).unwrap();
        g.set("__soa", ArrayBuffer::from_source(ctx.clone(), common::soa_bytes()).unwrap()).unwrap();

        ctx.eval::<(), _>(common::JS_STRUCT).expect("eval struct js");
        ctx.eval::<(), _>(common::JS_HOST).expect("eval host js");

        let expected = common::expected_iter_sum();
        let n = common::N as f64;

        let time_call = |name: &str| -> (common::Timing, f64) {
            let f: Function = g.get(name).unwrap();
            common::time_it(|| f.call::<_, f64>(()).unwrap_or(0.0))
        };

        let mut rows = Vec::new();
        let (t, sum) = time_call("sumA1_dataview");
        rows.push(AccessRow { variant: "A1 AoS + DataView", zero_copy: true, per_elem_ns: t.p50_ns / n, correct: sum == expected });
        let (t, sum) = time_call("sumA2_accessor");
        rows.push(AccessRow { variant: "A2 AoS + class getter", zero_copy: true, per_elem_ns: t.p50_ns / n, correct: sum == expected });
        let (t, sum) = time_call("sumA3_typed");
        rows.push(AccessRow { variant: "A3 SoA + TypedArray", zero_copy: true, per_elem_ns: t.p50_ns / n, correct: sum == expected });
        let (t, len) = time_call("buildA4_copy");
        rows.push(AccessRow { variant: "A4 copy-once: build", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: len == n });
        let (t, sum) = time_call("sumA4_access");
        rows.push(AccessRow { variant: "A4 copy-once: access", zero_copy: false, per_elem_ns: t.p50_ns / n, correct: sum == expected });

        // Live host object: each method closes over the same Rc<RefCell<HostState>>.
        let host = Rc::new(RefCell::new(HostState::new()));
        let obj = Object::new(ctx.clone()).unwrap();
        {
            let h = host.clone();
            obj.set("method", Function::new(ctx.clone(), move || h.borrow().method.clone()).unwrap()).unwrap();
        }
        {
            let h = host.clone();
            obj.set("reqHeader", Function::new(ctx.clone(), move |name: String| h.borrow().req_header(&name).map(str::to_string)).unwrap()).unwrap();
        }
        {
            let h = host.clone();
            obj.set("setStatus", Function::new(ctx.clone(), move |code: i32| h.borrow_mut().status = code as u16).unwrap()).unwrap();
        }
        {
            let h = host.clone();
            obj.set("setHeader", Function::new(ctx.clone(), move |name: String, val: String| h.borrow_mut().resp_headers.push((name, val))).unwrap()).unwrap();
        }
        {
            let h = host.clone();
            obj.set("addDiscovery", Function::new(ctx.clone(), move |name: String| h.borrow_mut().discoveries.push(name)).unwrap()).unwrap();
        }
        {
            let h = host.clone();
            obj.set("noop", Function::new(ctx.clone(), move || h.borrow_mut().noop_calls += 1).unwrap()).unwrap();
        }
        g.set("__host", obj).unwrap();

        let handle: Function = g.get("handle").unwrap();
        let returned: String = handle.call(()).unwrap();

        let st = host.borrow();
        let mutation_ok = st.status == 201
            && st.resp_headers.iter().any(|(k, v)| k == "x-engine" && v == "rust")
            && st.discoveries.first().is_some_and(|d| d.contains("seahorse valley"));
        let resp_header = st.resp_headers.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ");
        let discovery = st.discoveries.first().cloned().unwrap_or_default();
        let (status,) = (st.status,);
        drop(st);

        let (th, _) = time_call("benchHost");
        let (tj, _) = time_call("benchJs");
        let hn = common::HN as f64;

        let report = HostReport {
            mutation_ok,
            status,
            resp_header,
            discovery,
            returned,
            host_call_ns: th.p50_ns / hn,
            js_call_ns: tj.p50_ns / hn,
        };
        (rows, report)
    });

    common::print_report("quickjs (rquickjs)", &rows, Some(&report));
}

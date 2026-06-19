// Cross-engine capability probe suite. ONE file, run unchanged against every engine
// through the same contract the SSR bundle uses: it assigns globalThis.ssr_render
// (quickjs / boa / bun) AND a globalThis.SSR = { render } object (ssr_rs reads the
// object named by the Vite entry point). The host calls render(propsJson); we dispatch
// on a `phase` field:
//   {"phase":"sync"}           -> run every synchronous probe, return the results array
//   {"phase":"async-start"}    -> kick off async probes (promises/timers/io), return fast
//   {"phase":"async-collect"}  -> read whatever resolved, return the results object
//   {"phase":"async-collect","promise":true} -> same, but return a Promise so ssr_rs's
//       render_to_string busy-pumps the microtask queue to completion (its only pump hook).
//
// Every result is {head, body} JSON (the engines parse that); `head` carries the probe
// payload as a JSON string. Classification per probe: ok / absent / wrong / err.
// SyntaxError => absent (the engine cannot even parse the feature). The suite itself stays
// ES2017 at top level; anything newer is tested inside `new Function('...')` so an engine
// that can't parse it fails that one probe instead of the whole file.

(function () {
  'use strict';

  var ABSENT = { __absent: true };
  function det(ok, d) { return { __det: true, __ok: ok, __detail: d }; }
  function trunc(s) { s = String(s); return s.length > 90 ? s.slice(0, 87) + '...' : s; }

  // Run a probe fn and classify the outcome.
  function classify(fn) {
    try {
      var v = fn();
      if (v === ABSENT) return { status: 'absent', detail: '' };
      if (v === true) return { status: 'ok', detail: '' };
      if (v === false) return { status: 'wrong', detail: '' };
      if (v && v.__det) return { status: v.__ok === false ? 'wrong' : 'ok', detail: trunc(v.__detail) };
      return { status: 'ok', detail: trunc(v) };
    } catch (e) {
      var nm = e && e.name;
      var msg = (e && e.message) || String(e);
      if (nm === 'SyntaxError') return { status: 'absent', detail: trunc(msg) };
      return { status: 'err', detail: trunc(msg) };
    }
  }

  // [category, name, fn]. fn returns true | false | ABSENT | det(ok,detail) | a value.
  var SYNC = [
    // ECMAScript language / version skew
    ['lang', 'globalThis', function () { return typeof globalThis === 'object'; }],
    ['lang', 'Object.hasOwn', function () { if (typeof Object.hasOwn !== 'function') return ABSENT; return Object.hasOwn({ a: 1 }, 'a'); }],
    ['lang', 'Object.fromEntries', function () { if (typeof Object.fromEntries !== 'function') return ABSENT; return Object.fromEntries([['a', 1]]).a === 1; }],
    ['lang', 'Array.prototype.at', function () { if (typeof [].at !== 'function') return ABSENT; return [1, 2, 3].at(-1) === 3; }],
    ['lang', 'Array.prototype.findLast', function () { if (typeof [].findLast !== 'function') return ABSENT; return [1, 2, 3].findLast(function (x) { return x < 3; }) === 2; }],
    ['lang', 'Array.prototype.flatMap', function () { if (typeof [].flatMap !== 'function') return ABSENT; return [1, 2].flatMap(function (x) { return [x, x]; }).length === 4; }],
    ['lang', 'Array.prototype.toSorted (copy)', function () { if (typeof [].toSorted !== 'function') return ABSENT; var a = [3, 1, 2]; var b = a.toSorted(); return b[0] === 1 && a[0] === 3; }],
    ['lang', 'Array.prototype.with (copy)', function () { if (typeof [].with !== 'function') return ABSENT; var a = [1, 2, 3]; return a.with(1, 9)[1] === 9 && a[1] === 2; }],
    ['lang', 'String.prototype.replaceAll', function () { if (typeof ''.replaceAll !== 'function') return ABSENT; return 'aaa'.replaceAll('a', 'b') === 'bbb'; }],
    ['lang', 'String.prototype.at', function () { if (typeof ''.at !== 'function') return ABSENT; return 'abc'.at(-1) === 'c'; }],
    ['lang', 'structuredClone', function () { if (typeof structuredClone !== 'function') return ABSENT; var o = { a: [1, 2] }; var c = structuredClone(o); c.a[0] = 9; return o.a[0] === 1; }],
    ['lang', 'Promise.allSettled', function () { if (!Promise.allSettled) return ABSENT; return true; }],
    ['lang', 'Promise.any', function () { if (!Promise.any) return ABSENT; return true; }],
    ['lang', 'Promise.withResolvers', function () { if (!Promise.withResolvers) return ABSENT; var w = Promise.withResolvers(); return typeof w.resolve === 'function'; }],
    ['lang', 'Array.fromAsync', function () { if (!Array.fromAsync) return ABSENT; return true; }],
    ['lang', 'Object.groupBy', function () { if (!Object.groupBy) return ABSENT; var g = Object.groupBy([1, 2, 3, 4], function (x) { return x % 2 ? 'o' : 'e'; }); return g.e.length === 2; }],
    ['lang', 'Map.groupBy', function () { if (!Map.groupBy) return ABSENT; return true; }],
    ['lang', 'Iterator helpers (.map)', function () { var it = [1, 2, 3].values(); if (typeof it.map !== 'function') return ABSENT; return it.map(function (x) { return x * 2; }).next().value === 2; }],
    ['lang', 'WeakRef', function () { if (typeof WeakRef === 'undefined') return ABSENT; return typeof new WeakRef({}).deref === 'function'; }],
    ['lang', 'FinalizationRegistry', function () { if (typeof FinalizationRegistry === 'undefined') return ABSENT; return true; }],
    ['lang', 'BigInt 2n**64n', function () { if (typeof BigInt === 'undefined') return ABSENT; return det((BigInt(2) ** BigInt(64)).toString() === '18446744073709551616', (BigInt(2) ** BigInt(64)).toString()); }],
    ['lang', 'Atomics + SharedArrayBuffer', function () { if (typeof SharedArrayBuffer === 'undefined' || typeof Atomics === 'undefined') return ABSENT; var ta = new Int32Array(new SharedArrayBuffer(8)); Atomics.store(ta, 0, 5); return Atomics.load(ta, 0) === 5; }],
    ['lang', 'Float16Array', function () { if (typeof Float16Array === 'undefined') return ABSENT; return new Float16Array(1).length === 1; }],
    ['lang', 'Error cause', function () { var e = new Error('x', { cause: 42 }); return det(e.cause === 42, 'cause=' + e.cause); }],
    ['lang', 'RegExp named groups', function () { return new Function('var m="2024-01".match(/(?<y>[0-9]{4})/);return m.groups.y==="2024"')(); }],
    ['lang', 'RegExp lookbehind', function () { return new Function('return /(?<=x)y/.test("xy")')(); }],
    ['lang', 'RegExp /v flag (unicodeSets)', function () { return new Function('return /[a-z]/v.test("a")')(); }],
    ['lang', 'logical assignment ??=', function () { return new Function('var a=null;a ??= 7;var b=1;b ||= 2;return a===7&&b===1')(); }],
    ['lang', 'numeric separators', function () { return new Function('return 1_000_000===1000000')(); }],
    ['lang', 'private fields + methods', function () { return new Function('class C{#x=5;m(){return this.#x}}return new C().m()===5')(); }],
    ['lang', 'static init blocks', function () { return new Function('class C{static x;static{C.x=9}}return C.x===9')(); }],
    ['lang', 'using / Symbol.dispose', function () { return new Function('var log=[];{using r={[Symbol.dispose](){log.push(1)}};}return log.length===1')(); }],
    ['lang', 'optional chain + nullish', function () { return new Function('var o=null;return (o?.x ?? "d")==="d"')(); }],

    // Intl / ICU (locale + timezone data)
    ['intl', 'Intl present', function () { if (typeof Intl === 'undefined') return ABSENT; return true; }],
    ['intl', 'Intl.NumberFormat', function () { if (typeof Intl === 'undefined' || !Intl.NumberFormat) return ABSENT; var s = new Intl.NumberFormat('en-US').format(1234.5); return det(s === '1,234.5', s); }],
    ['intl', 'Intl.NumberFormat currency', function () { if (typeof Intl === 'undefined' || !Intl.NumberFormat) return ABSENT; var s = new Intl.NumberFormat('de-DE', { style: 'currency', currency: 'EUR' }).format(5); return det(/€/.test(s), s); }],
    ['intl', 'Intl.DateTimeFormat timeZone', function () { if (typeof Intl === 'undefined' || !Intl.DateTimeFormat) return ABSENT; var s = new Intl.DateTimeFormat('en-GB', { timeZone: 'Asia/Tokyo', hour: '2-digit', minute: '2-digit', hour12: false }).format(new Date(0)); return det(true, 'epoch@Tokyo=' + s); }],
    // Epoch (1970-01-01T00:00Z) in New York is 1969-12-31 19:00, so the tz signal is the day
    // rolling back to 12/31 — not the year string (Intl renders it 2-digit, e.g. "12/31/69").
    ['intl', 'Date.toLocaleString timeZone', function () { var s = new Date(0).toLocaleString('en-US', { timeZone: 'America/New_York' }); return det(/12\/31|1969/.test(s), s); }],
    ['intl', 'Intl.Collator (locale sort)', function () { if (typeof Intl === 'undefined' || !Intl.Collator) return ABSENT; var arr = ['z', 'a', 'ä']; arr.sort(new Intl.Collator('de').compare); return det(true, arr.join('')); }],
    ['intl', 'Intl.PluralRules', function () { if (typeof Intl === 'undefined' || !Intl.PluralRules) return ABSENT; return det(true, new Intl.PluralRules('en').select(1) + '/' + new Intl.PluralRules('en').select(2)); }],
    ['intl', 'Intl.RelativeTimeFormat', function () { if (typeof Intl === 'undefined' || !Intl.RelativeTimeFormat) return ABSENT; return det(true, new Intl.RelativeTimeFormat('en').format(-1, 'day')); }],
    ['intl', 'Intl.ListFormat', function () { if (typeof Intl === 'undefined' || !Intl.ListFormat) return ABSENT; return det(true, new Intl.ListFormat('en').format(['a', 'b', 'c'])); }],
    ['intl', 'Intl.DisplayNames', function () { if (typeof Intl === 'undefined' || !Intl.DisplayNames) return ABSENT; return det(true, new Intl.DisplayNames(['en'], { type: 'region' }).of('US')); }],
    ['intl', 'Intl.Segmenter', function () { if (typeof Intl === 'undefined' || !Intl.Segmenter) return ABSENT; var seg = new Intl.Segmenter('en', { granularity: 'word' }); var n = 0; var iter = seg.segment('hi there world')[Symbol.iterator](); while (!iter.next().done) n++; return det(true, 'segments=' + n); }],
    ['intl', 'localeCompare(locale)', function () { return det('ä'.localeCompare('z', 'de') < 0, 'ä<z(de)'); }],
    ['intl', 'String.normalize NFC/NFD', function () { var a = 'é'; var b = 'é'; return a.normalize('NFC') === b.normalize('NFC'); }],
    ['intl', 'toLocaleUpperCase(tr)', function () { var u = 'i'.toLocaleUpperCase('tr'); return det(u === 'İ', 'i->' + u); }],

    // Web platform
    ['web', 'URL + searchParams', function () { if (typeof URL === 'undefined') return ABSENT; return new URL('https://a.com/p?x=1#h').searchParams.get('x') === '1'; }],
    ['web', 'URLSearchParams', function () { if (typeof URLSearchParams === 'undefined') return ABSENT; return new URLSearchParams('a=1&a=2').getAll('a').length === 2; }],
    ['web', 'URLPattern', function () { if (typeof URLPattern === 'undefined') return ABSENT; return new URLPattern({ pathname: '/u/:id' }).test('https://x.com/u/5'); }],
    ['web', 'TextEncoder', function () { if (typeof TextEncoder === 'undefined') return ABSENT; return new TextEncoder().encode('héllo').length === 6; }],
    ['web', 'TextDecoder utf-8', function () { if (typeof TextDecoder === 'undefined') return ABSENT; return new TextDecoder().decode(new Uint8Array([104, 105])) === 'hi'; }],
    ['web', 'TextDecoder legacy gbk (ICU)', function () { if (typeof TextDecoder === 'undefined') return ABSENT; var s = new TextDecoder('gbk').decode(new Uint8Array([0xc4, 0xe3])); return det(s === '你', 'gbk->' + s); }],
    ['web', 'btoa / atob', function () { if (typeof btoa === 'undefined') return ABSENT; return btoa('hi') === 'aGk=' && atob('aGk=') === 'hi'; }],
    ['web', 'crypto.randomUUID', function () { if (typeof crypto === 'undefined' || !crypto.randomUUID) return ABSENT; return /^[0-9a-f]{8}-[0-9a-f]{4}-/.test(crypto.randomUUID()); }],
    ['web', 'crypto.getRandomValues', function () { if (typeof crypto === 'undefined' || !crypto.getRandomValues) return ABSENT; var a = new Uint8Array(4); crypto.getRandomValues(a); return a.length === 4; }],
    ['web', 'crypto.subtle present', function () { if (typeof crypto === 'undefined' || !crypto.subtle) return ABSENT; return typeof crypto.subtle.digest === 'function'; }],
    ['web', 'fetch present', function () { if (typeof fetch === 'undefined') return ABSENT; return typeof fetch === 'function'; }],
    ['web', 'Response / Headers', function () { if (typeof Response === 'undefined' || typeof Headers === 'undefined') return ABSENT; var h = new Headers({ a: '1' }); return new Response('x').status === 200 && h.get('a') === '1'; }],
    ['web', 'Blob', function () { if (typeof Blob === 'undefined') return ABSENT; return new Blob(['ab']).size === 2; }],
    ['web', 'File', function () { if (typeof File === 'undefined') return ABSENT; return new File(['x'], 'f.txt').name === 'f.txt'; }],
    ['web', 'FormData', function () { if (typeof FormData === 'undefined') return ABSENT; var f = new FormData(); f.append('a', '1'); return f.get('a') === '1'; }],
    ['web', 'ReadableStream', function () { if (typeof ReadableStream === 'undefined') return ABSENT; return true; }],
    ['web', 'TransformStream', function () { if (typeof TransformStream === 'undefined') return ABSENT; return true; }],
    ['web', 'CompressionStream', function () { if (typeof CompressionStream === 'undefined') return ABSENT; return true; }],
    ['web', 'AbortController', function () { if (typeof AbortController === 'undefined') return ABSENT; var c = new AbortController(); c.abort(); return c.signal.aborted === true; }],
    ['web', 'Event / EventTarget', function () { if (typeof EventTarget === 'undefined' || typeof Event === 'undefined') return ABSENT; var t = new EventTarget(); var got = false; t.addEventListener('x', function () { got = true; }); t.dispatchEvent(new Event('x')); return got; }],
    ['web', 'MessageChannel', function () { if (typeof MessageChannel === 'undefined') return ABSENT; return !!new MessageChannel().port1; }],
    ['web', 'queueMicrotask present', function () { if (typeof queueMicrotask === 'undefined') return ABSENT; return typeof queueMicrotask === 'function'; }],
    ['web', 'performance.now', function () { if (typeof performance === 'undefined' || !performance.now) return ABSENT; return typeof performance.now() === 'number'; }],
    ['web', 'navigator', function () { if (typeof navigator === 'undefined') return ABSENT; return det(true, trunc(navigator.userAgent)); }],
    ['web', 'WebSocket present', function () { if (typeof WebSocket === 'undefined') return ABSENT; return typeof WebSocket === 'function'; }],
    ['web', 'console.log', function () { if (typeof console === 'undefined' || !console.log) return ABSENT; return true; }],
    ['web', 'setTimeout present', function () { if (typeof setTimeout === 'undefined') return ABSENT; return typeof setTimeout === 'function'; }],
    ['web', 'setInterval present', function () { if (typeof setInterval === 'undefined') return ABSENT; return typeof setInterval === 'function'; }],
    ['web', 'requestAnimationFrame', function () { if (typeof requestAnimationFrame === 'undefined') return ABSENT; return true; }],

    // Node compat / runtime
    ['node', 'process.versions', function () { if (typeof process === 'undefined') return ABSENT; return det(true, 'node=' + (process.versions && process.versions.node)); }],
    ['node', 'process.platform', function () { if (typeof process === 'undefined') return ABSENT; return det(true, 'platform=' + process.platform); }],
    ['node', 'process.hrtime.bigint', function () { if (typeof process === 'undefined' || !process.hrtime || !process.hrtime.bigint) return ABSENT; return typeof process.hrtime.bigint() === 'bigint'; }],
    ['node', 'Buffer', function () { if (typeof Buffer === 'undefined') return ABSENT; return Buffer.from('hi').toString('base64') === 'aGk='; }],
    ['node', 'global', function () { if (typeof global === 'undefined') return ABSENT; return true; }],
    ['node', 'require present', function () { if (typeof require === 'undefined') return ABSENT; return typeof require === 'function'; }],
    ['node', "require('node:crypto')", function () { if (typeof require === 'undefined') return ABSENT; return require('node:crypto').createHash('sha256').update('a').digest('hex').slice(0, 8) === 'ca978112'; }],
    ['node', "require('node:path')", function () { if (typeof require === 'undefined') return ABSENT; return require('node:path').join('a', 'b') === 'a/b'; }],
    ['node', "require('node:os')", function () { if (typeof require === 'undefined') return ABSENT; return det(true, 'platform=' + require('node:os').platform()); }],
    ['node', "require('node:fs')", function () { if (typeof require === 'undefined') return ABSENT; return typeof require('node:fs').existsSync === 'function'; }],
    ['node', "require('node:zlib') gzip", function () { if (typeof require === 'undefined') return ABSENT; return require('node:zlib').gzipSync(Buffer.from('hi')).length > 0; }],
    ['node', "require('node:events')", function () { if (typeof require === 'undefined') return ABSENT; var EE = require('node:events'); var e = new EE(); var got = false; e.on('x', function () { got = true; }); e.emit('x'); return got; }],
    ['node', "require('tiny-dep') npm pkg", function () { if (typeof require === 'undefined') return ABSENT; var d = require('tiny-dep'); return det(true, d.greet('world') + ' / ' + d.hash('hello')); }],
    ['node', 'dynamic import() parses', function () { return new Function('import("data:text/javascript,export default 1");return true')(); }],
  ];

  // Async probes: kicked off in async-start, read back in async-collect.
  // Each writes asyncResults[name] = {status, detail}. Names never written stay 'pending'
  // (the engine has no event loop / never drove the work to completion).
  var asyncResults = {};
  var ASYNC_NAMES = ['Promise.then microtask', 'async/await', 'queueMicrotask', 'Promise.all', 'Promise.allSettled', 'setTimeout(0) fires', 'setInterval fires', 'crypto.subtle.digest SHA-256', 'Blob.text()', 'fetch() resolves', 'dynamic import() resolves'];

  function aset(name, status, detail) { asyncResults[name] = { status: status, detail: detail ? trunc(detail) : '' }; }
  function aok(name, ok, detail) { aset(name, ok ? 'ok' : 'wrong', detail); }
  function guard(name, fn) { try { fn(); } catch (e) { var nm = e && e.name; aset(name, nm === 'SyntaxError' || nm === 'ReferenceError' ? 'absent' : 'err', (e && e.message) || String(e)); } }

  function startAsync() {
    asyncResults = {};
    guard('Promise.then microtask', function () { Promise.resolve(41).then(function (v) { aok('Promise.then microtask', v + 1 === 42, 'v=' + (v + 1)); }); });
    guard('async/await', function () { (function () { return new Function('cb', 'return (async()=>{var v=await Promise.resolve("x");cb(v)})()')(function (v) { aok('async/await', v === 'x', v); }); })(); });
    guard('queueMicrotask', function () { if (typeof queueMicrotask === 'undefined') { aset('queueMicrotask', 'absent', ''); return; } queueMicrotask(function () { aok('queueMicrotask', true, 'fired'); }); });
    guard('Promise.all', function () { Promise.all([Promise.resolve(1), Promise.resolve(2)]).then(function (a) { aok('Promise.all', a[1] === 2, JSON.stringify(a)); }); });
    guard('Promise.allSettled', function () { if (!Promise.allSettled) { aset('Promise.allSettled', 'absent', ''); return; } Promise.allSettled([Promise.resolve(1), Promise.reject(2)]).then(function (a) { aok('Promise.allSettled', a[0].status === 'fulfilled' && a[1].status === 'rejected', a[1].status); }); });
    guard('setTimeout(0) fires', function () { if (typeof setTimeout === 'undefined') { aset('setTimeout(0) fires', 'absent', ''); return; } setTimeout(function () { aok('setTimeout(0) fires', true, 'fired'); }, 0); });
    guard('setInterval fires', function () { if (typeof setInterval === 'undefined') { aset('setInterval fires', 'absent', ''); return; } var n = 0; var id = setInterval(function () { n++; if (n >= 1) { clearInterval(id); aok('setInterval fires', true, 'fired'); } }, 0); });
    guard('crypto.subtle.digest SHA-256', function () { if (typeof crypto === 'undefined' || !crypto.subtle) { aset('crypto.subtle.digest SHA-256', 'absent', ''); return; } crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc')).then(function (buf) { var b0 = new Uint8Array(buf)[0]; aok('crypto.subtle.digest SHA-256', b0 === 0xba, 'byte0=0x' + b0.toString(16)); }, function (e) { aset('crypto.subtle.digest SHA-256', 'err', String(e)); }); });
    guard('Blob.text()', function () { if (typeof Blob === 'undefined') { aset('Blob.text()', 'absent', ''); return; } new Blob(['hi']).text().then(function (t) { aok('Blob.text()', t === 'hi', t); }); });
    guard('fetch() resolves', function () { if (typeof fetch === 'undefined') { aset('fetch() resolves', 'absent', ''); return; } fetch('https://example.com').then(function (r) { aok('fetch() resolves', r.status === 200, 'status=' + r.status); }, function (e) { aset('fetch() resolves', 'err', String(e)); }); });
    guard('dynamic import() resolves', function () { try { var p = new Function('return import("data:text/javascript,export default 7")')(); p.then(function (m) { aok('dynamic import() resolves', m && m.default === 7, 'default=' + (m && m.default)); }, function (e) { aset('dynamic import() resolves', 'err', String(e)); }); } catch (e) { aset('dynamic import() resolves', e && e.name === 'SyntaxError' ? 'absent' : 'err', String(e)); } });
    return 'started';
  }

  function collectAsync() {
    for (var i = 0; i < ASYNC_NAMES.length; i++) {
      var n = ASYNC_NAMES[i];
      if (!asyncResults[n]) asyncResults[n] = { status: 'pending', detail: 'never resolved (no event loop)' };
    }
    return JSON.stringify(asyncResults);
  }

  function runSync() {
    var out = [];
    for (var i = 0; i < SYNC.length; i++) {
      var p = SYNC[i];
      var r = classify(p[2]);
      out.push({ cat: p[0], name: p[1], status: r.status, detail: r.detail || '' });
    }
    return JSON.stringify(out);
  }

  function wrap(s) { return JSON.stringify({ head: s, body: '' }); }

  // Return a single async op as a Promise so a host that can await a specific promise
  // (Bun's wait_for_promise) drives threadpool/network work to completion — the @tick path
  // only runs ready callbacks and never carries these to done. Bare engines never ask for
  // this phase (they lack crypto.subtle / fetch entirely).
  function awaitOne(which) {
    if (which === 'subtle') {
      return crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc')).then(function (buf) {
        var b0 = new Uint8Array(buf)[0];
        return wrap(JSON.stringify({ 'crypto.subtle.digest SHA-256': { status: b0 === 0xba ? 'ok' : 'wrong', detail: 'byte0=0x' + b0.toString(16) } }));
      });
    }
    if (which === 'fetch') {
      return fetch('https://example.com').then(function (r) {
        return wrap(JSON.stringify({ 'fetch() resolves': { status: r.status === 200 ? 'ok' : 'wrong', detail: 'status=' + r.status } }));
      });
    }
    return wrap('{}');
  }

  function render(input) {
    var phase = 'sync', promise = false, which = null;
    try { var p = JSON.parse(input); if (p) { if (p.phase) phase = p.phase; if (p.promise) promise = true; if (p.which) which = p.which; } } catch (e) {}
    if (phase === 'async-start') return wrap(startAsync());
    if (phase === 'await') return awaitOne(which);
    if (phase === 'async-collect') {
      if (promise) return Promise.resolve().then(function () { return wrap(collectAsync()); });
      return wrap(collectAsync());
    }
    return wrap(runSync());
  }

  globalThis.ssr_render = render;
  globalThis.SSR = { render: render };
})();

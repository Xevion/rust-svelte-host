# rust-svelte-host

A Rust process that embeds a JavaScript engine and renders Svelte server-side,
in-process, with no Node at runtime. The inverse of napi-rs: Rust owns the socket,
the event loop, and the lifecycle; JS is a guest function called as
`props in, {head, body} out`.

The same Svelte bundle runs unmodified inside four embeddable engines — **V8** (via
`ssr_rs`), **QuickJS** (interpreter, no JIT), **Boa** (pure Rust, no FFI), and
**deno_core** (the same V8 plus a mountable Web platform) — with a documented recipe
for embedding **Bun**/JSC as a whole runtime besides. The question isn't "can Rust
render Svelte once" but **which engines can host it and how they compare**.

## The demo: Mandelbrot Explorer

A fractal explorer that only makes sense *because* it's server-rendered:

- **Rust computes every pixel.** `crates/mandelbrot` (rayon) renders the fractal to a PNG;
  the JS engine never touches a pixel loop.
- **The first byte is already correct.** The viewport lives in the URL
  (`/?cx=...&cy=...&scale=...`); the host renders that region into the initial HTML as a data-URI.
  `curl` any URL with JS off and you get the fractal plus the gallery.
- **Server-owned state.** "Save this spot" POSTs a viewport; the host stores it, renders a
  thumbnail, and reads the gallery mid-render into every page.
- **Hydration takes over.** Drag to pan, scroll to zoom; the client warps the loaded image
  for instant feedback and fetches the crisp `/region.png` (no engine in that loop).

## How it fits together

```
  build time (Node/Vite)            run time (one Rust process)
.svelte ------------->  app/dist/ssr/entry-server.js  (IIFE: globalThis.ssr_render)
                                         |
             props JSON (viewport, fractal data-URI, discoveries, server time)
                                         v
   crates/mandelbrot --->  +----- embedded engine ------+ -- {head, body} -->  HTML shell
   (rayon PNG render) <----| V8 / QuickJS / Boa / deno   | <-- /region.png ---- (pan / zoom)
                           +----------------------------+
   app/dist/client/  ----------------------------------- served at /client -- (hydration)
```

- **Dev:** the host reads `entry-server.js` from disk per request; `vite build --watch`
  regenerates it on each `.svelte` edit, so a refresh shows the change with no `cargo` rebuild.
- **Release:** the same bundle is `include_str!`'d into the binary; no Node, no files.
- **Engine** is a compile-time feature; you build only the one you're testing.
- Engine calls run under `catch_unwind`, and the tokio runtime uses a 16 MB worker stack so
  Boa's recursive interpreter doesn't overflow (a stack overflow aborts and can't be caught).

## Workspace

```
crates/
  host-core/      SsrEngine trait + shared types
  mandelbrot/     rayon fractal compute -> PNG -> data-URI (no engine dep)
  engine-v8/      V8 via ssr_rs        (reference path; heavy compile; !Send)
  engine-quickjs/ QuickJS via rquickjs (tiny, fast compile, interpreter)
  engine-boa/     Boa, pure Rust       (needs git main + a large render stack)
  engine-deno/    deno_core            (same V8 as ssr_rs + mountable Web platform)
  server/         Axum host; picks the engine via a cargo feature
  bench/          cross-engine render benchmark
  probe/          cross-engine JS capability matrix harness
  boundary/       Rust<->JS boundary harness (zero-copy reads + live host object)
app/              Svelte 5 + Vite (entry-server IIFE + entry-client hydrate)

Bun/JSC is the fifth engine, embedded as a whole runtime rather than a crate — a
documented, reproducible recipe, not a default the server ships.
```

## Quickstart

```bash
just setup          # one-time: cd app && npm install
just build-app      # produces app/dist/{ssr,client}/

just run quickjs    # fast compile, runs the explorer  -> http://127.0.0.1:3000
just run v8         # heavy first compile, the reference path
just run boa        # pure-Rust engine
just run deno       # deno_core: V8 + the mounted Web platform (strongest embeddable)
just run            # stub: no JS compiled, just proves the HTTP/bundle/asset harness

just bench          # cold init, bundle eval, render p50/p99, RSS, per engine
just probe          # run the capability suite per engine -> regenerate the matrix
just boundary       # zero-copy struct reads + the live JS->Rust host object

# Hot loop: terminal A keeps the bundle fresh, terminal B runs the host.
just watch-app
just run quickjs    # refresh after edits, no cargo rebuild
```

## Notes

- **Boa** needs `boa_engine` newer than the 0.21.1 release (which aborts on the bundle,
  upstream #5351) and a >=4 MB render-thread stack; it's pinned to git `main`.
- **deno** shares ssr_rs's exact V8, so it's pinned to `deno_core =0.344.1` (the v8-135
  version the `deno_*` extension set targets; a newer deno_core would pull a second,
  conflicting `v8` crate). It mounts the Web platform and drives a real event loop, so
  unlike the bare engines its timers fire and `crypto.subtle` works — but `fetch` is
  deliberately left unmounted (the `deno_net`/TLS dependency cascade).
- **SSR code is pure-ECMAScript only.** Bare engines have no Web platform: no
  `URLSearchParams`, `fetch`, `URL`, `TextEncoder`, timers. Anything on the SSR path uses
  ECMAScript built-ins; Web APIs live in client-only handlers and `$effect`.

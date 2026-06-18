set shell := ["bash", "-cu"]

# List recipes
default:
    @just --list

# Install the app's JS toolchain (Svelte/Vite). One-time.
setup:
    cd app && npm install

# Build both Svelte bundles (client + server IIFE) into app/dist/
build-app:
    cd app && npm run build

# Rebuild the server bundle on every .svelte edit. No cargo rebuild involved;
# the running host re-reads the bundle per request in dev.
watch-app:
    cd app && npm run watch

# Functional check of the SSR bundle in Node.
smoke:
    node app/scripts/smoke-node.mjs

# Run the host with an engine. e.g. `just run quickjs`
run engine="stub":
    cargo run -p server --no-default-features --features {{engine}}

# Benchmark each engine against the explorer render (cold init, eval, render p50/p99, RSS).
# Release build so the numbers are real; one process per engine (one engine per build).
bench:
    cd app && npm run build
    cargo run -q -p bench --release --no-default-features --features quickjs
    cargo run -q -p bench --release --no-default-features --features v8
    cargo run -q -p bench --release --no-default-features --features boa

# Measure the Rust<->JS boundary: zero-copy struct access (DataView / class getter / TypedArray /
# copy-once) and a live host object proving genuine JS->Rust interop + per-crossing overhead.
# Release so the JIT/interpreter gap is real; one process per engine (one engine per build).
boundary:
    cargo run -q -p boundary --release --no-default-features --features v8
    cargo run -q -p boundary --release --no-default-features --features quickjs
    cargo run -q -p boundary --release --no-default-features --features boa

# Probe every engine's JS capability surface and regenerate the matrix in docs/capability-matrix.md.
# The 3 in-process engines run here; the Bun column comes from the external fork consumer (F12) —
# set RSH_BUN_CONSUMER (binary) + RSH_BUN_CWD (a dir with node_modules for the npm probe) to refresh
# it, else the committed probes/results/bun.raw is reused.
probe:
    mkdir -p probes/results
    cargo run -q -p probe --no-default-features --features quickjs > probes/results/quickjs.json
    cargo run -q -p probe --no-default-features --features boa > probes/results/boa.json
    cargo run -q -p probe --no-default-features --features v8 > probes/results/v8.json
    cargo run -q -p probe --no-default-features --features deno > probes/results/deno.json
    [ -n "${RSH_BUN_CONSUMER:-}" ] && env -C "${RSH_BUN_CWD:-.}" "$RSH_BUN_CONSUMER" "$PWD/probes/suite.js" '{"phase":"sync"};{"phase":"async-start"};@tick;@tick;@tick;@tick;{"phase":"async-collect"};@await:{"phase":"await","which":"subtle"};@await:{"phase":"await","which":"fetch"}' > probes/results/bun.raw || true
    node probes/aggregate.mjs

# Typecheck the workspace.
check:
    cargo check --workspace

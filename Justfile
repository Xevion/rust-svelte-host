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

# Typecheck the workspace.
check:
    cargo check --workspace

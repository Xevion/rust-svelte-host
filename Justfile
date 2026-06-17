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

# Typecheck the workspace.
check:
    cargo check --workspace

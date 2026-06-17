# rust-svelte-host

A Rust process that embeds a JavaScript engine and renders Svelte server-side,
in-process, with no Node at runtime. The inverse of napi-rs: Rust owns the
process and JS is a guest function (props in, {head, body} out).

The same Svelte bundle is meant to run unmodified across several engines (V8,
QuickJS, Boa) to compare what each can host.

See `crates/host-core` for the engine contract.

// Functional smoke test for the SSR bundle, run in Node. Evals the IIFE exactly like an
// embedded engine would and calls the global it assigns. (Node has node:async_hooks, so
// this checks render correctness, not bare-engine portability.)
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const code = readFileSync(join(here, "../dist/ssr/entry-server.js"), "utf8");

(0, eval)(code); // indirect eval in global scope; the IIFE sets globalThis.ssr_render

const render = globalThis.ssr_render;
if (typeof render !== "function") {
  console.error("FAIL: globalThis.ssr_render is not a function after eval");
  process.exit(1);
}

const out = JSON.parse(render(JSON.stringify({ name: "Rust" })));
if (!out.body?.includes("Hello Rust")) {
  console.error("FAIL: render did not greet. Got body:\n" + out.body);
  process.exit(1);
}

console.log("OK: ssr_render ->", JSON.stringify(Object.keys(out)));

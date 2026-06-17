import { hydrate } from "svelte";
import App from "./App.svelte";

// Hydrate over the server-rendered markup using the props the Rust host inlined.
const target = document.getElementById("app");
if (target) {
  hydrate(App, {
    target,
    props: (window as Record<string, unknown>).__PROPS__ ?? {},
  });
}

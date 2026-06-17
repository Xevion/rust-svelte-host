import { render as svelteRender } from "svelte/server";
import App from "./App.svelte";

// Named `render` so ssr_rs finds it via `Ssr::from(source, "")`, and assigned to a global
// so bare engines (QuickJS, Boa) can eval the IIFE and call `globalThis.ssr_render`. One
// bundle, both access patterns. Svelte 5's render() returns { head, body } via getters, so
// we destructure before JSON.stringify (stringifying the result directly yields "{}").
export function render(propsJson?: string): string {
  const props = propsJson ? JSON.parse(propsJson) : {};
  const { head, body } = svelteRender(App, { props });
  return JSON.stringify({ head, body });
}

(globalThis as Record<string, unknown>).ssr_render = render;

import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// One config, two targets selected by env var. `build.ssr` (not `lib` mode) is what puts
// vite-plugin-svelte in server-compile mode; `ssr.noExternal` inlines svelte's internals
// so the server blob has no bare imports a bare engine couldn't resolve.
const server = (process.env.BUILD_TARGET ?? "client") === "server";

export default defineConfig({
  plugins: [svelte()],
  ssr: { noExternal: true },
  build: server
    ? {
        ssr: true,
        outDir: "dist/ssr",
        emptyOutDir: true,
        minify: false, // keep the bundle readable while we debug per-engine quirks
        rollupOptions: {
          input: "src/entry-server.ts",
          output: {
            format: "iife",
            name: "SSR",
            entryFileNames: "entry-server.js",
            chunkFileNames: "[name]-[hash].js",
          },
        },
      }
    : {
        outDir: "dist/client",
        emptyOutDir: true,
        rollupOptions: {
          input: "src/entry-client.ts",
          // Hash-free names so the Rust host can link them from its hand-rolled <head>.
          output: {
            entryFileNames: "entry-client.js",
            assetFileNames: "entry-client.[ext]",
            format: "es",
          },
        },
      },
});

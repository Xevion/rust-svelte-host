<script lang="ts">
  import { untrack } from "svelte";

  type Viewport = {
    cx: number;
    cy: number;
    scale: number;
    maxIter: number;
    width: number;
    height: number;
  };
  type Discovery = {
    id: number;
    name: string;
    cx: number;
    cy: number;
    scale: number;
    maxIter: number;
    createdMs: number;
    mine: boolean;
    thumb: string;
  };
  type Props = {
    viewport: Viewport;
    image: string;
    discoveries?: Discovery[];
    serverTimeMs: number;
  };

  let { viewport, image, discoveries = [], serverTimeMs }: Props = $props();

  // Double-buffered: `base*` is the loaded image on screen, `vp` the live target the user
  // drags/zooms toward. The base is shown transformed toward `vp` until the fresh region
  // finishes loading, so pan/zoom never flash. Props are fixed per SSR, hence untracked.
  let vp = $state(untrack(() => ({ ...viewport })));
  let baseVp = $state(untrack(() => ({ ...viewport })));
  let baseSrc = $state(untrack(() => image));
  let gallery = $state(untrack(() => discoveries));
  let saveName = $state("");

  // Render "ago" against the server clock on both sides so SSR and client agree.
  const skew = untrack(() => serverTimeMs - Date.now());
  let nowMs = $state(untrack(() => serverTimeMs));

  let viewer: HTMLDivElement | undefined = $state();
  let pending: ReturnType<typeof setTimeout> | undefined;
  let drag: { x: number; y: number; cx: number; cy: number } | undefined;

  // Built by hand, not with URLSearchParams: these links render during SSR and
  // URLSearchParams is a Web API bare engines don't have. Viewport fields are numbers,
  // so they stringify URL-safe.
  const query = (v: Viewport) => `cx=${v.cx}&cy=${v.cy}&scale=${v.scale}&iter=${v.maxIter}`;
  const regionUrl = (v: Viewport) => `/region.png?${query(v)}&w=${v.width}&h=${v.height}`;
  const pageUrl = (v: Viewport) => `/?${query(v)}`;

  // Display px per render px, from the never-transformed container so the preview
  // transform can't feed back into the interaction math.
  const ratio = () => (viewer ? viewer.getBoundingClientRect().width / vp.width : 1);

  // Affine-warp the base image (showing `baseVp`) to look like `vp`: pan + zoom in one.
  function transformFor(c: Viewport, v: Viewport): string {
    const s = c.scale / v.scale;
    const r = ratio();
    const tx = (v.width / 2) * (1 - s) + (c.cx - v.cx) / v.scale;
    const ty = (v.height / 2) * (1 - s) + (c.cy - v.cy) / v.scale;
    return `translate(${tx * r}px, ${ty * r}px) scale(${s})`;
  }
  const transform = $derived(transformFor(baseVp, vp));

  // Preload the target region off-screen, then swap it in atomically once it's ready.
  function fetchRegion(target: Viewport, push = true) {
    const url = regionUrl(target);
    const pre = new Image();
    pre.onload = () => {
      baseSrc = url;
      baseVp = target;
    };
    pre.src = url;
    if (push) history.pushState(null, "", pageUrl(target));
  }
  const commitSoon = (delay: number) => {
    clearTimeout(pending);
    pending = setTimeout(() => fetchRegion({ ...vp }), delay);
  };

  function onPointerDown(e: PointerEvent) {
    drag = { x: e.clientX, y: e.clientY, cx: vp.cx, cy: vp.cy };
    viewer?.setPointerCapture(e.pointerId);
  }
  function onPointerMove(e: PointerEvent) {
    if (!drag) return;
    const r = ratio();
    vp = {
      ...vp,
      cx: drag.cx - ((e.clientX - drag.x) / r) * vp.scale,
      cy: drag.cy - ((e.clientY - drag.y) / r) * vp.scale,
    };
  }
  function onPointerUp() {
    if (!drag) return;
    drag = undefined;
    if (vp.cx !== baseVp.cx || vp.cy !== baseVp.cy) commitSoon(0);
  }
  function onWheel(e: WheelEvent) {
    e.preventDefault();
    const rect = viewer!.getBoundingClientRect();
    const r = rect.width / vp.width;
    const mx = (e.clientX - rect.left) / r;
    const my = (e.clientY - rect.top) / r;
    const wx = vp.cx + (mx - vp.width / 2) * vp.scale;
    const wy = vp.cy + (my - vp.height / 2) * vp.scale;
    const newScale = vp.scale * Math.exp(e.deltaY * 0.0015);
    vp = {
      ...vp,
      scale: newScale,
      cx: wx - (mx - vp.width / 2) * newScale,
      cy: wy - (my - vp.height / 2) * newScale,
    };
    commitSoon(110);
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    const name = saveName.trim() || "untitled";
    const optimistic: Discovery = {
      id: -Date.now(),
      name,
      cx: vp.cx,
      cy: vp.cy,
      scale: vp.scale,
      maxIter: vp.maxIter,
      createdMs: Date.now() + skew,
      mine: true,
      thumb: baseSrc,
    };
    gallery = [optimistic, ...gallery];
    saveName = "";
    const res = await fetch("/discoveries", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        name,
        cx: vp.cx,
        cy: vp.cy,
        scale: vp.scale,
        iter: vp.maxIter,
      }),
    });
    if (res.ok) {
      const real: Discovery = await res.json();
      gallery = [real, ...gallery.filter((d) => d.id !== optimistic.id)];
    }
  }

  function reset() {
    vp = { ...viewport };
    baseVp = { ...viewport };
    baseSrc = image;
    history.pushState(null, "", "/");
  }

  // Client-only: wheel needs preventDefault (non-passive), the clock ticks against server
  // time, and back/forward re-renders the URL's region.
  $effect(() => {
    const el = viewer;
    el?.addEventListener("wheel", onWheel, { passive: false });

    const tick = setInterval(() => (nowMs = Date.now() + skew), 1000);

    const onPop = () => {
      const p = new URLSearchParams(location.search);
      if (!p.has("cx")) return reset();
      vp = {
        ...vp,
        cx: +p.get("cx")!,
        cy: +p.get("cy")!,
        scale: +p.get("scale")!,
        maxIter: +(p.get("iter") ?? vp.maxIter),
      };
      fetchRegion({ ...vp }, false); // history already moved; don't push again
    };
    window.addEventListener("popstate", onPop);

    return () => {
      el?.removeEventListener("wheel", onWheel);
      clearInterval(tick);
      window.removeEventListener("popstate", onPop);
    };
  });

  function ago(ms: number): string {
    const s = Math.max(0, Math.round((nowMs - ms) / 1000));
    if (s < 5) return "just now";
    if (s < 60) return `${s}s ago`;
    if (s < 3600) return `${Math.floor(s / 60)}m ago`;
    return `${Math.floor(s / 3600)}h ago`;
  }

  const fmt = (n: number) => (Math.abs(n) < 1e-3 ? n.toExponential(2) : n.toFixed(6));
  const zoom = $derived((3.5 / (vp.scale * vp.width)).toFixed(1));
</script>

<main>
  <header>
    <h1>Mandelbrot Explorer</h1>
    <p>
      Every pixel is computed in Rust. This page arrived server-rendered: drag to pan,
      scroll to zoom, save a spot, and share the URL: whoever opens it gets that exact
      region rendered into their first byte.
    </p>
  </header>

  <div
    class="viewer"
    bind:this={viewer}
    role="application"
    aria-label="fractal viewport"
    style:aspect-ratio="{baseVp.width} / {baseVp.height}"
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
  >
    <img
      src={baseSrc}
      width={baseVp.width}
      height={baseVp.height}
      alt="Mandelbrot set at {fmt(vp.cx)}, {fmt(vp.cy)}"
      draggable="false"
      style:transform={transform}
      style:transform-origin="0 0"
    />
  </div>

  <div class="hud">
    <code>{fmt(vp.cx)} , {fmt(vp.cy)}</code>
    <code>zoom x{zoom}</code>
    <form onsubmit={save}>
      <input
        bind:value={saveName}
        placeholder="name this spot"
        aria-label="discovery name"
      />
      <button type="submit">Save spot</button>
    </form>
    <button type="button" class="ghost" onclick={reset}>Reset</button>
  </div>

  <section class="gallery">
    <h2>Discoveries <span>({gallery.length})</span></h2>
    {#if gallery.length === 0}
      <p class="empty">No saved spots yet. Find something and save it.</p>
    {:else}
      <ul>
        {#each gallery as d (d.id)}
          <li>
            <a href={pageUrl(d)}>
              <img src={d.thumb} alt={d.name} loading="lazy" />
              <span class="name">{d.name}</span>
            </a>
            <span class="meta">
              {#if d.mine}<span class="badge">you</span>{/if}
              {ago(d.createdMs)}
            </span>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
</main>

<style>
  :global(body) {
    margin: 0;
    background: #0b0d12;
    color: #e7e9ee;
    font-family: system-ui, sans-serif;
  }
  main {
    max-width: 60rem;
    margin: 0 auto;
    padding: 2rem 1.25rem 4rem;
  }
  header h1 {
    margin: 0 0 0.25rem;
    font-size: 1.6rem;
  }
  header p {
    margin: 0 0 1.5rem;
    max-width: 44rem;
    color: #aab1c0;
    line-height: 1.5;
  }
  .viewer {
    width: 100%;
    overflow: hidden;
    border-radius: 8px;
    background: #000;
    box-shadow: 0 0 0 1px #1c2230;
    cursor: grab;
    touch-action: none;
  }
  .viewer:active {
    cursor: grabbing;
  }
  .viewer img {
    display: block;
    width: 100%;
    height: auto;
    pointer-events: none;
    user-select: none;
    will-change: transform;
  }
  .hud {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.6rem;
    margin: 0.75rem 0 2rem;
  }
  .hud code {
    background: #141925;
    padding: 0.35rem 0.55rem;
    border-radius: 5px;
    font-size: 0.85rem;
    color: #9fd0ff;
  }
  .hud form {
    display: flex;
    gap: 0.4rem;
    margin-left: auto;
  }
  input {
    background: #141925;
    border: 1px solid #28324a;
    color: inherit;
    border-radius: 5px;
    padding: 0.35rem 0.55rem;
    font: inherit;
  }
  button {
    font: inherit;
    border: 0;
    border-radius: 5px;
    padding: 0.35rem 0.7rem;
    background: #3b6ef5;
    color: white;
    cursor: pointer;
  }
  button.ghost {
    background: #1c2230;
    color: #aab1c0;
  }
  .gallery h2 {
    font-size: 1.05rem;
    margin: 0 0 0.75rem;
  }
  .gallery h2 span {
    color: #6b7385;
    font-weight: 400;
  }
  .empty {
    color: #6b7385;
  }
  .gallery ul {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
    gap: 0.9rem;
  }
  .gallery li {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }
  .gallery a {
    text-decoration: none;
    color: inherit;
    border-radius: 6px;
    overflow: hidden;
    background: #141925;
    box-shadow: 0 0 0 1px #1c2230;
  }
  .gallery a img {
    display: block;
    width: 100%;
    aspect-ratio: 3 / 2;
    object-fit: cover;
  }
  .gallery .name {
    display: block;
    padding: 0.4rem 0.55rem;
    font-size: 0.85rem;
  }
  .gallery .meta {
    font-size: 0.75rem;
    color: #6b7385;
    display: flex;
    gap: 0.4rem;
    align-items: center;
  }
  .badge {
    background: #24407a;
    color: #cfe0ff;
    border-radius: 4px;
    padding: 0.05rem 0.35rem;
    font-size: 0.7rem;
  }
</style>

<script lang="ts">
  let { name = "world" }: { name?: string } = $props();
</script>

<main>
  <h1>Hello {name}</h1>
  <p>Server-rendered by Rust, hydrated by Svelte.</p>
</main>

<style>
  :global(body) {
    margin: 0;
    background: #0b0d12;
    color: #e7e9ee;
    font-family: system-ui, sans-serif;
  }
  main {
    max-width: 40rem;
    margin: 0 auto;
    padding: 2rem 1.25rem;
  }
</style>

// Fold the per-engine probe results into one cross-engine capability matrix. Reads the Rust
// harness output (probes/results/{quickjs,boa,v8}.json — each {engine, sync, async}) and the
// Bun consumer's raw stdout (probes/results/bun.raw), prints a terminal summary, and rewrites
// the matrix between the <!-- PROBE-MATRIX --> markers in docs/capability-matrix.md.
//
// The point of the `kind` column: an `absent` cell is not uniform. It says what it would take
// to get the feature where it's missing —
//   ecmascript  the engine's own language support; absent = a real version gap
//   icu         i18n data the engine build ships (or not); V8/ssr_rs bundles ICU, the others don't
//   host-js     the host could wire it in pure JS, no native deps (setTimeout is PROVEN — see
//               engine-v8 test `host_wired_set_timeout_fires`); the engine fully supports it
//   host-native the host must provide real OS/native bindings (network, native crypto, fs, …)

import { readFileSync, writeFileSync, existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const RESULTS = join(ROOT, 'probes', 'results');
const DOCS = join(ROOT, 'docs', 'capability-matrix.md');

// Column order: bare -> bare -> bare+ICU -> bare+ICU+ops -> full runtime.
const COLS = [
  { file: 'quickjs.json', label: 'quickjs' },
  { file: 'boa.json', label: 'boa' },
  { file: 'v8.json', label: 'v8' },
  { file: 'deno.json', label: 'deno' },
  { file: 'bun.raw', label: 'bun', raw: true },
];

const SYM = { ok: '✓', absent: '·', wrong: '✗', err: '✗', pending: '~', missing: ' ' };

// Why a probe is absent where it's absent -> what it would take to add it. Category default with
// per-probe overrides for the web APIs that actually need native bindings vs. a pure-JS shim.
const KIND_BY_CAT = { lang: 'ecmascript', intl: 'icu', web: 'host-js', node: 'host-native' };
const KIND_OVERRIDE = {
  structuredClone: 'host-js', // an HTML/host API, not an ECMAScript built-in
  'TextDecoder legacy gbk (ICU)': 'icu',
  'crypto.randomUUID': 'host-native',
  'crypto.getRandomValues': 'host-native',
  'crypto.subtle present': 'host-native',
  'fetch present': 'host-native',
  'WebSocket present': 'host-native',
  'CompressionStream': 'host-native',
  // async
  'Promise.then microtask': 'ecmascript',
  'async/await': 'ecmascript',
  'queueMicrotask': 'host-js',
  'Promise.all': 'ecmascript',
  'Promise.allSettled': 'ecmascript',
  'setTimeout(0) fires': 'host-js',
  'setInterval fires': 'host-js',
  'crypto.subtle.digest SHA-256': 'host-native',
  'Blob.text()': 'host-js',
  'fetch() resolves': 'host-native',
  'dynamic import() resolves': 'host-native',
};
const kindOf = (cat, name) => KIND_OVERRIDE[name] ?? KIND_BY_CAT[cat] ?? 'host-js';

function parseRustResult(file) {
  const doc = JSON.parse(readFileSync(join(RESULTS, file), 'utf8'));
  const map = new Map();
  for (const p of doc.sync) map.set(`[${p.cat}] ${p.name}`, p.status);
  for (const [name, v] of Object.entries(doc.async)) map.set(`[async] ${name}`, v.status);
  return map;
}

// Bun: the consumer prints one {head,body} line per phase token. head is a JSON string: an
// array (sync) or an object (async collect / await). Merge all async objects, await over collect.
function parseBunRaw(file) {
  const map = new Map();
  const asyncMerged = {};
  for (const line of readFileSync(join(RESULTS, file), 'utf8').split('\n')) {
    if (!line.startsWith('{')) continue;
    let head;
    try { head = JSON.parse(line).head; } catch { continue; }
    if (typeof head !== 'string') continue;
    if (head.startsWith('[')) {
      for (const p of JSON.parse(head)) map.set(`[${p.cat}] ${p.name}`, p.status);
    } else if (head.startsWith('{')) {
      Object.assign(asyncMerged, JSON.parse(head));
    }
  }
  for (const [name, v] of Object.entries(asyncMerged)) map.set(`[async] ${name}`, v.status);
  return map;
}

const data = COLS.map((c) => ({ ...c, map: c.raw ? parseBunRaw(c.file) : parseRustResult(c.file) }));

// Row order: take the union of probe keys in first-seen order across engines (v8 has the most).
const order = [];
const seen = new Set();
for (const d of data) for (const k of d.map.keys()) if (!seen.has(k)) { seen.add(k); order.push(k); }

function cat(key) { return key.slice(1, key.indexOf(']')); }
function name(key) { return key.slice(key.indexOf(']') + 2); }

const CAT_ORDER = ['lang', 'intl', 'web', 'node', 'async'];
order.sort((a, b) => CAT_ORDER.indexOf(cat(a)) - CAT_ORDER.indexOf(cat(b)));

// Build the markdown table.
const head = `| capability | kind | ${data.map((d) => d.label).join(' | ')} |`;
const sep = `|---|---|${data.map(() => ':---:').join('|')}|`;
const rows = order.map((key) => {
  const cells = data.map((d) => SYM[d.map.get(key) ?? 'missing'] ?? '?');
  return `| ${name(key)} <sub>${cat(key)}</sub> | ${kindOf(cat(key), name(key))} | ${cells.join(' | ')} |`;
});

// Per-engine ok counts.
const totals = data.map((d) => {
  let ok = 0, n = 0;
  for (const k of order) { const s = d.map.get(k); if (s === undefined) continue; n++; if (s === 'ok') ok++; }
  return `${d.label} ${ok}/${n}`;
});

const md = [
  '<!-- PROBE-MATRIX:START (generated by probes/aggregate.mjs — do not edit by hand) -->',
  '',
  `Legend: ✓ works · absent ✗ present-but-wrong ~ pending (no host loop). **kind** = what it would take to get the feature where it's absent: \`ecmascript\` engine language gap; \`icu\` engine ships no i18n data; \`host-js\` host can wire in pure JS (e.g. \`setTimeout\`, proven in engine-v8 \`host_wired_set_timeout_fires\`); \`host-native\` needs OS/native bindings.`,
  '',
  `Sync+async **ok counts**: ${totals.join(' · ')}.`,
  '',
  head,
  sep,
  ...rows,
  '',
  '<!-- PROBE-MATRIX:END -->',
].join('\n');

// Terminal summary.
console.log(`\nCapability matrix  (${SYM.ok} ok  ${SYM.absent} absent  ${SYM.wrong} fail  ~ pending)`);
console.log(`ok counts: ${totals.join('  ')}`);
const byKind = {};
for (const key of order) {
  // Count how many engines have this absent, bucketed by kind — a feel for "what's missing and why".
  const k = kindOf(cat(key), name(key));
  byKind[k] = byKind[k] || { absentCells: 0 };
  for (const d of data) if (d.map.get(key) === 'absent') byKind[k].absentCells++;
}
console.log('absent cells by kind:', Object.entries(byKind).map(([k, v]) => `${k}=${v.absentCells}`).join('  '));

// Inject into the docs file between markers (or tell the user where to add them).
if (existsSync(DOCS)) {
  const doc = readFileSync(DOCS, 'utf8');
  const re = /<!-- PROBE-MATRIX:START[\s\S]*?<!-- PROBE-MATRIX:END -->/;
  if (re.test(doc)) {
    writeFileSync(DOCS, doc.replace(re, md));
    console.log(`\nwrote matrix into ${DOCS}`);
  } else {
    const out = join(RESULTS, 'MATRIX.md');
    writeFileSync(out, md);
    console.log(`\nno PROBE-MATRIX markers in ${DOCS}; wrote ${out} — paste it in, or add the markers.`);
  }
}

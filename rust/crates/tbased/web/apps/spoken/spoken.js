// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Spoken: audiobooks, lectures, oral history and language courses. A console app: it is loaded
// by the console's app registry (manifest etc/trillium/apps.d/spoken.toml) and talks only to
// its own API under /spoken. Design notes: docs/spoken-player-ux.md.
(() => {
"use strict";

const SPK = {
  lib: null, libAt: 0, groups: {}, st: null, stAt: 0, covers: {}, q: "", sort: localStorage.getItem("spk.sort") || "title",
  npOpen: false, npTab: "chapters", scrub: localStorage.getItem("spk.scrub") || "chapter", dragging: false, undo: null, tick: 0, timer: null, pop: null,
};
const TABS = [["", "Home"], ["authors", "Authors"], ["series", "Series"], ["categories", "Categories"], ["narrators", "Narrators"], ["collections", "Collections"], ["all", "All titles"]];
const KIND = { audiobook: "Audiobook", lecture: "Lecture course", "oral-history": "Oral history", language: "Language course", "language-course": "Language course", podcast: "Podcast",
  radio: "Radio", "radio-episode": "Radio episode", "audio-drama": "Audio drama", "spoken-word-album": "Spoken-word album", documentary: "Documentary", spoken: "Spoken word" };
const SPEEDS = [0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3];
const SLEEPS = [5, 10, 15, 30, 45, 60, 90];
const ICON = {
  play: '<path d="m7 4 13 8-13 8z" fill="currentColor" stroke="none"/>',
  pause: '<rect x="6" y="4.5" width="4" height="15" rx="1" fill="currentColor" stroke="none"/><rect x="14" y="4.5" width="4" height="15" rx="1" fill="currentColor" stroke="none"/>',
  back: '<path d="M3 12a9 9 0 1 0 3-6.7"/><path d="M3 4v4.5h4.5"/>',
  fwd: '<path d="M21 12a9 9 0 1 1-3-6.7"/><path d="M21 4v4.5h-4.5"/>',
  prev: '<path d="M6 5v14"/><path d="M19 5 9 12l10 7z" fill="currentColor"/>',
  next: '<path d="M18 5v14"/><path d="m5 5 10 7-10 7z" fill="currentColor"/>',
  moon: '<path d="M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z"/>',
  mark: '<path d="M6 3.5h12v17l-6-4.5-6 4.5z"/>',
  list: '<path d="M8 6h13M8 12h13M8 18h13"/><circle cx="3.5" cy="6" r="1" fill="currentColor"/><circle cx="3.5" cy="12" r="1" fill="currentColor"/><circle cx="3.5" cy="18" r="1" fill="currentColor"/>',
  out: '<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>',
  vol: '<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z"/><path d="M15.5 9a4 4 0 0 1 0 6"/>',
  up: '<path d="m6 15 6-6 6 6"/>',
  down: '<path d="m6 9 6 6 6-6"/>',
  check: '<path d="m5 12.5 4.5 4.5L19 7.5"/>',
  search: '<circle cx="11" cy="11" r="6.5"/><path d="m20 20-4.2-4.2"/>',
  undo: '<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11"/>',
  x: '<path d="M6 6l12 12M18 6 6 18"/>',
};
const ic = (n, c = "") => `<svg class="spk-i ${c}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICON[n]}</svg>`;

// ------------------------------------------------------------------ formatting
function dur(ms) {
  const m = Math.round((ms || 0) / 60000);
  if (m < 1) return `${Math.round((ms || 0) / 1000)}s`;
  const h = Math.floor(m / 60);
  return h ? `${h}h ${m % 60}m` : `${m}m`;
}
function clock(ms) {
  const s = Math.max(0, Math.floor((ms || 0) / 1000)), h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${x}` : `${m}:${x}`;
}
const speedLabel = (v) => `${(+v || 1).toFixed(2).replace(/0$/, "").replace(/\.0$/, "")}×`;
const kindLabel = (k) => KIND[k] || (k ? k[0].toUpperCase() + k.slice(1).replace(/-/g, " ") : "Spoken word");
const names = (a) => (a || []).join(", ");
// Category slugs from the sidecars ("old-time-radio", "sci-fi") read better as words.
const CAT = { "sci-fi": "Science fiction", "old-time-radio": "Old-time radio", "oral-history": "Oral history", "local-history": "Local history", "spoken-word-album": "Spoken-word album" };
const catLabel = (c) => CAT[c] || (/^[a-z0-9-]+$/.test(c) ? c[0].toUpperCase() + c.slice(1).replace(/-/g, " ") : c);
const enc = encodeURIComponent;
const route = (r) => "#spoken" + (r ? "/" + r : "");
function hue(s) { let h = 0; for (const c of String(s)) h = (h * 31 + c.charCodeAt(0)) >>> 0; return h % 5; }
const leftMs = (it) => Math.max(0, (it.duration_ms || 0) - ((it.state && it.state.pos_ms) || 0));
const pct = (it) => it.state && it.state.finished ? 100 : it.duration_ms ? Math.min(100, 100 * ((it.state && it.state.pos_ms) || 0) / it.duration_ms) : 0;
const started = (it) => it.state && it.state.started && !it.state.finished && it.state.pos_ms > 0;
function imageSource(it) {
  const src = it.cover_source || (it.summary && it.summary.cover_source) || "";
  if (src === "archive" || src.startsWith("archive:")) return "Archive" + (src.includes(":") ? " (" + src.split(":").slice(1).join(":") + ")" : " (cover.jpg)");
  if (src.startsWith("folder:")) return "In the item folder (" + src.slice(7) + ")";
  if (src.startsWith("embedded:")) return "Embedded in the audio (" + src.slice(9) + ")";
  if (src === "cache") return "Cached published cover (a Pi-local fallback until the archive picture is filed)";
  if (src) return src;
  return "Generated in the console (no picture in the folder yet)";
}

// ------------------------------------------------------------------ data
async function loadLib(force) {
  if (!force && SPK.lib && Date.now() - SPK.libAt < 15000) return SPK.lib;
  SPK.lib = await get("/spoken/library");
  SPK.libAt = Date.now();
  SPK.byId = Object.fromEntries(SPK.lib.items.map((i) => [i.id, i]));
  SPK.groups = {};
  return SPK.lib;
}
async function loadGroups(by) {
  if (!SPK.groups[by]) SPK.groups[by] = (await get(`/spoken/browse?by=${by}`)).groups;
  return SPK.groups[by];
}
async function status() {
  try { SPK.st = await get("/spoken/status"); SPK.stAt = performance.now(); } catch (e) { /* keep the last one */ }
  return SPK.st;
}
function posNow() {
  const st = SPK.st;
  if (!st || !st.item) return 0;
  return Math.min(st.duration_ms, st.pos_ms + (st.playing ? (performance.now() - SPK.stAt) * st.speed : 0));
}
// Chapter at a position, from the item detail if loaded (status carries only the current one).
function chapterAt(chs, pos) {
  let i = 0;
  for (let k = 0; k < chs.length; k++) if (chs[k].start_ms <= pos) i = k;
  return i;
}

// ------------------------------------------------------------------ covers
function cover(it, cls = "") {
  if (it.cover) return `<div class="spk-cv ${cls}" data-cover="${esc(it.id)}" role="img" aria-label="${esc(it.title)} cover"></div>`;
  return generatedCover(it.title, names(it.authors), kindLabel(it.kind), cls);
}
function generatedCover(title, by, kind, cls = "") {
  return `<div class="spk-cv gen h${hue(title)} ${cls}" aria-hidden="true"><span class="mark">Spoken</span><span class="k">${esc(kind)}</span><span class="t">${esc(title)}</span><span class="a">${esc(by)}</span></div>`;
}
function fetchCover(kind, id) {
  const key = kind + ":" + id;
  if (key in SPK.covers) return SPK.covers[key];
  const path = kind === "item" ? `/spoken/items/${enc(id)}/cover`
    : kind === "collection" ? `/spoken/collections/${enc(id)}/cover`
    : `/spoken/series/${enc(id)}/cover`;
  SPK.covers[key] = fetch(`${API}${path}`, { headers: { Authorization: "Bearer " + S.token } })
    .then((r) => (r.ok ? r.blob() : null)).then((b) => (b ? URL.createObjectURL(b) : null)).catch(() => null);
  return SPK.covers[key];
}
function hydrateCovers(root = document) {
  for (const el of $$("[data-cover], [data-cover-col], [data-cover-series]", root)) {
    const kind = el.dataset.cover != null ? "item" : el.dataset.coverCol != null ? "collection" : "series";
    const id = el.dataset.cover || el.dataset.coverCol || el.dataset.coverSeries;
    const set = (u) => { if (u) { el.style.backgroundImage = `url("${u}")`; el.classList.add("has"); el.classList.remove("gen"); } };
    fetchCover(kind, id).then(set);
  }
}

// ------------------------------------------------------------------ pieces
function tile(it, opts = {}) {
  const st = it.state || {};
  const sub = opts.sub ?? names(it.authors);
  const meta = [];
  if (it.series && it.series_index != null && !opts.noSeries) meta.push(`Book ${+it.series_index}`);
  meta.push(st.finished ? "Finished" : started(it) ? `${dur(leftMs(it))} left` : dur(it.duration_ms));
  if (it.unsupported) meta.push("not playable yet");
  return `<a class="spk-tile" href="${route("item/" + enc(it.id))}">
    <div class="spk-cvw">${cover(it)}${st.finished ? `<span class="spk-done" title="Finished">${ic("check")}</span>` : ""}
      ${it.unsupported ? "" : `<button class="spk-tplay" data-play="${esc(it.id)}" aria-label="Play ${esc(it.title)}">${ic("play")}</button>`}</div>
    ${started(it) || st.finished ? `<div class="spk-prog${st.finished ? " fin" : ""}"><i style="width:${pct(it).toFixed(1)}%"></i></div>` : ""}
    <div class="spk-tt">${esc(it.title)}</div>
    <div class="spk-ts">${esc(sub)}</div>
    <div class="spk-tm">${esc(meta.join(" · "))}</div></a>`;
}
function grid(items, opts) { return items.length ? `<div class="spk-grid">${items.map((i) => tile(i, opts)).join("")}</div>` : `<div class="empty">Nothing here yet.</div>`; }
function shelf(title, items, more) {
  if (!items.length) return "";
  return `<section class="spk-shelf"><div class="spk-sh"><h2>${esc(title)}</h2>${more ? `<a class="spk-more" href="${more}">See all</a>` : ""}</div><div class="spk-row">${items.map((i) => tile(i)).join("")}</div></section>`;
}
function continueCard(it) {
  const st = it.state || {};
  return `<div class="spk-cont">
    <a href="${route("item/" + enc(it.id))}" class="spk-cont-cv">${cover(it, "sm")}</a>
    <div class="spk-cont-b">
      <a class="spk-tt" href="${route("item/" + enc(it.id))}">${esc(it.title)}</a>
      <div class="spk-ts">${esc(names(it.authors))}</div>
      <div class="spk-prog"><i style="width:${pct(it).toFixed(1)}%"></i></div>
      <div class="spk-tm">${dur(leftMs(it))} left${st.speed && st.speed !== 1 ? ` · ${speedLabel(st.speed)}` : ""}</div>
    </div>
    <button class="spk-ib big spk-cont-p" data-play="${esc(it.id)}" aria-label="Resume ${esc(it.title)}">${ic("play")}</button></div>`;
}
function sortItems(items, how) {
  const a = items.slice();
  const by = { title: (x, y) => x.sort.localeCompare(y.sort), author: (x, y) => x.author_sort.localeCompare(y.author_sort) || (x.series_index ?? 0) - (y.series_index ?? 0) || x.sort.localeCompare(y.sort),
    added: (x, y) => y.added - x.added, length: (x, y) => y.duration_ms - x.duration_ms, recent: (x, y) => ((y.state && y.state.last_played) || 0) - ((x.state && x.state.last_played) || 0) };
  return a.sort(by[how] || by.title);
}
function matches(it, q) {
  const hay = [it.title, it.series, ...(it.authors || []), ...(it.narrators || []), ...(it.categories || []), kindLabel(it.kind)].join(" ").toLowerCase();
  return q.toLowerCase().split(/\s+/).filter(Boolean).every((w) => hay.includes(w));
}

// ------------------------------------------------------------------ page
async function page(sub) {
  const parts = (sub || "").split("/");
  const tab = ["item", "collection"].includes(parts[0]) ? null : parts[0];
  const main = $("#main");
  const right = `<label class="spk-search">${ic("search")}<input type="search" id="spk-q" placeholder="Title, author, narrator, series" value="${esc(SPK.q)}" aria-label="Search spoken word"></label>
    <button class="btn ghost" id="spk-scan" title="Look for new and changed folders">Rescan</button>`;
  if (!$("#spk-shell")) {
    main.innerHTML = `<div id="spk-shell" class="spk">${head("Spoken", "Audiobooks, lectures, oral history and language courses", right)}
      <nav class="spk-tabs" id="spk-tabs" aria-label="Browse spoken word"></nav><div id="spk-body" class="spk-body"></div></div>
      <div id="spk-bar" class="spk-bar hidden" aria-label="Spoken player"></div><div id="spk-np" class="spk-np hidden" role="dialog" aria-label="Now playing"></div>`;
    $("#spk-q").addEventListener("input", (e) => { SPK.q = e.target.value; debounce("spk-q", () => { if (SPK.q && !location.hash.startsWith("#spoken/all")) location.hash = "spoken/all"; else body(location.hash.slice(8)); }, 180); });
    $("#spk-scan").onclick = rescan;
    if (!SPK.bound) { SPK.bound = true; main.addEventListener("click", (e) => { if (e.target.closest("#spk-shell, #spk-bar, #spk-np")) onClick(e); }); }
  }
  $("#spk-tabs").innerHTML = TABS.map(([k, t]) => `<a href="${route(k)}" class="${(tab ?? "-") === k || (tab === "" && k === "") ? "on" : ""}" ${tab === k ? 'aria-current="page"' : ""}>${t}</a>`).join("");
  ensureTimer();
  await body(sub);
  paintBar();
}

async function body(sub) {
  const el = $("#spk-body");
  if (!el) return;
  const [a, ...rest] = (sub || "").split("/");
  const b = rest.join("/");
  try {
    const [lib] = await Promise.all([loadLib(), SPK.st ? null : status()]);
    if (!lib.items.length && !lib.collections.length) { el.innerHTML = emptyLib(lib); return; }
    if (a === "item") el.innerHTML = await itemPage(decodeURIComponent(b));
    else if (a === "collection") el.innerHTML = collectionPage(decodeURIComponent(b));
    else if (a === "all") el.innerHTML = allPage();
    else if (a === "collections") el.innerHTML = collectionsPage();
    else if (["authors", "series", "categories", "narrators"].includes(a)) el.innerHTML = b ? await groupPage(a, decodeURIComponent(b)) : await groupsPage(a);
    else el.innerHTML = homePage();
  } catch (e) { el.innerHTML = `<div class="pcard"><b>Spoken is not available.</b><div class="muted">${esc(e.message)}</div></div>`; return; }
  hydrateCovers(el);
  const sortSel = $("#spk-sort");
  if (sortSel) sortSel.onchange = () => { SPK.sort = sortSel.value; localStorage.setItem("spk.sort", SPK.sort); body(sub); };
  if (a === "item") paintItemLive();
}

function emptyLib(lib) {
  return `<div class="pcard spk-empty"><h2>No spoken-word items yet</h2>
    <p class="muted">Libraries come from <span class="mono">${esc(lib.config)}</span>. Each library names a root and the folders to scan; one folder per book, lecture course or collection, with an optional <span class="mono">item.yaml</span> sidecar and <span class="mono">Extras/chapters.tsv</span>.</p>
    ${(lib.problems || []).map((p) => `<div class="small badge caution">${esc(p)}</div>`).join("")}</div>`;
}

function homePage() {
  const L = SPK.lib, items = L.items;
  const cont = items.filter(started).sort((x, y) => (y.state.last_played || 0) - (x.state.last_played || 0));
  const recent = sortItems(items, "added").slice(0, 12);
  const cats = {};
  items.forEach((i) => (i.categories || []).forEach((c) => (cats[c] = (cats[c] || 0) + 1)));
  const kinds = {};
  items.forEach((i) => (kinds[i.kind] = (kinds[i.kind] || 0) + 1));
  const total = items.reduce((s, i) => s + i.duration_ms, 0), fin = items.filter((i) => i.state && i.state.finished).length;
  const scanning = L.scanning ? `<div class="spk-note">${esc(L.scanning)}</div>` : "";
  return `${scanning}
    ${cont.length ? `<section class="spk-shelf"><div class="spk-sh"><h2>Continue listening</h2></div><div class="spk-conts">${cont.slice(0, 6).map(continueCard).join("")}</div></section>` : ""}
    ${L.collections.length ? `<section class="spk-shelf"><div class="spk-sh"><h2>Collections</h2><a class="spk-more" href="${route("collections")}">See all</a></div><div class="spk-cols">${L.collections.map(colCard).join("")}</div></section>` : ""}
    <section class="spk-shelf"><div class="spk-sh"><h2>Browse</h2></div>
      <div class="spk-chips"><span class="spk-chl">Kinds</span>${Object.entries(kinds).sort((x, y) => y[1] - x[1]).map(([k, n]) => `<a class="chip" href="#spoken/all" data-q="${esc(kindLabel(k))}">${esc(kindLabel(k))} <span>${n}</span></a>`).join("")}</div>
      <div class="spk-chips"><span class="spk-chl">Categories</span>${Object.entries(cats).filter(([k]) => !kinds[k]).sort((x, y) => x[0].localeCompare(y[0])).map(([k, n]) => `<a class="chip" href="${route("categories/" + enc(k))}">${esc(catLabel(k))} <span>${n}</span></a>`).join("")}</div></section>
    ${shelf("Recently added", recent, route("all"))}
    <div class="spk-foot muted small">${items.length} titles · ${dur(total)} · ${fin} finished · ${L.libraries.map((l) => esc(l.name)).join(", ")}${L.problems.length ? ` · <a href="${route("all")}">${L.problems.length} scan notes</a>` : ""}</div>`;
}

function colCard(c) {
  const its = c.members.filter((m) => m.item_id && SPK.byId[m.item_id]).map((m) => SPK.byId[m.item_id]);
  const roles = {};
  c.members.forEach((m) => (roles[m.role] = (roles[m.role] || 0) + 1));
  const art = c.cover
    ? `<div class="spk-cv sm" data-cover-col="${esc(c.id)}" role="img" aria-label="${esc(c.title)} cover"></div>`
    : (its.slice(0, 4).map((i) => cover(i, "sm")).join("") || generatedCover(c.title, "", "Collection", "sm"));
  const wrap = c.cover || its.length <= 1 ? "spk-mos n1" : `spk-mos n${Math.min(4, its.length)}`;
  return `<a class="spk-col" href="${route("collection/" + enc(c.id))}"><div class="${wrap}">${art}</div>
    <div class="spk-col-b"><div class="spk-tt">${esc(c.title)}</div><div class="spk-ts">${esc(c.summary)}</div>
    <div class="spk-tm">${Object.entries(roles).map(([r, n]) => `${n} to ${r}`).join(" · ")}</div></div></a>`;
}
function collectionsPage() {
  return `<div class="spk-cols wide">${SPK.lib.collections.map(colCard).join("") || `<div class="empty">No collections. Define them in the library config.</div>`}</div>`;
}

function allPage() {
  const items = sortItems(SPK.lib.items.filter((i) => !SPK.q || matches(i, SPK.q)), SPK.sort);
  const sel = `<label class="spk-sortl">Sort <select id="spk-sort">${[["title", "Title"], ["author", "Author"], ["added", "Recently added"], ["recent", "Recently played"], ["length", "Length"]].map(([v, t]) => `<option value="${v}" ${SPK.sort === v ? "selected" : ""}>${t}</option>`).join("")}</select></label>`;
  const probs = SPK.lib.problems.length ? `<details class="spk-probs"><summary>${SPK.lib.problems.length} scan notes</summary><ul>${SPK.lib.problems.map((p) => `<li class="small">${esc(p)}</li>`).join("")}</ul></details>` : "";
  return `<div class="spk-bar2"><div class="muted">${items.length} ${SPK.q ? `matching “${esc(SPK.q)}”` : "titles"}</div><div class="spacer"></div>${sel}</div>${grid(items)}${probs}`;
}

async function groupsPage(by) {
  const gs = await loadGroups(by);
  if (!gs.length) return `<div class="empty">No ${by} recorded yet. ${by === "narrators" ? "Narrators come from item.yaml (spoken.narrators) or the files’ tags." : ""}</div>`;
  return `<div class="spk-groups">${gs.map((g) => {
    const its = g.items.map((id) => SPK.byId[id]).filter(Boolean);
    const face = (by === "series" && g.cover)
      ? `<div class="spk-cv sm" data-cover-series="${esc(g.name)}" role="img" aria-label="${esc(g.name)} cover"></div>`
      : its.slice(0, 4).map((i) => cover(i, "sm")).join("");
    const wrap = (by === "series" && g.cover) || its.length <= 1 ? "spk-mos n1" : `spk-mos n${Math.min(4, its.length)}`;
    return `<a class="spk-grp" href="${route(by + "/" + enc(g.name))}"><div class="${wrap}">${face}</div>
      <div><div class="spk-tt">${esc(by === "categories" ? catLabel(g.name) : g.name)}</div><div class="spk-tm">${g.count} ${g.count === 1 ? "title" : "titles"} · ${dur(g.duration_ms)}</div></div></a>`;
  }).join("")}</div>`;
}
async function groupPage(by, name) {
  const g = (await loadGroups(by)).find((x) => x.name === name);
  if (!g) return `<div class="empty">Nothing under “${esc(name)}”.</div>`;
  const its = g.items.map((id) => SPK.byId[id]).filter(Boolean);
  const label = { authors: "Author", narrators: "Narrator", series: "Series", categories: "Category" }[by];
  const series = by === "series";
  const done = its.filter((i) => i.state && i.state.finished).length;
  return `<div class="spk-ghead"><a class="crumb" href="${route(by)}">‹ ${esc(label === "Series" ? "Series" : label + "s")}</a><h2>${esc(by === "categories" ? catLabel(name) : name)}</h2>
    <div class="muted">${its.length} ${its.length === 1 ? "title" : "titles"} · ${dur(g.duration_ms)}${done ? ` · ${done} finished` : ""}</div></div>
    ${grid(its, { noSeries: false, sub: undefined })}${series ? "" : ""}`;
}

// ------------------------------------------------------------------ item page
async function itemPage(id) {
  const it = await get(`/spoken/items/${enc(id)}`);
  SPK.item = it;
  const sm = it.summary, st = it.state;
  const cur = SPK.st && SPK.st.item && SPK.st.item.id === it.id;
  const pos = cur ? posNow() : st.pos_ms;
  const ci = chapterAt(it.chapters, pos);
  const fileInfo = (() => {
    const f = it.files[0];
    if (!f) return "";
    const same = it.files.every((x) => x.codec === f.codec && x.rate === f.rate);
    return same ? `${f.codec.toUpperCase()}${f.kbps ? ` ${f.kbps} kbps` : ""} · ${f.channels === 1 ? "mono" : "stereo"} · ${(f.rate / 1000).toFixed(f.rate % 1000 ? 3 : 0).replace(/\.?0+$/, "")} kHz` : "Mixed formats";
  })();
  const parts = [];
  it.chapters.forEach((c, i) => { const p = parts[parts.length - 1]; if (!p || p.name !== c.part) parts.push({ name: c.part, rows: [] }); parts[parts.length - 1].rows.push(i); });
  const multi = parts.length > 1;
  const chRows = parts.map((p) => `${multi && p.name ? `<div class="spk-part"><span>${esc(p.name)}</span><span class="muted small">${dur(p.rows.reduce((s, i) => s + it.chapters[i].duration_ms, 0))}</span></div>` : ""}
    ${p.rows.map((i) => { const c = it.chapters[i]; const end = c.start_ms + c.duration_ms; const state = (st.started || cur) && end <= pos ? "done" : (st.started || cur) && i === ci ? "cur" : "";
      return `<button class="spk-ch ${state}" data-chapter="${i}"><span class="n">${state === "done" ? ic("check") : i + 1}</span><span class="t">${esc(c.title)}</span><span class="d mono">${clock(c.duration_ms)}</span></button>`; }).join("")}`).join("");
  const bms = it.bookmarks.length ? it.bookmarks.slice().sort((a, b) => a.pos_ms - b.pos_ms).map((b) => bmRow(b)).join("") : `<div class="empty">No bookmarks. Add one from the player while listening.</div>`;
  const prov = (it.provenance || []).map(([k, v]) => `<tr><th>${esc(k)}</th><td class="brk">${esc(v)}</td></tr>`).join("");
  const resumeLabel = st.finished ? "Play again" : st.started && st.pos_ms > 0 ? "Resume" : "Play";
  return `<div class="spk-item" data-item="${esc(it.id)}">
    <div class="spk-hero">
      <div class="spk-hero-cv">${cover(sm, "lg")}</div>
      <div class="spk-hero-b">
        <div class="spk-kind">${esc(kindLabel(it.kind))}${it.year ? ` · ${it.year}` : ""}</div>
        <h2 class="spk-title">${esc(it.title)}</h2>
        ${it.series ? `<a class="spk-series" href="${route("series/" + enc(it.series))}">${esc(it.series)}${it.series_index != null ? ` · Book ${+it.series_index}` : ""}</a>` : ""}
        <div class="spk-by">${it.authors.length ? `By ${it.authors.map((a) => `<a href="${route("authors/" + enc(a))}">${esc(a)}</a>`).join(", ")}` : `<span class="muted">Author not recorded</span>`}
          ${it.narrators.length ? ` · Read by ${it.narrators.map((a) => `<a href="${route("narrators/" + enc(a))}">${esc(a)}</a>`).join(", ")}` : ""}</div>
        <div class="spk-meta">${dur(it.duration_ms)} · ${it.chapters.length} ${it.chapters.length === 1 ? "chapter" : "chapters"}${multi ? ` in ${parts.length} parts` : ""}${fileInfo ? ` · ${esc(fileInfo)}` : ""}</div>
        <div class="spk-prog lg${st.finished ? " fin" : ""}" id="spk-iprog"><i style="width:${(st.finished ? 100 : 100 * pos / (it.duration_ms || 1)).toFixed(2)}%"></i></div>
        <div class="spk-left muted small" id="spk-ileft">${st.finished ? "Finished" : st.started || cur ? `${dur(it.duration_ms - pos)} left · chapter ${ci + 1} of ${it.chapters.length}` : "Not started"}</div>
        <div class="spk-acts">
          ${it.unsupported ? `<div class="badge caution spk-unsup">${esc(it.unsupported)}</div>` : ""}
          <button class="btn primary big" data-play="${esc(it.id)}" id="spk-iplay" ${it.unsupported ? "disabled" : ""}>${ic(cur && SPK.st.playing ? "pause" : "play")}<span>${cur && SPK.st.playing ? "Pause" : resumeLabel}</span></button>
          <button class="btn" data-finished="${st.finished ? 0 : 1}">${st.finished ? "Mark as not finished" : "Mark as finished"}</button>
        </div>
        <div class="spk-chips">${it.categories.map((c) => `<a class="chip" href="${route("categories/" + enc(c))}">${esc(catLabel(c))}</a>`).join("")}${it.collection_refs.map((c) => `<a class="chip col" href="${route("collection/" + enc(c.id))}">In ${esc(c.title)}</a>`).join("")}</div>
        ${it.description ? `<p class="spk-desc">${esc(it.description)}</p>` : ""}
      </div>
    </div>
    <div class="spk-itabs" role="tablist">
      <button role="tab" data-itab="chapters" aria-selected="true">Chapters</button>
      <button role="tab" data-itab="bookmarks" aria-selected="false">Bookmarks <span class="muted">${it.bookmarks.length || ""}</span></button>
      <button role="tab" data-itab="details" aria-selected="false">Details</button>
    </div>
    <div class="spk-ipane" data-pane="chapters"><div class="spk-chs">${chRows}</div><div class="muted small spk-src">Chapters from ${esc(it.chapter_source || "the files")}.</div></div>
    <div class="spk-ipane hidden" data-pane="bookmarks"><div class="spk-bms">${bms}</div></div>
    <div class="spk-ipane hidden" data-pane="details">
      ${it.gaps.length ? `<div class="pcard spk-gaps"><h3>For the Librarian</h3><ul>${it.gaps.map((g) => `<li>${esc(g)}</li>`).join("")}</ul></div>` : ""}
      <table class="spk-kv"><tr><th>Item id</th><td class="mono small">${esc(it.id)} <span class="muted">(${esc(it.id_source)})</span></td></tr>
        <tr><th>Folder</th><td class="mono small brk">${esc(it.path)}</td></tr><tr><th>Files</th><td>${it.files.length} · ${esc(fileInfo)}</td></tr>
        <tr><th>Image source</th><td>${esc(imageSource(it))}</td></tr>${prov}</table>
    </div></div>`;
}
function bmRow(b) {
  return `<div class="spk-bm" data-bm="${esc(b.id)}"><button class="spk-bm-t mono" data-seekto="${b.pos_ms}" data-item-id="${esc(b.item_id)}">${clock(b.pos_ms)}</button>
    <div class="spk-bm-b"><div class="small muted">${esc(b.chapter)}</div><div class="spk-bm-n">${b.note ? esc(b.note) : `<span class="muted">No note</span>`}</div></div>
    <button class="btn ghost small" data-bmedit="${esc(b.id)}">Note</button><button class="btn ghost small" data-bmdel="${esc(b.id)}" aria-label="Delete bookmark">${ic("x")}</button></div>`;
}
// Live bits of the item page: progress and the current chapter, without a re-render.
function paintItemLive() {
  const it = SPK.item, st = SPK.st;
  if (!it || !$(".spk-item") || $(".spk-item").dataset.item !== it.id) return;
  const cur = st && st.item && st.item.id === it.id;
  const b = $("#spk-iplay");
  if (b) { const on = cur && st.playing; const lab = on ? "Pause" : cur ? "Resume" : $("#spk-iplay span").textContent; b.innerHTML = `${ic(on ? "pause" : "play")}<span>${lab}</span>`; }
  if (!cur) return;
  const pos = posNow(), ci = chapterAt(it.chapters, pos);
  const p = $("#spk-iprog i"); if (p) p.style.width = `${(100 * pos / (it.duration_ms || 1)).toFixed(2)}%`;
  const l = $("#spk-ileft"); if (l) l.textContent = `${dur(it.duration_ms - pos)} left · chapter ${ci + 1} of ${it.chapters.length}`;
  $$(".spk-ch").forEach((el) => { const i = +el.dataset.chapter; const c = it.chapters[i]; const done = c.start_ms + c.duration_ms <= pos;
    el.classList.toggle("cur", i === ci); el.classList.toggle("done", done && i !== ci); $(".n", el).innerHTML = done && i !== ci ? ic("check") : String(i + 1); });
}

// ------------------------------------------------------------------ collection page
function collectionPage(id) {
  const c = SPK.lib.collections.find((x) => x.id === id);
  if (!c) return `<div class="empty">No such collection.</div>`;
  const ROLE = { listen: "Listen", read: "Read", watch: "Watch" };
  const roles = ["listen", "read", "watch"].concat([...new Set(c.members.map((m) => m.role))].filter((r) => !ROLE[r]));
  const kb = (n) => n > 1e9 ? `${(n / 1e9).toFixed(1)} GB` : n > 1e6 ? `${(n / 1e6).toFixed(1)} MB` : `${Math.round(n / 1e3)} kB`;
  const sec = (r) => {
    const ms = c.members.filter((m) => m.role === r);
    if (!ms.length) return "";
    return `<section class="spk-shelf"><div class="spk-sh"><h2>${esc(ROLE[r] || r)}</h2></div><div class="spk-mems">${ms.map((m) => {
      const it = m.item_id && SPK.byId[m.item_id];
      if (it) return `<div class="spk-mem">${`<a href="${route("item/" + enc(it.id))}" class="spk-mem-cv">${cover(it, "sm")}</a>`}<div class="spk-mem-b"><a class="spk-tt" href="${route("item/" + enc(it.id))}">${esc(m.title || it.title)}</a>
        <div class="spk-ts">${esc(m.note || names(it.authors))}</div><div class="spk-tm">${m.start_ms ? `Starts at ${clock(m.start_ms)} · ` : ""}${dur(it.duration_ms)}</div></div>
        <button class="spk-ib big spk-cont-p" data-play="${esc(it.id)}" ${m.start_ms ? `data-pos="${m.start_ms}"` : ""} aria-label="Play ${esc(m.title || it.title)}">${ic("play")}</button></div>`;
      return `<div class="spk-mem file"><div class="spk-mem-ic">${r === "watch" ? "▶" : r === "read" ? "¶" : "♪"}</div><div class="spk-mem-b"><div class="spk-tt">${esc(m.title)}</div>
        <div class="spk-ts">${esc(m.note)}</div><div class="spk-tm">${m.present ? `${m.files.length} ${m.files.length === 1 ? "file" : "files"} · ${kb(m.files.reduce((s, f) => s + f.bytes, 0))}${r === "listen" ? "" : " · open it on a device that reads or plays it"}` : `<span class="badge caution">not found</span>`}</div>
        ${m.files.length ? `<details><summary class="small">Files</summary><ul class="small mono">${m.files.slice(0, 40).map((f) => `<li>${esc(f.name)}</li>`).join("")}${m.files.length > 40 ? `<li class="muted">… ${m.files.length - 40} more</li>` : ""}</ul></details>` : ""}</div></div>`;
    }).join("")}</div></section>`;
  };
  return `<div class="spk-ghead"><a class="crumb" href="${route("collections")}">‹ Collections</a><h2>${esc(c.title)}</h2><div class="muted">${esc(c.summary)}</div>
    <div class="spk-chips">${c.categories.map((k) => `<a class="chip" href="${route("categories/" + enc(k))}">${esc(catLabel(k))}</a>`).join("")}</div></div>${roles.map(sec).join("")}`;
}

// ------------------------------------------------------------------ player bar and now playing
function paintBar() {
  const bar = $("#spk-bar");
  if (!bar) return;
  const st = SPK.st;
  if (!st || !st.item) { bar.classList.add("hidden"); $("#spk-np") && $("#spk-np").classList.add("hidden"); return; }
  bar.classList.remove("hidden");
  const it = st.item, pos = posNow(), ch = st.chapter || { start_ms: 0, duration_ms: st.duration_ms, title: "", index: 0, count: 1 };
  const inCh = SPK.scrub === "chapter";
  const lo = inCh ? ch.start_ms : 0, span = inCh ? ch.duration_ms : st.duration_ms;
  const el = Math.max(0, pos - lo), rem = Math.max(0, span - el);
  const sig = st.signal ? ` title="${esc(st.signal)}"` : "";
  if (!bar.dataset.item || bar.dataset.item !== it.id || !$(".spk-b-scrub", bar)) {
    bar.dataset.item = it.id;
    bar.innerHTML = `
      <button class="spk-b-info" id="spk-b-open" aria-label="Open the player">${cover(it, "xs")}<span class="spk-b-tx"><span class="spk-b-t"></span><span class="spk-b-c"></span></span></button>
      <div class="spk-b-ctl">
        <button class="spk-ib" data-ctl="skip-back" aria-label="Back ${st.settings.skip_back_s} seconds">${ic("back")}<span class="spk-n">${st.settings.skip_back_s}</span></button>
        <button class="spk-ib big" data-ctl="toggle" id="spk-b-pp" aria-label="Play or pause"></button>
        <button class="spk-ib" data-ctl="skip-fwd" aria-label="Forward ${st.settings.skip_fwd_s} seconds">${ic("fwd")}<span class="spk-n">${st.settings.skip_fwd_s}</span></button>
      </div>
      <div class="spk-b-scrub"><span class="mono small spk-b-el"></span><input type="range" min="0" max="1000" step="1" class="spk-range" id="spk-b-range" aria-label="Position"><span class="mono small spk-b-rem"></span></div>
      <div class="spk-b-x">
        <button class="spk-pill" data-popup="speed" id="spk-b-speed" aria-label="Playback speed"></button>
        <button class="spk-ib" data-popup="sleep" id="spk-b-sleep" aria-label="Sleep timer">${ic("moon")}<span class="spk-sl"></span></button>
        <button class="spk-ib" data-ctl="bookmark" aria-label="Add a bookmark">${ic("mark")}</button>
        <label class="spk-vol" title="Spoken volume">${ic("vol")}<input type="range" min="0" max="100" id="spk-b-vol" aria-label="Spoken volume"></label>
        <button class="spk-ib" data-ctl="outputs" aria-label="Output">${ic("out")}</button>
        <button class="spk-ib" id="spk-b-exp" aria-label="Open the player">${ic("up")}</button>
      </div>
      <div class="spk-b-pbar"><i></i></div>`;
    hydrateCovers(bar);
    const r = $("#spk-b-range", bar);
    r.addEventListener("input", () => { SPK.dragging = true; const v = +r.value / 1000; const c = SPK.st.chapter; const inC = SPK.scrub === "chapter"; const L = inC && c ? c.start_ms : 0, S2 = inC && c ? c.duration_ms : SPK.st.duration_ms; $(".spk-b-el", bar).textContent = clock(v * S2); $(".spk-b-rem", bar).textContent = "-" + clock(S2 - v * S2); r.dataset.target = Math.round(L + v * S2); });
    r.addEventListener("change", () => { SPK.dragging = false; seekTo(+r.dataset.target); });
    const v = $("#spk-b-vol", bar);
    v.addEventListener("input", () => debounce("spk-vol", () => ctl({ action: "volume", volume: +v.value }), 120));
    $("#spk-b-open", bar).onclick = () => openNp(true);
    $("#spk-b-exp", bar).onclick = () => openNp(!SPK.npOpen);
  }
  $(".spk-b-t", bar).textContent = it.title;
  $(".spk-b-c", bar).textContent = (ch.part && ch.part !== ch.title ? ch.part + " · " : "") + (ch.title || "") + (st.test ? " · silent test" : "");
  $("#spk-b-pp", bar).innerHTML = ic(st.playing ? "pause" : "play");
  $("#spk-b-pp", bar).setAttribute("aria-label", st.playing ? "Pause" : "Play");
  if (!SPK.dragging) {
    $(".spk-b-el", bar).textContent = clock(el);
    $(".spk-b-rem", bar).textContent = "-" + clock(rem / (st.playing ? st.speed : 1));
    $("#spk-b-range", bar).value = span ? Math.round(1000 * el / span) : 0;
  }
  $(".spk-b-pbar i", bar).style.width = `${(100 * pos / (st.duration_ms || 1)).toFixed(2)}%`;
  const sp = $("#spk-b-speed", bar); sp.textContent = speedLabel(st.speed); sp.classList.toggle("set", Math.abs(st.speed - 1) > 0.01);
  sp.setAttribute("title", st.signal || "Speed");
  const sl = st.sleep && st.sleep.label ? (st.sleep.remaining_s != null ? clock(st.sleep.remaining_s * 1000) : "End of ch.") : "";
  $(".spk-sl", bar).textContent = sl; $("#spk-b-sleep", bar).classList.toggle("set", !!sl);
  const vol = $("#spk-b-vol", bar); if (document.activeElement !== vol) vol.value = st.volume;
  bar.classList.toggle("playing", !!st.playing);
  bar.title = st.signal || "";
  if (SPK.undo && SPK.undo.id === it.id && Date.now() < SPK.undo.until) {
    let u = $("#spk-undo"); if (!u) { u = document.createElement("button"); u.id = "spk-undo"; u.className = "spk-undo"; bar.appendChild(u); u.onclick = () => { const p = SPK.undo.pos; SPK.undo = null; seekTo(p, true); }; }
    u.innerHTML = `${ic("undo")} Back to ${clock(SPK.undo.pos)}`;
  } else if ($("#spk-undo")) $("#spk-undo").remove();
  if (SPK.npOpen) paintNp();
}

function openNp(on) {
  SPK.npOpen = on;
  const np = $("#spk-np");
  if (!np) return;
  np.classList.toggle("hidden", !on);
  document.body.classList.toggle("spk-np-open", on);
  if (on) { np.dataset.item = ""; paintNp(); }
}
async function paintNp() {
  const np = $("#spk-np"), st = SPK.st;
  if (!np || !st || !st.item) return;
  const it = st.item;
  if (np.dataset.item !== it.id) {
    np.dataset.item = it.id;
    let full = SPK.item && SPK.item.id === it.id ? SPK.item : null;
    if (!full) { try { full = await get(`/spoken/items/${enc(it.id)}`); SPK.npItem = full; } catch (e) { return; } } else SPK.npItem = full;
    np.innerHTML = `<div class="spk-np-in">
      <div class="spk-np-top"><button class="spk-ib" id="spk-np-close" aria-label="Close">${ic("down")}</button><div class="spacer"></div>
        <button class="spk-seg ${SPK.scrub === "chapter" ? "on" : ""}" data-scrub="chapter">Chapter</button><button class="spk-seg ${SPK.scrub === "book" ? "on" : ""}" data-scrub="book">Whole book</button></div>
      <div class="spk-np-cv">${cover(it, "lg")}</div>
      <div class="spk-np-t">${esc(it.title)}</div><div class="spk-np-a muted">${esc(names(it.authors))}</div>
      <div class="spk-np-ch" id="spk-np-ch"></div>
      <div class="spk-b-scrub np"><span class="mono small" id="spk-np-el"></span><input type="range" min="0" max="1000" class="spk-range" id="spk-np-range" aria-label="Position"><span class="mono small" id="spk-np-rem"></span></div>
      <div class="spk-np-ctl">
        <button class="spk-ib" data-ctl="prev-chapter" aria-label="Previous chapter">${ic("prev")}</button>
        <button class="spk-ib" data-ctl="skip-back" aria-label="Back">${ic("back")}<span class="spk-n">${st.settings.skip_back_s}</span></button>
        <button class="spk-ib huge" data-ctl="toggle" id="spk-np-pp" aria-label="Play or pause"></button>
        <button class="spk-ib" data-ctl="skip-fwd" aria-label="Forward">${ic("fwd")}<span class="spk-n">${st.settings.skip_fwd_s}</span></button>
        <button class="spk-ib" data-ctl="next-chapter" aria-label="Next chapter">${ic("next")}</button>
      </div>
      <div class="spk-np-x">
        <div class="spk-np-row"><span class="lbl">Speed</span><div class="spk-speeds">${SPEEDS.map((v) => `<button class="spk-seg" data-speed="${v}">${speedLabel(v)}</button>`).join("")}</div>
          <input type="range" min="0.5" max="3" step="0.05" id="spk-np-speed" aria-label="Speed, fine"><span class="mono small" id="spk-np-speedv"></span></div>
        <div class="spk-np-row"><span class="lbl">Sleep</span><div class="spk-speeds"><button class="spk-seg" data-sleep="0">Off</button>${SLEEPS.map((m) => `<button class="spk-seg" data-sleep="${m}">${m} min</button>`).join("")}<button class="spk-seg" data-sleep="chapter">End of chapter</button></div></div>
        <div class="spk-np-row"><span class="lbl">Bookmark</span><input type="text" id="spk-np-note" placeholder="Note (optional)" maxlength="500"><button class="btn" data-ctl="bookmark">Add at current time</button></div>
        <div class="spk-np-sig muted small" id="spk-np-sig"></div>
      </div>
      <div class="spk-itabs" role="tablist"><button role="tab" data-nptab="chapters" aria-selected="${SPK.npTab === "chapters"}">Chapters</button><button role="tab" data-nptab="bookmarks" aria-selected="${SPK.npTab === "bookmarks"}">Bookmarks</button></div>
      <div id="spk-np-list" class="spk-np-list"></div></div>`;
    hydrateCovers(np);
    $("#spk-np-close", np).onclick = () => openNp(false);
    const r = $("#spk-np-range", np);
    r.addEventListener("input", () => { SPK.dragging = true; const c = SPK.st.chapter, inC = SPK.scrub === "chapter"; const L = inC && c ? c.start_ms : 0, S2 = inC && c ? c.duration_ms : SPK.st.duration_ms; const v = +r.value / 1000; $("#spk-np-el").textContent = clock(v * S2); $("#spk-np-rem").textContent = "-" + clock(S2 - v * S2); r.dataset.target = Math.round(L + v * S2); });
    r.addEventListener("change", () => { SPK.dragging = false; seekTo(+r.dataset.target); });
    const fs = $("#spk-np-speed", np);
    fs.addEventListener("input", () => { $("#spk-np-speedv").textContent = speedLabel(fs.value); debounce("spk-sp", () => ctl({ action: "speed", speed: +fs.value }), 250); });
    paintNpList();
  }
  const pos = posNow(), ch = st.chapter || { start_ms: 0, duration_ms: st.duration_ms, title: "", index: 0, count: 1 };
  const inCh = SPK.scrub === "chapter", lo = inCh ? ch.start_ms : 0, span = inCh ? ch.duration_ms : st.duration_ms, el = Math.max(0, pos - lo);
  $("#spk-np-ch").textContent = `${ch.part && ch.part !== ch.title ? ch.part + " · " : ""}${ch.title} · ${ch.index + 1} of ${ch.count}`;
  if (!SPK.dragging) { $("#spk-np-el").textContent = clock(el); $("#spk-np-rem").textContent = "-" + clock(Math.max(0, span - el) / (st.playing ? st.speed : 1)); $("#spk-np-range").value = span ? Math.round(1000 * el / span) : 0; }
  $("#spk-np-pp").innerHTML = ic(st.playing ? "pause" : "play");
  $$("[data-speed]", np).forEach((b) => b.classList.toggle("on", Math.abs(+b.dataset.speed - st.speed) < 0.01));
  const fs = $("#spk-np-speed"); if (document.activeElement !== fs) { fs.value = st.speed; $("#spk-np-speedv").textContent = speedLabel(st.speed); }
  const sl = st.sleep && st.sleep.label;
  $$("[data-sleep]", np).forEach((b) => b.classList.toggle("on", b.dataset.sleep === "0" ? !sl : b.dataset.sleep === "chapter" ? sl === "end of chapter" : sl === `${b.dataset.sleep} min`));
  $("#spk-np-sig").textContent = st.signal ? `Signal: ${st.signal}. ${st.speed !== 1 ? "Not bit-perfect." : ""}` : "";
  const cur = $(".spk-ch.cur", np), ci = ch.index;
  if (!cur || +cur.dataset.chapter !== ci) $$(".spk-ch", np).forEach((b) => b.classList.toggle("cur", +b.dataset.chapter === ci));
}
function paintNpList() {
  const it = SPK.npItem, box = $("#spk-np-list");
  if (!it || !box) return;
  if (SPK.npTab === "bookmarks") { box.innerHTML = it.bookmarks.length ? it.bookmarks.slice().sort((a, b) => a.pos_ms - b.pos_ms).map(bmRow).join("") : `<div class="empty">No bookmarks yet.</div>`; return; }
  let lastPart = null;
  box.innerHTML = it.chapters.map((c, i) => { const ph = c.part !== lastPart && c.part ? `<div class="spk-part"><span>${esc(c.part)}</span></div>` : ""; lastPart = c.part;
    return `${ph}<button class="spk-ch" data-chapter="${i}"><span class="n">${i + 1}</span><span class="t">${esc(c.title)}</span><span class="d mono">${clock(c.duration_ms)}</span></button>`; }).join("");
}

// ------------------------------------------------------------------ actions
async function ctl(body) {
  try { SPK.st = await post("/spoken/control", body); SPK.stAt = performance.now(); if (!SPK.st || SPK.st.item === undefined) await status(); }
  catch (e) { fail(e); await status(); }
  paintBar(); paintItemLive();
}
function seekTo(pos, noUndo) {
  const st = SPK.st;
  if (st && st.item && !noUndo && Math.abs(pos - posNow()) > 60000) SPK.undo = { id: st.item.id, pos: posNow(), until: Date.now() + 15000 };
  return ctl({ action: "seek", pos_ms: Math.max(0, Math.round(pos)) });
}
async function play(id, extra = {}) {
  const st = SPK.st;
  if (st && st.item && st.item.id === id && !extra.chapter && extra.pos_ms == null) return ctl({ action: "toggle" });
  if (st && st.item && st.item.id === id && st.playing && (extra.chapter != null || extra.pos_ms != null)) SPK.undo = { id, pos: posNow(), until: Date.now() + 15000 };
  try { SPK.st = await post("/spoken/play", { item_id: id, ...extra }); SPK.stAt = performance.now(); } catch (e) { fail(e); }
  await status();
  paintBar(); paintItemLive(); SPK.libAt = 0;
}
async function addBookmark() {
  const st = SPK.st;
  if (!st || !st.item) return;
  const note = ($("#spk-np-note") && $("#spk-np-note").value.trim()) || "";
  try {
    await post(`/spoken/items/${enc(st.item.id)}/bookmarks`, { pos_ms: Math.round(posNow()), note });
    toast(`Bookmark at ${clock(posNow())}`);
    if ($("#spk-np-note")) $("#spk-np-note").value = "";
    await refreshItem(st.item.id);
  } catch (e) { fail(e); }
}
async function refreshItem(id) {
  try { const full = await get(`/spoken/items/${enc(id)}`); if (SPK.npItem && SPK.npItem.id === id) { SPK.npItem = full; paintNpList(); } } catch (e) { /* */ }
  if (location.hash.startsWith("#spoken/item/")) body(location.hash.slice(8));
}
async function rescan() {
  try { await post("/spoken/scan"); toast("Scanning the spoken-word folders"); } catch (e) { return fail(e); }
  const t0 = Date.now();
  const wait = async () => { const st = await status(); if (st && st.scanning && Date.now() - t0 < 600000) { const b = $("#spk-scan"); if (b) b.textContent = "Scanning…"; return setTimeout(wait, 1500); }
    const b = $("#spk-scan"); if (b) b.textContent = "Rescan"; await loadLib(true); toast(`${SPK.lib.items.length} titles`); if (S.view.startsWith("spoken")) body(S.view.slice(7)); };
  setTimeout(wait, 800);
}
function popup(kind, anchor) {
  closePop();
  const st = SPK.st;
  const p = document.createElement("div");
  p.className = "spk-pop";
  p.setAttribute("role", "menu");
  if (kind === "speed") p.innerHTML = `<div class="lbl">Speed</div>${SPEEDS.map((v) => `<button role="menuitemradio" class="${Math.abs(v - st.speed) < 0.01 ? "on" : ""}" data-speed="${v}">${speedLabel(v)}</button>`).join("")}<div class="muted small">Pitch kept. Any speed but 1× is time-stretched.</div>`;
  else p.innerHTML = `<div class="lbl">Sleep timer</div><button data-sleep="0" class="${!(st.sleep && st.sleep.label) ? "on" : ""}">Off</button>${SLEEPS.map((m) => `<button role="menuitemradio" data-sleep="${m}">${m} minutes</button>`).join("")}<button data-sleep="chapter">End of chapter</button>`;
  document.body.appendChild(p);
  const r = anchor.getBoundingClientRect();
  p.style.left = Math.max(8, Math.min(window.innerWidth - p.offsetWidth - 8, r.left + r.width / 2 - p.offsetWidth / 2)) + "px";
  p.style.top = Math.max(8, r.top - p.offsetHeight - 8) + "px";
  SPK.pop = p;
  p.addEventListener("click", onClick);
  setTimeout(() => document.addEventListener("click", closePopOutside, true), 0);
}
function closePopOutside(e) { if (SPK.pop && !SPK.pop.contains(e.target)) closePop(); }
function closePop() { if (SPK.pop) { SPK.pop.remove(); SPK.pop = null; } document.removeEventListener("click", closePopOutside, true); }

function onClick(e) {
  const t = e.target.closest("button, a");
  if (!t) return;
  const d = t.dataset;
  if (d.q !== undefined) { e.preventDefault(); SPK.q = d.q; const q = $("#spk-q"); if (q) q.value = d.q; if (location.hash === "#spoken/all") body("all"); else location.hash = "spoken/all"; return; }
  if (d.play) { e.preventDefault(); e.stopPropagation(); const extra = d.pos ? { pos_ms: +d.pos } : {}; return play(d.play, extra); }
  if (d.chapter !== undefined) {
    const it = (t.closest("#spk-np") ? SPK.npItem : SPK.item);
    if (!it) return;
    const st = SPK.st;
    if (st && st.item && st.item.id === it.id) return seekTo(it.chapters[+d.chapter].start_ms);
    return play(it.id, { chapter: +d.chapter });
  }
  if (d.seekto) { const st = SPK.st; if (st && st.item && st.item.id === d.itemId) return seekTo(+d.seekto); return play(d.itemId, { pos_ms: +d.seekto }); }
  if (d.ctl) {
    const st = SPK.st;
    if (d.ctl === "toggle") return ctl({ action: "toggle" });
    if (d.ctl === "skip-back") return ctl({ action: "skip", delta_s: -st.settings.skip_back_s });
    if (d.ctl === "skip-fwd") return ctl({ action: "skip", delta_s: st.settings.skip_fwd_s });
    if (d.ctl === "prev-chapter" || d.ctl === "next-chapter") return ctl({ action: d.ctl });
    if (d.ctl === "bookmark") return addBookmark();
    if (d.ctl === "outputs") return typeof muOutputs === "function" ? muOutputs() : toast("The output picker is on the Music page");
  }
  if (d.popup) { e.stopPropagation(); return SPK.pop ? closePop() : popup(d.popup, t); }
  if (d.speed) { closePop(); return ctl({ action: "speed", speed: +d.speed }); }
  if (d.sleep !== undefined) { closePop(); return d.sleep === "chapter" ? ctl({ action: "sleep-chapter" }) : ctl({ action: "sleep", minutes: +d.sleep }); }
  if (d.scrub) { SPK.scrub = d.scrub; localStorage.setItem("spk.scrub", d.scrub); $$("[data-scrub]").forEach((b) => b.classList.toggle("on", b.dataset.scrub === d.scrub)); return paintBar(); }
  if (d.nptab) { SPK.npTab = d.nptab; $$("[data-nptab]").forEach((b) => b.setAttribute("aria-selected", b.dataset.nptab === d.nptab)); return paintNpList(); }
  if (d.itab) { $$("[data-itab]").forEach((b) => b.setAttribute("aria-selected", b === t)); $$(".spk-ipane").forEach((p) => p.classList.toggle("hidden", p.dataset.pane !== d.itab)); return; }
  if (d.finished !== undefined && SPK.item) { const id = SPK.item.id; return post(`/spoken/items/${enc(id)}/finished`, { finished: d.finished === "1" }).then(() => { SPK.libAt = 0; body(location.hash.slice(8)); }).catch(fail); }
  if (d.bmdel) { const id = (SPK.st && SPK.st.item && SPK.st.item.id) || (SPK.item && SPK.item.id); return api("DELETE", `/spoken/bookmarks/${enc(d.bmdel)}`).then(() => refreshItem(t.closest("[data-bm]") && SPK.item ? SPK.item.id : id)).catch(fail); }
  if (d.bmedit) {
    const row = t.closest("[data-bm]"), cur = $(".spk-bm-n", row).textContent === "No note" ? "" : $(".spk-bm-n", row).textContent;
    const n = prompt("Bookmark note", cur);
    if (n === null) return;
    return put(`/spoken/bookmarks/${enc(d.bmedit)}`, { note: n }).then(() => refreshItem((SPK.npItem && SPK.npOpen ? SPK.npItem : SPK.item).id)).catch(fail);
  }
}

// Keys on the Spoken page: space plays or pauses, arrows skip, [ and ] change chapter.
document.addEventListener("keydown", (e) => {
  if (!S.view.startsWith("spoken") || e.target.closest("input, textarea, select") || e.metaKey || e.ctrlKey || e.altKey) return;
  const st = SPK.st;
  if (!st || !st.item) return;
  if (e.key === " ") { e.preventDefault(); ctl({ action: "toggle" }); }
  else if (e.key === "ArrowLeft") ctl({ action: "skip", delta_s: -st.settings.skip_back_s });
  else if (e.key === "ArrowRight") ctl({ action: "skip", delta_s: st.settings.skip_fwd_s });
  else if (e.key === "[") ctl({ action: "prev-chapter" });
  else if (e.key === "]") ctl({ action: "next-chapter" });
  else if (e.key === "Escape" && SPK.npOpen) openNp(false);
});

function ensureTimer() {
  if (SPK.timer) return;
  SPK.timer = setInterval(async () => {
    if (!S.view.startsWith("spoken") || !$("#spk-shell")) { clearInterval(SPK.timer); SPK.timer = null; closePop(); document.body.classList.remove("spk-np-open"); return; }
    SPK.tick++;
    const playing = SPK.st && SPK.st.playing;
    if (playing ? SPK.tick % 2 === 0 : SPK.tick % 5 === 0) {
      const was = SPK.st && SPK.st.chapter && SPK.st.chapter.index, wasItem = SPK.st && SPK.st.item && SPK.st.item.id, wasPlaying = playing;
      await status();
      if (wasPlaying && SPK.st && !SPK.st.playing && SPK.st.note) toast(SPK.st.note);
      if (SPK.st && SPK.st.item && (SPK.st.item.id !== wasItem)) { const np = $("#spk-np"); if (np) np.dataset.item = ""; }
      void was;
    }
    paintBar(); paintItemLive();
  }, 500);
}

window.tbRegisterApp("spoken", (sub) => page(sub || ""));
})();

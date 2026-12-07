// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Spoken: audiobooks, lectures, oral history and language courses. A console app: it is loaded
// by the console's app registry (manifest etc/trillium/apps.d/spoken.toml) and talks only to
// its own API under /spoken. Design notes: docs/spoken-player-ux.md.
(() => {
"use strict";

const SPK = {
  lib: null, libAt: 0, groups: {}, st: null, stAt: 0, covers: {}, q: "", f: {}, sel: new Set(), selMode: false, planned: null, jt: 0, jobsWas: false, jobsHide: 0, sort: localStorage.getItem("spk.sort") || "title", layout: localStorage.getItem("spk.layout") || "tiles",
  npOpen: false, npTab: "chapters", scrub: localStorage.getItem("spk.scrub") || "chapter", dragging: false, undo: null, tick: 0, timer: null, pop: null,
};
const TABS = [["", "Home"], ["authors", "Authors"], ["series", "Series"], ["categories", "Categories"], ["narrators", "Narrators"], ["collections", "Collections"], ["all", "All titles"], ["libraries", "Libraries"]];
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
  // Location marks: a drive (on this Pi) and a shelf of books (another library).
  drive: '<rect x="3" y="6" width="18" height="12" rx="2"/><path d="M3 14h18"/><circle cx="7" cy="17" r="0.85" fill="currentColor" stroke="none"/>',
  shelf: '<path d="M5 4.5v15"/><path d="M5 19.5h14.5"/><path d="M8 19.5V7h3.2v12.5"/><path d="M12.5 19.5V5h3.3v14.5"/><path d="M17 19.5v-8h3v8"/>',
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
  const pick = opts.pick, on = pick && SPK.sel.has(it.id);
  const href = route("item/" + enc(it.id));
  return `<div class="spk-tile${pick ? " pick" : ""}${on ? " picked" : ""}"${pick ? ` data-pick="${esc(it.id)}"` : ""}>
    <a class="spk-cvw" href="${href}">${cover(it)}${st.finished ? `<span class="spk-done" title="Finished">${ic("check")}</span>` : ""}
      ${pick ? `<span class="spk-chk${on ? " on" : ""}" aria-hidden="true">${on ? ic("check") : ""}</span>` : ""}
      ${it.unsupported || pick ? "" : `<button class="spk-tplay" data-play="${esc(it.id)}" aria-label="Play ${esc(it.title)}">${ic("play")}</button>`}</a>
    ${started(it) || st.finished ? `<div class="spk-prog${st.finished ? " fin" : ""}"><i style="width:${pct(it).toFixed(1)}%"></i></div>` : ""}
    <div class="spk-ttrow"><a class="spk-tt" href="${href}">${esc(it.title)}</a>${locIcons(it)}</div>
    <div class="spk-ts">${esc(sub)}</div>
    <div class="spk-tm">${esc(meta.join(" · "))}</div></div>`;
}
function itemRow(it, opts = {}) {
  const st = it.state || {};
  const sub = opts.sub ?? names(it.authors);
  const meta = [sub];
  if (it.series && it.series_index != null && !opts.noSeries) meta.push(`Book ${+it.series_index}`);
  meta.push(st.finished ? "Finished" : started(it) ? `${dur(leftMs(it))} left` : dur(it.duration_ms));
  if (it.unsupported) meta.push("not playable yet");
  const pick = opts.pick, on = pick && SPK.sel.has(it.id);
  const href = route("item/" + enc(it.id));
  return `<div class="spk-itemrow${pick ? " pick" : ""}${on ? " picked" : ""}"${pick ? ` data-pick="${esc(it.id)}"` : ""}>
    <a class="spk-itemrow-a" href="${href}">${cover(it, "sm")}<div class="spk-itemrow-t"><span class="spk-tt">${esc(it.title)}</span><span class="spk-ts">${esc(meta.filter(Boolean).join(" · "))}</span></div></a>
    ${locIcons(it)}
    ${it.unsupported || pick ? "" : `<button class="spk-tplay" data-play="${esc(it.id)}" aria-label="Play ${esc(it.title)}">${ic("play")}</button>`}
    ${pick ? `<span class="spk-chk${on ? " on" : ""}" aria-hidden="true">${on ? ic("check") : ""}</span>` : ""}
  </div>`;
}
function grid(items, opts) {
  if (!items.length) return `<div class="empty">Nothing here yet.</div>`;
  if (SPK.layout === "list") return `<div class="spk-list">${items.map((i) => itemRow(i, opts)).join("")}</div>`;
  return `<div class="spk-grid">${items.map((i) => tile(i, opts)).join("")}</div>`;
}
function shelf(title, items, more) {
  if (!items.length) return "";
  return `<section class="spk-shelf"><div class="spk-sh"><h2>${esc(title)}</h2>${more ? `<a class="spk-more" href="${more}">See all</a>` : ""}</div><div class="spk-row">${items.map((i) => tile(i)).join("")}</div></section>`;
}
function continueCard(it) {
  const st = it.state || {};
  return `<div class="spk-cont">
    <a href="${route("item/" + enc(it.id))}" class="spk-cont-cv">${cover(it, "sm")}</a>
    <div class="spk-cont-b">
      <div class="spk-ttrow"><a class="spk-tt" href="${route("item/" + enc(it.id))}">${esc(it.title)}</a>${locIcons(it)}</div>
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

// ------------------------------------------------------------------ filters (All titles)
// Everything that narrows All titles is in the address (#spoken/all?cat=sci-fi&where=local&q=...),
// so a plain #spoken/all is always every title, and Back and links behave.
const FKEYS = ["lib", "where", "kind", "cat", "author"];
const WHERE = [["local", "On this Pi"], ["remote", "Remote only"]];
const WHERE_TITLE = {
  local: "Titles with a copy on this Pi's drive",
  remote: "Titles that are only in a library, with no copy on this Pi",
};
const whereOf = (it, w) => {
  if (w === "local" || w === "pinned" || w === "temp") return !!it.local;
  if (w === "remote") return !!it.remote && !it.local;
  return false;
};
const storageKey = () => `<div class="spk-key" aria-label="Location marks">${ic("drive")} On this Pi ${ic("shelf")} In a library — click a mark for the path and actions</div>`;

// Copies: list summaries now include `copies` (id, name, kind, tier, path, root, full, bytes).
// The item page used to call the same list `libraries`; accept either.
function copiesOf(it) {
  const raw = (it && (it.copies || (it.summary && it.summary.copies))) || [];
  if (raw.length) return raw;
  const libs = (it && it.libraries) || [];
  if (!libs.length) return [];
  if (typeof libs[0] === "object") return libs;
  const cat = (SPK.lib && SPK.lib.libraries) || [];
  return libs.map((id) => {
    const l = cat.find((x) => x.id === id) || { id, name: id, kind: "", root: "" };
    return { id, name: l.name, kind: l.kind, path: "", root: l.root || "", full: l.root || "", bytes: 0 };
  });
}
const remoteCopies = (it) => copiesOf(it).filter((c) => c.kind !== "local");
const localCopies = (it) => copiesOf(it).filter((c) => c.kind === "local");
function locFlags(it) {
  const s = (it && it.summary) || it || {};
  const copies = copiesOf(it);
  return {
    id: s.id || (it && it.id) || "",
    local: !!(s.local || localCopies(it).length),
    remote: !!(s.remote || remoteCopies(it).length),
    availability: s.availability || (it && it.availability) || (localCopies(it).some((c) => c.tier === "pinned") ? "pinned" : localCopies(it).some((c) => c.tier === "temp") ? "temp" : localCopies(it).length ? "local" : "remote"),
    copies,
  };
}
function locFull(c) {
  if (!c) return "";
  if (c.full) return c.full;
  const root = (c.root || "").replace(/\/+$/, ""), rel = (c.path || "").replace(/^\/+/, "");
  return root && rel ? root + "/" + rel : (root || rel || c.path || "");
}
function locJob(id) {
  const j = SPK.lib && SPK.lib.local && SPK.lib.local.jobs;
  if (!j || !id) return null;
  if (j.current && j.current.item_id === id) return j.current;
  const q = (j.queue || []).find((x) => x.item_id === id);
  return q ? { phase: "queued", item_id: id } : null;
}
function locHoverRemote(it) {
  const rem = remoteCopies(it);
  if (!rem.length) return "In a library";
  return rem.map((c) => `${c.name || c.id}${locFull(c) ? " — " + locFull(c) : ""}`).join("\n");
}
function locHoverLocal(it) {
  const a = locFlags(it).availability;
  if (a === "temp") return "On this Pi — a temporary copy the cache may clear";
  if (a === "local") return "On this Pi — a copy Spoken does not manage here";
  return "On this Pi — kept until you remove it";
}
// Two small marks: a drive if a copy is on this Pi, a shelf if it lives in another library.
function locIcons(it) {
  const f = locFlags(it), job = locJob(f.id), busy = !!job;
  const localTitle = busy ? (job.phase === "queued" ? "Copy queued" : `Copying${job.phase ? " — " + job.phase : ""}`) : locHoverLocal(it);
  const lc = localCopies(it), off = lc.length > 0 && lc.every((c) => c.offline);
  const drv = SPK.lib && SPK.lib.local && SPK.lib.local.drive;
  const offTitle = `On ${drv && drv.name ? "drive " + drv.name : "the unit's drive"}, which is not attached. Plug it in to play this copy (Settings > Drives).`;
  const lt = off ? offTitle : localTitle;
  const local = (f.local || busy) ? `<button type="button" class="spk-locb${busy ? " busy" : ""}${off ? " offline" : ""}" style="${off ? "opacity:.4" : ""}" data-loc="local" data-loc-id="${esc(f.id)}" title="${esc(lt)}" aria-label="${esc(lt)}" aria-haspopup="dialog" aria-expanded="false">${ic("drive")}${off ? '<span class="spk-off" style="font-size:10px;margin-left:2px">offline</span>' : ""}</button>` : "";
  const remote = f.remote ? `<button type="button" class="spk-locb" data-loc="remote" data-loc-id="${esc(f.id)}" title="${esc(locHoverRemote(it))}" aria-label="${esc("In a library. " + locHoverRemote(it).replace(/\n/g, ". "))}" aria-haspopup="dialog" aria-expanded="false">${ic("shelf")}</button>` : "";
  return (local || remote) ? `<span class="spk-locs">${local}${remote}</span>` : "";
}
function readFilters(qs) {
  const p = new URLSearchParams(qs || "");
  SPK.f = {};
  FKEYS.forEach((k) => { const v = p.get(k); if (v) SPK.f[k] = v.split("|").filter(Boolean); });
  SPK.q = p.get("q") || "";
  if (p.get("select") === "1") { SPK.selMode = true; SPK.autoSel = true; }
}
function filterHash() {
  const p = new URLSearchParams();
  FKEYS.forEach((k) => { if ((SPK.f[k] || []).length) p.set(k, SPK.f[k].join("|")); });
  if (SPK.q) p.set("q", SPK.q);
  const q = p.toString();
  return "spoken/all" + (q ? "?" + q : "");
}
function applyFilters() {
  const h = "#" + filterHash();
  if (location.hash === h) body(h.slice(8)); else location.hash = h;
}
const anyFilter = () => !!SPK.q || FKEYS.some((k) => (SPK.f[k] || []).length);
// Whether an item passes every selected filter. Groups combine with AND, values in a group with OR;
// `skip` leaves one group out (for the counts shown beside that group's own chips).
function passes(it, skip) {
  const f = SPK.f, on = (k) => k !== skip && (f[k] || []).length;
  if (SPK.q && !matches(it, SPK.q)) return false;
  if (on("lib") && !(it.libraries || []).some((l) => f.lib.includes(l))) return false;
  if (on("where") && !f.where.some((w) => whereOf(it, w))) return false;
  if (on("kind") && !f.kind.includes(it.kind)) return false;
  if (on("cat") && !(it.categories || []).some((c) => f.cat.includes(c))) return false;
  if (on("author") && !(it.authors || []).some((a) => f.author.includes(a))) return false;
  return true;
}
const sz = (b) => b >= 1073741824 ? (b / 1073741824).toFixed(1) + " GB" : b >= 1048576 ? Math.round(b / 1048576) + " MB" : Math.round((b || 0) / 1024) + " KB";
const localOk = () => !!(SPK.lib && SPK.lib.local && SPK.lib.local.local && SPK.lib.local.local.available);

// ------------------------------------------------------------------ page
async function page(sub) {
  const parts = (sub || "").split("?")[0].split("/");
  const tab = ["item", "collection"].includes(parts[0]) ? null : parts[0];
  const main = $("#main");
  const right = `<label class="spk-search">${ic("search")}<input type="search" id="spk-q" placeholder="Title, author, narrator, series" value="${esc((sub || "").startsWith("all") ? SPK.q : "")}" aria-label="Search spoken word"></label>
    <button class="btn ghost" id="spk-scan" title="Look for new and changed folders">Rescan</button>`;
  if (!$("#spk-shell")) {
    main.innerHTML = `<div id="spk-shell" class="spk">${head("Spoken", `<div class="mu-head-ctl">${typeof outChip === "function" ? outChip("spk-out-ind") : ""}<span class="muted small">Audiobooks, lectures, oral history and language courses</span></div>`, right)}
      <nav class="spk-tabs" id="spk-tabs" aria-label="Browse spoken word"></nav><div id="spk-jobs" class="spk-jobs hidden" aria-live="polite"></div><div id="spk-body" class="spk-body"></div></div>
      <div id="spk-bar" class="spk-bar hidden" aria-label="Spoken player"></div><div id="spk-np" class="spk-np hidden" role="dialog" aria-label="Now playing"></div>`;
    $("#spk-q").addEventListener("input", (e) => {
      const v = e.target.value;
      debounce("spk-q", () => {
        if (!location.hash.startsWith("#spoken/all")) { if (!v) return; SPK.f = {}; SPK.q = v; location.hash = filterHash(); return; }
        SPK.q = v;
        history.replaceState(null, "", "#" + filterHash());
        body(filterHash().slice(7));
      }, 180);
    });
    $("#spk-scan").onclick = rescan;
    if (typeof outChipBind === "function") outChipBind($("#spk-shell"));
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
  const [a, ...rest] = (sub || "").split("?")[0].split("/");
  const b = rest.join("/");
  if (a === "all") readFilters((sub || "").split("?")[1]);
  try {
    const [lib] = await Promise.all([loadLib(), SPK.st ? null : status()]);
    if (!lib.items.length && !lib.collections.length) { el.innerHTML = emptyLib(lib); return; }
    if (a === "item") el.innerHTML = await itemPage(decodeURIComponent(b));
    else if (a === "collection") el.innerHTML = collectionPage(decodeURIComponent(b));
    else if (a === "all") el.innerHTML = allPage();
    else if (a === "libraries") el.innerHTML = librariesPage();
    else if (a === "collections") el.innerHTML = collectionsPage();
    else if (["authors", "series", "categories", "narrators"].includes(a)) el.innerHTML = b ? await groupPage(a, decodeURIComponent(b)) : await groupsPage(a);
    else el.innerHTML = homePage();
  } catch (e) { el.innerHTML = `<div class="pcard"><b>Spoken is not available.</b><div class="muted">${esc(e.message)}</div></div>`; return; }
  hydrateCovers(el);
  paintJobs();
  if (SPK.lib && SPK.lib.local && SPK.lib.local.jobs && (SPK.lib.local.jobs.running || SPK.lib.local.jobs.queue.length) && !SPK.jt) pollJobs();
  const au = $("#spk-fauthor");
  if (au) au.onchange = () => { if (au.value) { (SPK.f.author = SPK.f.author || []).push(au.value); applyFilters(); } };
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
      <div class="spk-chips"><span class="spk-chl">Kinds</span>${Object.entries(kinds).sort((x, y) => y[1] - x[1]).map(([k, n]) => `<a class="chip" href="#spoken/all?kind=${enc(k)}">${esc(kindLabel(k))} <span>${n}</span></a>`).join("")}</div>
      <div class="spk-chips"><span class="spk-chl">Categories</span>${Object.entries(cats).filter(([k]) => !kinds[k]).sort((x, y) => x[0].localeCompare(y[0])).map(([k, n]) => `<a class="chip" href="${route("categories/" + enc(k))}">${esc(catLabel(k))} <span>${n}</span></a>`).join("")}</div></section>
    ${shelf("Recently added", recent, route("all"))}
    <div class="spk-foot muted small">${items.length} titles · ${dur(total)} · ${fin} finished · <a href="${route("libraries")}">${L.libraries.map((l) => esc(l.name)).join(", ")}</a>${items.some((i) => i.local) ? ` · ${items.filter((i) => i.local).length} on this Pi` : ""}${L.problems.length ? ` · <a href="${route("all")}">${L.problems.length} scan notes</a>` : ""}</div>`;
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

function filterBar(all) {
  const f = SPK.f, L = SPK.lib;
  const group = (key, label, opts) => {
    const chips = opts.map(([v, t]) => {
      const on = (f[key] || []).includes(v);
      const n = all.filter((i) => passes(i, key) && optHas(i, key, v)).length;
      return on || n ? `<button class="chip fchip${on ? " on" : ""}" data-f="${key}" data-v="${esc(v)}" aria-pressed="${on}"${key === "where" && WHERE_TITLE[v] ? ` title="${esc(WHERE_TITLE[v])}"` : ""}>${esc(t)} <span>${n}</span></button>` : "";
    }).join("");
    return chips ? `<div class="spk-chips spk-frow"><span class="spk-chl">${label}</span>${chips}</div>` : "";
  };
  const optHas = (i, k, v) => k === "lib" ? (i.libraries || []).includes(v) : k === "where" ? whereOf(i, v) : k === "kind" ? i.kind === v : k === "cat" ? (i.categories || []).includes(v) : (i.authors || []).includes(v);
  const uniq = (fn) => [...new Set(all.flatMap(fn))];
  const cats = uniq((i) => i.categories || []).sort((a, b) => catLabel(a).localeCompare(catLabel(b))).map((c) => [c, catLabel(c)]);
  const kinds = uniq((i) => [i.kind]).sort().map((k) => [k, kindLabel(k)]);
  const libs = L.libraries.map((l) => [l.id, l.name + (l.kind === "local" ? " (Pi)" : "")]);
  const authors = uniq((i) => i.authors || []).sort((a, b) => a.localeCompare(b));
  const picked = f.author || [];
  const authorRow = authors.length > 1 ? `<div class="spk-chips spk-frow"><span class="spk-chl">Author</span>${picked.map((a) => `<button class="chip fchip on" data-f="author" data-v="${esc(a)}" aria-pressed="true">${esc(a)}</button>`).join("")}
    <select id="spk-fauthor" aria-label="Add an author filter"><option value="">${picked.length ? "Add another…" : "Any author"}</option>${authors.filter((a) => !picked.includes(a) && all.some((i) => passes(i, "author") && (i.authors || []).includes(a))).map((a) => `<option value="${esc(a)}">${esc(a)}</option>`).join("")}</select></div>` : "";
  const whereOn = (SPK.f.where || []).filter((w) => w === "local" || w === "remote");
  const allN = all.length;
  const allChip = `<button class="chip fchip${whereOn.length ? "" : " on"}" data-whereall="1" aria-pressed="${!whereOn.length}" title="Every title, wherever it lives">All <span>${allN}</span></button>`;
  const whereRow = `<div class="spk-chips spk-frow"><span class="spk-chl">Where</span>${allChip}${WHERE.map(([v, t]) => {
    const on = whereOn.includes(v), n = all.filter((i) => whereOf(i, v)).length;
    return `<button class="chip fchip${on ? " on" : ""}" data-f="where" data-v="${esc(v)}" aria-pressed="${on}" title="${esc(WHERE_TITLE[v])}">${esc(t)} <span>${n}</span></button>`;
  }).join("")}</div>`;
  return `<div class="spk-fbar">${whereRow}${L.libraries.length > 1 ? group("lib", "Library", libs) : ""}${kinds.length > 1 ? group("kind", "Kind", kinds) : ""}${group("cat", "Category", cats)}${authorRow}${storageKey()}</div>`;
}

function selBar(items) {
  const chosen = items.filter((i) => SPK.sel.has(i.id)), bytes = chosen.reduce((s, i) => s + (i.bytes || 0), 0);
  const off = !localOk(), why = off ? ` disabled title="The Pi drive is not mounted"` : "";
  const ofs = SPK.sel.size - chosen.length;
  return `<div class="spk-selbar"><b>${chosen.length}</b> selected${ofs ? ` <span class="muted">(+${ofs} not shown)</span>` : ""} · ${sz(bytes)}
    <button class="btn ghost" data-selall="1">Select all ${items.length} shown</button><button class="btn ghost" data-selnone="1">Select none</button><span class="spacer"></span>
    <button class="btn primary" data-pull="pinned" ${SPK.sel.size ? "" : "disabled"}${why} title="Copy the selected titles onto this Pi's drive, kept until you remove them">Copy to this Pi</button>
    <button class="btn" data-rmlocal="1" ${SPK.sel.size ? "" : "disabled"}>Remove local copy</button>
    ${off ? `<div class="small muted spk-selnote">The Pi's library drive is not mounted, so nothing can be copied yet.</div>` : ""}
    <div id="spk-plan" class="spk-plan${SPK.planned ? "" : " hidden"}">${planHtml()}</div></div>`;
}
function planHtml() {
  const p = SPK.planned;
  if (!p) return "";
  const todo = p.items.filter((i) => i.action === "copy" || i.action === "promote"), skip = p.items.filter((i) => i.action === "skip"), have = p.items.filter((i) => i.action === "have");
  const lead = "Copy to this Pi";
  return `<div><b>${lead}:</b> ${todo.length} to do · ${sz(p.copy_bytes)} to copy · ${sz(p.free_bytes)} free on the drive${have.length ? ` · ${have.length} already there` : ""}</div>
    ${p.message ? `<div class="small ${p.fits ? "muted" : "warnt"}">${esc(p.message)}</div>` : ""}
    ${skip.length ? `<details class="small muted"><summary>${skip.length} skipped</summary>${skip.map((i) => `<div>${esc(i.title)}: ${esc(i.reason)}</div>`).join("")}</details>` : ""}
    <div class="spk-plan-b"><button class="btn primary" data-pullgo="${p.mode}" ${todo.length && (p.fits || !p.copy_bytes) && p.available ? "" : "disabled"}>${todo.length ? `Copy ${todo.length} ${todo.length === 1 ? "title" : "titles"}` : "Nothing to copy"}</button>
    <button class="btn ghost" data-plancancel="1">Cancel</button></div>`;
}

function allPage() {
  const all = SPK.lib.items;
  const items = sortItems(all.filter((i) => passes(i)), SPK.sort);
  if (SPK.autoSel) { SPK.autoSel = false; SPK.sel = new Set(items.map((i) => i.id)); }
  const sel = `<label class="spk-sortl">Sort <select id="spk-sort">${[["title", "Title"], ["author", "Author"], ["added", "Recently added"], ["recent", "Recently played"], ["length", "Length"]].map(([v, t]) => `<option value="${v}" ${SPK.sort === v ? "selected" : ""}>${t}</option>`).join("")}</select></label>`;
  const lay = `<div class="spk-lay" role="group" aria-label="Layout"><button type="button" class="btn ghost${SPK.layout !== "list" ? " on" : ""}" data-layout="tiles" aria-pressed="${SPK.layout !== "list"}">Tiles</button><button type="button" class="btn ghost${SPK.layout === "list" ? " on" : ""}" data-layout="list" aria-pressed="${SPK.layout === "list"}">List</button></div>`;
  const probs = SPK.lib.problems.length ? `<details class="spk-probs"><summary>${SPK.lib.problems.length} scan notes</summary><ul>${SPK.lib.problems.map((p) => `<li class="small">${esc(p)}</li>`).join("")}</ul></details>` : "";
  const count = anyFilter() ? `${items.length} of ${all.length} titles${SPK.q ? ` matching “${esc(SPK.q)}”` : ""}` : `All ${all.length} titles`;
  return `${filterBar(all)}<div class="spk-bar2"><div class="muted">${count}</div>${anyFilter() ? `<button class="btn ghost" data-fclear="1">Clear all</button>` : ""}<div class="spacer"></div>
    <button class="btn${SPK.selMode ? " primary" : ""}" data-selmode="1" aria-pressed="${SPK.selMode}">${SPK.selMode ? "Done selecting" : "Select"}</button>${lay}${sel}</div>
    ${SPK.selMode ? selBar(items) : ""}${grid(items, { pick: SPK.selMode })}${probs}`;
}

function librariesPage() {
  const L = SPK.lib, lc = (L.local && L.local.local) || {}, items = L.items;
  const libCard = (l) => {
    const mine = items.filter((i) => (i.libraries || []).includes(l.id));
    const bytes = mine.reduce((s, i) => s + (i.bytes || 0), 0);
    return `<div class="pcard spk-lib"><div class="spk-lib-h"><h3>${esc(l.name)}</h3><span class="badge ${l.available ? "info" : "caution"}">${l.kind === "local" ? "On the Pi" : "Archive (read-only)"}${l.available ? "" : " · not reachable"}</span></div>
      <div class="mono small brk muted">${esc(l.kind === "local" ? lc.root || l.root : l.root)}</div>
      <div>${mine.length} ${mine.length === 1 ? "title" : "titles"} · ${sz(bytes)}${l.mirror_of ? ` · copies from ${esc((L.libraries.find((x) => x.id === l.mirror_of) || {}).name || l.mirror_of)}` : ""}</div>
      <div class="spk-lib-a"><a class="btn ghost" href="#spoken/all?lib=${enc(l.id)}">Browse</a></div></div>`;
  };
  const pct = (n, d) => d ? Math.min(100, 100 * n / d).toFixed(1) : 0;
  const drive = lc.available
    ? `<div class="pcard spk-drive"><h3>Pi drive</h3><div class="mono small brk muted">${esc(lc.dir)}</div>
        <div class="spk-meter"><i style="width:${pct(lc.total_bytes - lc.free_bytes, lc.total_bytes)}%"></i></div>
        <div class="small muted">${sz(lc.free_bytes)} free of ${sz(lc.total_bytes)} · keeps ${sz(lc.floor_bytes)} free</div>
        ${lc.on_system_disk ? `<div class="badge caution">This folder is on the SD card, not a separate drive</div>` : ""}
        <table class="spk-kv"><tr><th>On this Pi</th><td>${(lc.pinned_count || 0) + (lc.temp_count || 0)} · ${sz((lc.pinned_bytes || 0) + (lc.temp_bytes || 0))}</td></tr></table>
        ${lc.temp_count ? `<div class="muted small">Of those, ${lc.temp_count} ${lc.temp_count === 1 ? "is" : "are"} temporary (${sz(lc.temp_bytes)} of the ${sz(lc.cap_bytes)} cache cap) and may be cleared to free space.</div>` : ""}</div>`
    : `<div class="pcard spk-drive"><h3>Pi drive</h3><div class="badge caution">Not available</div><p class="muted small">${esc(lc.why_not || "no drive")}. Everything plays from the NAS until the drive is there; nothing is copied or created. The folder is set by <span class="mono">[local] dir</span> in <span class="mono">${esc(L.config)}</span>.</p></div>`;
  const cats = {};
  items.forEach((i) => (i.categories || []).forEach((c) => { const e = cats[c] = cats[c] || { n: 0, b: 0, loc: 0 }; e.n++; e.b += i.bytes || 0; if (i.local) e.loc++; }));
  const rows = Object.entries(cats).sort((a, b) => catLabel(a[0]).localeCompare(catLabel(b[0]))).map(([c, e]) => `<tr><td>${esc(catLabel(c))}</td><td>${e.n}</td><td>${sz(e.b)}</td><td>${e.loc}</td>
    <td><a href="#spoken/all?cat=${enc(c)}">Browse</a> · <a href="#spoken/all?cat=${enc(c)}&select=1">Select all to pull</a></td></tr>`).join("");
  const local = sortItems(items.filter((i) => i.local), "title");
  const lrows = local.map((i) => `<tr><td><a href="${route("item/" + enc(i.id))}">${esc(i.title)}</a></td><td>${locIcons(i)}</td><td>${sz(i.bytes)}</td>
    <td>${i.availability === "local" ? "" : `<button class="btn ghost" data-rmone="${esc(i.id)}">Remove local copy</button>`}</td></tr>`).join("");
  return `<div class="spk-libs">${L.libraries.map(libCard).join("")}${drive}</div>
    <section class="spk-shelf"><div class="spk-sh"><h2>What could come to the Pi</h2></div>
      <table class="spk-tbl"><thead><tr><th>Category</th><th>Titles</th><th>Size on the NAS</th><th>On the Pi</th><th></th></tr></thead><tbody>${rows || `<tr><td colspan="5" class="muted">No categories yet.</td></tr>`}</tbody></table></section>
    <section class="spk-shelf"><div class="spk-sh"><h2>On the Pi</h2></div>
      ${local.length ? `<table class="spk-tbl"><thead><tr><th>Title</th><th>Location</th><th>Size</th><th></th></tr></thead><tbody>${lrows}</tbody></table>` : `<div class="empty">Nothing copied to the Pi yet.</div>`}</section>`;
}

// ------------------------------------------------------------------ pulling to the Pi
function paintJobs() {
  const el = $("#spk-jobs");
  if (!el) return;
  const j = SPK.lib && SPK.lib.local && SPK.lib.local.jobs;
  if (!j) { el.classList.add("hidden"); return; }
  const c = j.current, bad = (j.done || []).filter((d) => !d.ok && d.at > SPK.jobsHide && d.at > Date.now() / 1000 - 900 && d.message !== "cancelled");
  let h = "";
  if (c) {
    const pc = c.bytes_total ? (100 * c.bytes_done / c.bytes_total).toFixed(0) : 0;
    h += `<div class="spk-job"><span>Copying <b>${esc(c.title)}</b> to this Pi · ${esc(c.phase)}${c.files_total ? ` · file ${Math.min(c.files_done + 1, c.files_total)} of ${c.files_total}` : ""} · ${sz(c.bytes_done)} of ${sz(c.bytes_total)}${j.queue.length ? ` · ${j.queue.length} more queued` : ""}</span>
      <div class="spk-meter"><i style="width:${pc}%"></i></div><button class="btn ghost" data-pullcancel="1">Cancel</button></div>`;
  } else if (j.queue.length) h += `<div class="spk-job"><span>${j.queue.length} queued</span><button class="btn ghost" data-pullcancel="1">Cancel</button></div>`;
  bad.slice(0, 3).forEach((d) => { h += `<div class="spk-job fail"><span><b>${esc(d.title)}</b>: ${esc(d.message)}</span><button class="btn ghost" data-jobsdismiss="1">Dismiss</button></div>`; });
  el.innerHTML = h;
  el.classList.toggle("hidden", !h);
  paintLocBusy();
}
function paintLocBusy() {
  $$(".spk-locs").forEach((el) => {
    const b = $("[data-loc-id]", el);
    const id = b && b.dataset.locId;
    const it = (id && SPK.byId[id]) || (SPK.item && ((SPK.item.id === id) || (SPK.item.summary && SPK.item.summary.id === id)) && SPK.item);
    if (it) el.outerHTML = locIcons(it);
  });
}
async function pollJobs() {
  clearTimeout(SPK.jt); SPK.jt = 0;
  if (!S.view.startsWith("spoken")) return;
  let r;
  try { r = await get("/spoken/local"); } catch (e) { return; }
  if (SPK.lib) SPK.lib.local = r;
  paintJobs();
  const j = r.jobs;
  if (j.running || j.queue.length) { SPK.jobsWas = true; SPK.jt = setTimeout(pollJobs, 1500); return; }
  if (SPK.jobsWas) {
    SPK.jobsWas = false;
    const ok = (j.done || []).filter((d) => d.ok).length;
    await loadLib(true);
    toast(ok ? "Copy finished" : "Copy stopped");
    if (S.view.startsWith("spoken")) body(S.view.slice(7));
  }
}
async function planFor(ids, mode) {
  try { return await post("/spoken/local/plan", { item_ids: ids, mode }); } catch (e) { fail(e); return null; }
}
async function startPull(ids, mode) {
  closePop();
  try { const r = await post("/spoken/local/pull", { item_ids: ids, mode }); toast(r.queued ? `Copying ${r.queued} ${r.queued === 1 ? "title" : "titles"} to this Pi` : "Nothing new to copy"); }
  catch (e) { return fail(e); }
  SPK.planned = null;
  SPK.jobsWas = true;
  pollJobs();
}
async function removeLocal(ids) {
  const msg = `Remove the Pi copy of ${ids.length} ${ids.length === 1 ? "title" : "titles"}? The copy in the library is not touched.`;
  if (!confirm(msg)) return;
  closePop();
  try {
    const r = await post("/spoken/local/remove", { item_ids: ids, pinned_ok: true });
    const bad = r.results.filter((x) => !x.ok);
    toast(bad.length ? `${r.results.length - bad.length} removed; ${bad[0].error}` : `Removed ${r.results.length} from the Pi`, !!bad.length);
  } catch (e) { return fail(e); }
  await loadLib(true);
  body(S.view.slice(7));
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
        <div class="spk-ttrow spk-title-row"><h2 class="spk-title">${esc(it.title)}</h2>${locIcons(it)}</div>
        ${it.series ? `<a class="spk-series" href="${route("series/" + enc(it.series))}">${esc(it.series)}${it.series_index != null ? ` · Book ${+it.series_index}` : ""}</a>` : ""}
        <div class="spk-by">${it.authors.length ? `By ${it.authors.map((a) => `<a href="${route("authors/" + enc(a))}">${esc(a)}</a>`).join(", ")}` : `<span class="muted">Author not recorded</span>`}
          ${it.narrators.length ? ` · Read by ${it.narrators.map((a) => `<a href="${route("narrators/" + enc(a))}">${esc(a)}</a>`).join(", ")}` : it.narrators_unknown ? ` · <span class="muted">Narrator unknown</span>` : ""}</div>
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
        ${(it.libraries || []).map((l) => `<tr><th>${esc(l.name || l.id)}</th><td class="small">${l.kind === "local" ? "On this Pi" : "Library"}${l.kind === "local" && l.tier === "temp" ? " · temporary (the cache may clear it)" : l.kind === "local" && !l.tier ? " · not managed here" : ""} · ${sz(l.bytes)}<div class="mono brk muted">${esc(l.full || l.path)}</div></td></tr>`).join("")}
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
        <button class="spk-ib" data-ctl="outputs" aria-label="Speakers" title="Speakers">${ic("out")}</button>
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
  showPop(p, anchor);
}
function locPop(kind, id, anchor) {
  const it = (SPK.item && (SPK.item.id === id || (SPK.item.summary && SPK.item.summary.id === id)) && SPK.item) || SPK.byId[id];
  if (!it) return;
  if (SPK.pop && SPK.popAnchor === anchor) { closePop(); return; }
  closePop();
  const f = locFlags(it), off = !localOk();
  const p = document.createElement("div");
  p.className = "spk-pop spk-locpop";
  p.setAttribute("role", "dialog");
  p.setAttribute("aria-modal", "false");
  p.tabIndex = -1;
  if (kind === "local") {
    const loc = localCopies(it)[0];
    const note = f.availability === "temp"
      ? "On this Pi as a temporary copy. The cache may clear it to free space when you finish, or when space is needed."
      : f.availability === "local"
        ? "A copy already on the Pi's drive that Spoken does not manage here."
        : "On this Pi — kept until you remove it.";
    p.setAttribute("aria-labelledby", "spk-locpop-t");
    p.innerHTML = `<div class="lbl" id="spk-locpop-t">On this Pi</div>
      <p class="spk-pop-note">${esc(note)}</p>
      ${loc ? `<div class="spk-pop-loc"><div class="spk-pop-name">${esc(loc.name || "Pi library")}</div><div class="mono small brk">${esc(locFull(loc))}</div>${loc.bytes ? `<div class="muted small">${sz(loc.bytes)}</div>` : ""}</div>` : ""}
      ${f.availability === "temp" ? `<button type="button" data-settier="pinned" data-ids="${esc(f.id)}">Keep on this Pi</button>` : ""}
      ${f.availability === "temp" || f.availability === "pinned" ? `<button type="button" data-rmone="${esc(f.id)}">Remove local copy</button>` : ""}`;
  } else {
    const rem = remoteCopies(it);
    p.setAttribute("aria-labelledby", "spk-locpop-t");
    p.innerHTML = `<div class="lbl" id="spk-locpop-t">In a library</div>
      ${rem.map((c) => `<div class="spk-pop-loc"><div class="spk-pop-name">${esc(c.name || c.id)}</div><div class="mono small brk">${esc(locFull(c))}</div>${c.bytes ? `<div class="muted small">${sz(c.bytes)}</div>` : ""}</div>`).join("") || `<p class="spk-pop-note">No remote location recorded.</p>`}
      ${f.local ? `<p class="spk-pop-note muted">Already copied to this Pi.</p>` : `<button type="button" data-pull="pinned" data-id="${esc(f.id)}"${off ? ` disabled title="The Pi drive is not mounted"` : ""}>Copy to this Pi</button>`}`;
  }
  showPop(p, anchor, "below");
}
function showPop(p, anchor, prefer) {
  document.body.appendChild(p);
  placePop(p, anchor, prefer);
  SPK.pop = p;
  SPK.popAnchor = anchor;
  if (anchor && anchor.setAttribute) anchor.setAttribute("aria-expanded", "true");
  p.addEventListener("click", onClick);
  p.addEventListener("keydown", popKey);
  setTimeout(() => document.addEventListener("click", closePopOutside, true), 0);
  const first = $("button:not([disabled])", p) || p;
  first.focus();
}
function placePop(p, anchor, prefer) {
  const r = anchor.getBoundingClientRect(), m = 8, w = p.offsetWidth, h = p.offsetHeight;
  let left = r.left + r.width / 2 - w / 2;
  left = Math.max(m, Math.min(window.innerWidth - w - m, left));
  const below = r.bottom + 8, above = r.top - h - 8;
  const wantBelow = prefer === "below" || above < m;
  let top = wantBelow && below + h + m <= window.innerHeight ? below : (above >= m ? above : Math.max(m, below));
  if (top + h + m > window.innerHeight) top = Math.max(m, window.innerHeight - h - m);
  p.style.left = left + "px";
  p.style.top = top + "px";
}
function popKey(e) {
  if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closePop(); return; }
  if (e.key !== "Tab") return;
  const btns = $$("button, [href], input, select, textarea", SPK.pop).filter((x) => !x.disabled && x.tabIndex !== -1);
  if (!btns.length) return;
  const i = btns.indexOf(document.activeElement);
  if (e.shiftKey && (i <= 0)) { e.preventDefault(); btns[btns.length - 1].focus(); }
  else if (!e.shiftKey && (i === btns.length - 1 || i < 0)) { e.preventDefault(); btns[0].focus(); }
}
function closePopOutside(e) { if (SPK.pop && !SPK.pop.contains(e.target) && e.target !== SPK.popAnchor && !(SPK.popAnchor && SPK.popAnchor.contains(e.target))) closePop(); }
function closePop() {
  if (SPK.popAnchor && SPK.popAnchor.setAttribute) SPK.popAnchor.setAttribute("aria-expanded", "false");
  const back = SPK.popAnchor;
  if (SPK.pop) { SPK.pop.remove(); SPK.pop = null; }
  SPK.popAnchor = null;
  document.removeEventListener("click", closePopOutside, true);
  if (back && typeof back.focus === "function") back.focus();
}

function onClick(e) {
  const locb = e.target.closest("[data-loc]");
  if (locb && locb.dataset.loc) {
    e.preventDefault(); e.stopPropagation();
    return locPop(locb.dataset.loc, locb.dataset.locId, locb);
  }
  const t = e.target.closest("button, a");
  if (!t) return;
  const d = t.dataset;
  if (d.whereall) { e.preventDefault(); delete SPK.f.where; return applyFilters(); }
  if (d.layout) { SPK.layout = d.layout; try { localStorage.setItem("spk.layout", d.layout); } catch (err) { /* storage unavailable */ } return body(S.view.slice(7)); }
  const pk = e.target.closest("[data-pick]");
  if (pk && SPK.selMode && !t.closest(".spk-selbar")) { e.preventDefault(); const id = pk.dataset.pick; if (SPK.sel.has(id)) SPK.sel.delete(id); else SPK.sel.add(id); SPK.planned = null; return body(S.view.slice(7)); }
  if (d.f) { e.preventDefault(); const a = (SPK.f[d.f] = SPK.f[d.f] || []), k = a.indexOf(d.v); if (k >= 0) a.splice(k, 1); else a.push(d.v); if (!a.length) delete SPK.f[d.f]; return applyFilters(); }
  if (d.fclear) { e.preventDefault(); SPK.f = {}; SPK.q = ""; const q = $("#spk-q"); if (q) q.value = ""; return applyFilters(); }
  if (d.selmode) { SPK.selMode = !SPK.selMode; SPK.planned = null; return body(S.view.slice(7)); }
  if (d.selall) { $$("[data-pick]").forEach((n) => SPK.sel.add(n.dataset.pick)); SPK.planned = null; return body(S.view.slice(7)); }
  if (d.selnone) { SPK.sel.clear(); SPK.planned = null; return body(S.view.slice(7)); }
  if (d.pull && !d.id) { return planFor([...SPK.sel], d.pull).then((p) => { if (p) { SPK.planned = p; body(S.view.slice(7)); } }); }
  if (d.pullgo) { return startPull([...SPK.sel], d.pullgo); }
  if (d.plancancel) { SPK.planned = null; return body(S.view.slice(7)); }
  if (d.pullcancel) { return post("/spoken/local/cancel").then(() => pollJobs()).catch(fail); }
  if (d.jobsdismiss) { SPK.jobsHide = Math.floor(Date.now() / 1000); return paintJobs(); }
  if (d.rmlocal) { return removeLocal([...SPK.sel].filter((id) => (SPK.byId[id] || {}).local)); }
  if (d.rmone) { return removeLocal([d.rmone]); }
  if (d.settier) { closePop(); return post("/spoken/local/tier", { item_ids: d.ids.split(","), mode: d.settier }).then(() => loadLib(true)).then(() => body(S.view.slice(7))).catch(fail); }
  if (d.pull && d.id) {
    return planFor([d.id], d.pull).then((p) => {
      if (!p) return;
      const it = p.items[0];
      if (it.action === "skip") return toast(it.reason, true);
      if (it.action === "have") return toast(it.reason);
      if (!p.fits && p.copy_bytes) return toast(p.message, true);
      if (it.action === "promote" || confirm(`Copy to this Pi: copy ${sz(it.bytes)} from the library, verified by size and checksum?`)) startPull([d.id], d.pull);
    });
  }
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
  if (!S.view.startsWith("spoken") || e.metaKey || e.ctrlKey || e.altKey) return;
  if (e.key === "Escape" && SPK.pop) { e.preventDefault(); closePop(); return; }
  if (e.target.closest("input, textarea, select")) return;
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

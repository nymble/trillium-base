// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Trillium Console: Radio page. Stations, favourites, live ICY title, play/stop
// (no seek or queue). Playback is on the unit (MPD stream URLs) through the same
// output picker and volume as Music. Loaded after music.js; uses its helpers.
"use strict";

const RA = {
  poll: 0, volBound: false,
  catalog: [], groups: [], groupName: {}, mine: [], dir: [], dirLast: null,
  file: "", filter: "all", q: "", adfree: false, logoCache: new Map(), obs: null,
};
const RA_FAV_KEY = "tbase.radio.favs";
const RA_RECENT_KEY = "tbase.radio.recent";
const RA_RECENT_MAX = 12;

// Old Music radio routes (#music/radio) always open #radio. A saved Music tab of
// "radio" is migrated once, and only when this visit would have shown that tab.
(function () {
  try {
    if (localStorage.getItem("tbase.music.tab") === "radio") {
      localStorage.setItem("tbase.music.tab", "albums");
      if (typeof MU !== "undefined") MU.tab = "albums";
      window.__tbaseOpenRadio = true;
    }
  } catch (e) { /* storage unavailable */ }
})();
function radioHashRedirect(fromLoad) {
  const raw = (location.hash || "").replace(/^#/, "");
  const named = raw === "music/radio" || raw.startsWith("music/radio?") || raw.startsWith("music/radio/");
  const pending = fromLoad && window.__tbaseOpenRadio && (raw === "music" || raw === "");
  if (fromLoad) window.__tbaseOpenRadio = false;
  if (!named && !pending) return false;
  if (raw !== "radio") {
    location.replace("#radio");
    return true;
  }
  return false;
}


const RA_STOP_ICON = '<path d="M7 7h10v10H7z" fill="currentColor"/>';
const raIcon = (n) => n === "stop"
  ? `<svg viewBox="0 0 24 24" width="22" height="22" fill="none" aria-hidden="true">${RA_STOP_ICON}</svg>`
  : muIcon(n);

function raLoadList(key, fallback) {
  try { return JSON.parse(localStorage.getItem(key) || "") || fallback; } catch (e) { return fallback; }
}
function raSaveList(key, v) {
  try { localStorage.setItem(key, JSON.stringify(v)); } catch (e) { /* storage unavailable */ }
}
function raFavs() { return raLoadList(RA_FAV_KEY, []).map(String); }
function raIsFav(id) { return raFavs().includes(String(id)); }
function raToggleFav(id) {
  const k = String(id);
  const cur = raFavs();
  const next = cur.includes(k) ? cur.filter((x) => x !== k) : [k, ...cur];
  raSaveList(RA_FAV_KEY, next);
  return next.includes(k);
}
function raRecent() { return raLoadList(RA_RECENT_KEY, []); }
function raRemember(s) {
  if (!s) return;
  const at = Date.now();
  const rec = { id: String(s.key != null ? s.key : s.id), name: s.name, url: s.url, at };
  const rest = raRecent().filter((x) => x.id !== rec.id && x.url !== rec.url);
  raSaveList(RA_RECENT_KEY, [rec, ...rest].slice(0, RA_RECENT_MAX));
}


// ------------------------------------------------------------------ station sources
// Three kinds of card share one shape {key, name, url, place, tags, desc, codec, br, ads, home, logo, kind}:
//   catalog   the built-in list (data/radio-stations.json), checked to play from this unit
//   mine      streams saved on this unit (streams.m3u): added by URL or saved from the directory
//   directory results of a radio-browser.info search; not saved until you press Save
function raCard(s, kind) {
  if (kind === "catalog") return { ...s, key: s.id, kind, tags: s.tags || [] };
  if (kind === "mine") return { key: String(s.id), id: s.id, name: s.name, url: s.url, place: "", tags: [], desc: "", codec: "", br: 0, ads: null, home: "", logo: "", kind, group: "mine" };
  return { key: "d:" + s.url, name: s.name, url: s.url, place: s.place || "", tags: s.tags || [], desc: "", codec: raCodec(s.codec), br: s.br || 0, ads: null, home: s.home || "", logo: s.logo || "", kind, group: "directory", cc: s.cc, votes: s.votes };
}
function raCodec(c) {
  const k = String(c || "").toLowerCase();
  return k.startsWith("aac") ? "AAC" : k === "mp3" || k === "mpeg" ? "MP3" : k.startsWith("ogg") ? "Ogg" : k === "flac" ? "FLAC" : k.toUpperCase();
}
function raAll() {
  return [...RA.catalog, ...RA.mine, ...RA.dir];
}
function raFind(key) { return raAll().find((s) => s.key === String(key)); }
function raSameUrl(a, b) { return String(a).replace(/^https?:\/\//, "") === String(b).replace(/^https?:\/\//, ""); }

function raCurrent() {
  const p = MU.st && MU.st.player;
  const cur = p && p.current;
  if (!cur || !cur.stream) return null;
  return { player: p, cur };
}
function raPlayingStation() {
  const c = raCurrent();
  if (!c) return null;
  const all = raAll();
  const url = c.cur.url || "";
  const ref = c.cur.ref != null ? String(c.cur.ref) : "";
  return (ref && all.find((s) => s.kind === "mine" && s.key === ref)) || (url && all.find((s) => raSameUrl(s.url, url))) || null;
}
function raPlayingId() {
  const s = raPlayingStation();
  return s ? s.key : "";
}
function raIsLive() {
  const c = raCurrent();
  return !!(c && c.player.state === "play");
}

// ------------------------------------------------------------------ logos
// Logos are fetched once by the unit (/radio/art) and served from its disk; the page never
// reaches a station's website. A card with no logo, or one that fails, keeps its initials tile.
function raInitials(name) {
  const w = String(name || "").replace(/\b(radio|fm|am|the|and|of)\b|[0-9.]+/gi, " ").split(/[^A-Za-z\u00C0-\u024F]+/).filter(Boolean);
  const t = (w.length ? w : String(name || "?").split(/\s+/)).slice(0, 2).map((x) => x[0]).join("");
  return (t || "?").toUpperCase();
}
function raLogoUrl(u) {
  if (!RA.logoCache.has(u)) {
    RA.logoCache.set(u, fetch(`/api/v1/radio/art?u=${encodeURIComponent(u)}`, { headers: { Authorization: `Bearer ${S.token}` }, cache: "force-cache" })
      .then((r) => (r.ok ? r.blob() : null)).then((b) => (b ? URL.createObjectURL(b) : null)).catch(() => null));
  }
  return RA.logoCache.get(u);
}
function raSetLogo(el, url) {
  if (!url || !el.isConnected) return;
  let img = el.querySelector("img");
  if (!img) { img = document.createElement("img"); img.alt = ""; img.decoding = "async"; el.appendChild(img); }
  img.onload = () => el.classList.add("has-img");
  img.onerror = () => { el.classList.remove("has-img"); img.remove(); };
  img.src = url;
}
function raHydrateLogos(root) {
  if (!RA.obs) {
    RA.obs = new IntersectionObserver((ents) => ents.forEach((e) => {
      if (!e.isIntersecting) return;
      RA.obs.unobserve(e.target);
      const u = e.target.dataset.logo;
      if (u) raLogoUrl(u).then((b) => raSetLogo(e.target, b));
    }), { rootMargin: "240px" });
  }
  $$(".ra-logo[data-logo]", root).forEach((el) => RA.obs.observe(el));
}

// ------------------------------------------------------------------ page
async function renderRadio() {
  $("#main").innerHTML = `<div class="mu ra">
    ${head("Radio", `<div class="mu-head-ctl">
      <button type="button" class="mu-out" id="ra-out-ind" title="Choose output" aria-label="Output">${muIcon("speaker")}<span class="mu-out-l">${esc(muOutCurrent())}</span></button>
    </div>`)}
    <div id="ra-now" class="ra-now card" role="region" aria-label="Now playing"></div>
    <div id="ra-body" class="mu-body"></div>
  </div>`;
  $("#ra-out-ind").onclick = () => muOutputs();
  raPaintNow();
  raBody();
  raStartPoll();
}

function raPaintNow() {
  const el = $("#ra-now");
  if (!el) return;
  const c = raCurrent();
  const st = raPlayingStation();
  const p = (MU.st && MU.st.player) || { connected: false, state: "stop" };
  const playing = !!(c && p.state === "play");
  const paused = !!(c && p.state === "pause");
  const live = !!(c && c.cur.live);
  const title = c ? (live ? c.cur.live : (c.cur.title || (st && st.name) || "Internet radio")) : "Choose a station";
  const stationLine = st ? st.name : (c ? (c.cur.title || "Internet radio") : "");
  const sub = !p.connected
    ? (p.error || "Player is not connected")
    : c
      ? (live ? stationLine : (c.cur.subtitle || "Internet radio"))
      : (p.state === "play" && p.current ? `Music is playing: ${p.current.title || "a track"}` : "Internet radio plays on this unit.");
  const liveLine = c ? (playing ? "On air" : (paused ? "Paused" : "")) : "";
  const fmt = c && (c.cur.codec || p.audio) ? [c.cur.codec, p.audio].filter(Boolean).join(" · ") : "";
  const vmax = (MU.st && MU.st.volume_max) || 100;
  const vol = p.volume >= 0 ? p.volume : 0;
  const canStop = !!(c || p.state === "play" || p.state === "pause");
  el.classList.toggle("idle", !c);
  if (!el.dataset.built) {
    el.dataset.built = "1";
    el.innerHTML = `<div class="mu-art ra-now-art mu-glyph ra-logo" id="ra-now-art" aria-hidden="true"><span>≋</span></div>
    <div class="ra-now-meta">
      <h2 id="ra-now-t"></h2>
      <div class="mu-t2" id="ra-now-s"></div>
      <div class="ra-now-live" id="ra-now-live"></div>
      <div class="mono small muted" id="ra-now-fmt"></div>
    </div>
    <div class="ra-now-ctl">
      <button class="mu-ib mu-main" id="ra-stop" aria-label="Stop" title="Stop">${raIcon("stop")}</button>
      <label class="mu-vol" title="Player volume (the DAC level and synth master are unchanged)">${muIcon("vol")}<input type="range" id="ra-vol" min="0" max="${vmax}" step="1" value="0" aria-label="Player volume"><output class="mono small" id="ra-vol-v">—</output></label>
    </div>`;
    $("#ra-stop", el).onclick = () => {
      const pl = (MU.st && MU.st.player) || {};
      if (pl.state === "play" || pl.state === "pause") muCtl("stop");
    };
    bindMusicCtl($("#ra-vol", el));
  }
  $("#ra-now-t", el).textContent = title;
  $("#ra-now-s", el).textContent = sub;
  $("#ra-now-live", el).textContent = liveLine;
  $("#ra-now-fmt", el).textContent = fmt;
  const art = $("#ra-now-art", el);
  const lg = st && st.logo ? st.logo : "";
  if (art.dataset.logo !== lg) {
    art.dataset.logo = lg;
    art.classList.remove("has-img");
    const old = art.querySelector("img");
    if (old) old.remove();
    $("span", art).textContent = st ? raInitials(st.name) : "≋";
    if (lg) raLogoUrl(lg).then((b) => { if (art.dataset.logo === lg) raSetLogo(art, b); });
  }
  const stop = $("#ra-stop", el);
  stop.disabled = !canStop;
  stop.setAttribute("aria-label", playing || paused ? "Stop" : "Play");
  stop.title = playing || paused ? "Stop" : "Play";
  stop.innerHTML = playing || paused ? raIcon("stop") : muIcon("play");
  const v = $("#ra-vol", el);
  v.max = vmax;
  v.disabled = !(p.connected && p.volume >= 0);
  if (p.volume >= 0 && !ctlBusy("music")) {
    v.value = vol;
    $("#ra-vol-v", el).textContent = vol + "%";
  } else if (!(p.volume >= 0)) {
    $("#ra-vol-v", el).textContent = "—";
  }
  const out = $("#ra-out-ind");
  if (out) {
    const l = out.querySelector(".mu-out-l");
    if (l) l.textContent = muOutCurrent();
  }
  raMarkPlaying();
}

// ------------------------------------------------------------------ cards
const RA_ADS = {
  none: ["No ads", "No advertising on this stream"],
  pledge: ["Pledge drives", "Listener-supported: no commercials, but it asks for donations on air and credits sponsors"],
};
function raCardHtml(s) {
  const fav = raIsFav(s.key);
  const now = raPlayingId() === s.key;
  const live = now && raIsLive();
  const fmt = [s.codec, s.br ? `${s.br} kbps` : ""].filter(Boolean).join(" ");
  const ads = RA_ADS[s.ads];
  const saved = s.kind === "directory" && RA.mine.some((m) => raSameUrl(m.url, s.url));
  const tags = (s.tags || []).slice(0, 4).map((t) => `<button type="button" class="ra-tag" data-tag="${esc(t)}" title="Find more ${esc(t)}">${esc(t)}</button>`).join("");
  const sub = [s.place, s.kind === "mine" ? "Saved on this unit" : ""].filter(Boolean).join(" · ");
  return `<article class="ra-card${now ? " now" : ""}" data-k="${esc(s.key)}">
    <div class="ra-top">
      <div class="mu-art ra-logo" ${s.logo ? `data-logo="${esc(s.logo)}"` : ""} aria-hidden="true"><span>${esc(raInitials(s.name))}</span></div>
      <div class="ra-id"><h4 class="ra-name" title="${esc(s.name)}">${esc(s.name)}</h4>${sub ? `<div class="ra-place">${esc(sub)}</div>` : ""}</div>
    </div>
    ${s.desc ? `<p class="ra-desc">${esc(s.desc)}</p>` : (s.kind === "mine" ? `<p class="ra-desc ra-url mono">${esc(s.url)}</p>` : "")}
    ${s.source ? `<div class="ra-source">${esc(s.source)}</div>` : ""}
    ${tags ? `<div class="ra-tags">${tags}</div>` : ""}
    <div class="ra-meta">
      ${fmt ? `<span class="badge mono" title="Stream format">${esc(fmt)}</span>` : ""}
      ${ads ? `<span class="badge ${s.ads === "none" ? "ok" : "info"}" title="${esc(ads[1])}">${esc(ads[0])}</span>` : ""}
      ${s.kind === "catalog" ? `<span class="badge info" title="This stream was opened from this unit's network and delivered audio">Checked</span>` : ""}
    </div>
    <div class="ra-act">
      <button type="button" class="btn ${live ? "ghost" : "primary"} ra-play" data-play="${esc(s.key)}" aria-label="${live ? "Stop" : "Play"} ${esc(s.name)}">${live ? "Stop" : "Play"}</button>
      ${s.kind === "directory"
        ? `<button type="button" class="btn ghost" data-save="${esc(s.key)}" ${saved ? "disabled" : ""} title="Keep this station in My stations on this unit">${saved ? "Saved" : "Save"}</button>`
        : `<button type="button" class="btn ghost ra-star" data-fav="${esc(s.key)}" aria-pressed="${fav}" aria-label="${fav ? "Remove from favourites" : "Add to favourites"}" title="Favourite">${fav ? "★" : "☆"}</button>`}
      ${s.home ? `<a class="btn ghost ra-home" href="${esc(s.home)}" target="_blank" rel="noopener noreferrer" title="Open the station's website" aria-label="Website for ${esc(s.name)}">Website ↗</a>` : ""}
      ${s.kind === "mine" ? `<button type="button" class="btn ghost" data-srm="${esc(s.key)}" aria-label="Remove ${esc(s.name)}" title="Remove from this unit's list">Remove</button>` : ""}
    </div>
  </article>`;
}

// ------------------------------------------------------------------ filters
const RA_QUICK = [["all", "All"], ["fav", "Favourites"], ["mine", "My stations"]];
function raMatches(s, q) {
  if (!q) return true;
  const hay = [s.name, s.place, s.desc, s.source, (s.tags || []).join(" "), RA.groupName[s.group] || "", s.codec].join(" ").toLowerCase();
  return q.toLowerCase().split(/\s+/).filter(Boolean).every((w) => hay.includes(w));
}
function raFiltered() {
  const f = RA.filter, q = RA.q.trim();
  let list = f === "mine" ? RA.mine : f === "fav" ? [...RA.catalog, ...RA.mine].filter((s) => raIsFav(s.key)) : [...RA.catalog, ...RA.mine];
  if (!["all", "fav", "mine"].includes(f)) list = list.filter((s) => s.group === f);
  if (RA.adfree) list = list.filter((s) => s.ads === "none");
  return list.filter((s) => raMatches(s, q));
}
function raChipsHtml() {
  const n = (id) => id === "fav" ? raFavs().filter((k) => RA.catalog.some((s) => s.key === k) || RA.mine.some((s) => s.key === k)).length : id === "mine" ? RA.mine.length : RA.catalog.length;
  const quick = RA_QUICK.map(([id, name]) => `<button type="button" class="ra-chip${RA.filter === id ? " on" : ""}" data-f="${id}" aria-pressed="${RA.filter === id}">${esc(name)}<span class="ra-n">${n(id)}</span></button>`).join("");
  const groups = RA.groups.map((g) => `<button type="button" class="ra-chip${RA.filter === g.id ? " on" : ""}" data-f="${esc(g.id)}" aria-pressed="${RA.filter === g.id}">${esc(g.name)}<span class="ra-n">${RA.catalog.filter((s) => s.group === g.id).length}</span></button>`).join("");
  return `${quick}<span class="ra-sep" aria-hidden="true"></span>${groups}<span class="ra-sep" aria-hidden="true"></span><button type="button" class="ra-chip${RA.adfree ? " on" : ""}" data-adfree="1" aria-pressed="${RA.adfree}" title="Only stations with no advertising at all">No ads</button>`;
}

async function raBody() {
  const el = $("#ra-body");
  if (!el) return;
  try { await raLoad(); } catch (e) { el.innerHTML = `<div class="empty-state">${esc(e.message || e)}</div>`; return; }
  if (!$("#ra-body")) return;
  el.innerHTML = `
    <div class="ra-tools">
      <input class="input ra-search" id="ra-q" type="search" placeholder="Search stations by name, place or genre" aria-label="Search stations" autocomplete="off" value="${esc(RA.q)}">
      <div class="ra-dsearch">
        <select id="ra-dmode" aria-label="Search the directory by"><option value="name">name</option><option value="tag">genre</option></select>
        <button type="button" class="btn ghost" id="ra-dgo" title="Search the public radio-browser.info directory for more stations">Search directory</button>
      </div>
    </div>
    <div class="ra-chips" id="ra-chips" role="group" aria-label="Genre filters"></div>
    <div id="ra-grid"></div>
    <div id="ra-dir"></div>
    <form class="mu-add" id="ra-add"><h3 class="mu-h">Add a station by URL</h3>
      <input class="input" name="name" placeholder="Name" aria-label="Station name" autocomplete="off">
      <input class="input mono" name="url" placeholder="https://…" aria-label="Stream URL" inputmode="url" autocomplete="off" required>
      <button class="btn primary" type="submit">Add</button></form>
    <div class="muted small mu-note">${RA.catalog.length} built-in stations, each opened from this unit when the list was made. Free, public streams with no login. Internet radio plays on this unit only while you choose to. Saved stations are kept in ${esc(RA.file)}. Logos are fetched once by this unit and kept on it. The directory is radio-browser.info; its stations are community-listed and not checked here.</div>`;
  const q = $("#ra-q", el);
  q.oninput = () => { RA.q = q.value; raGrid(); };
  q.onkeydown = (e) => { if (e.key === "Enter") { e.preventDefault(); raDirSearch(); } };
  $("#ra-dgo", el).onclick = raDirSearch;
  const form = $("#ra-add", el);
  form.onsubmit = async (e) => {
    e.preventDefault();
    try {
      await post("/music/streams", { name: form.name.value, url: form.url.value });
      toast("Station added");
      form.reset();
      await raLoad(true);
      raChips();
      raGrid();
    } catch (er) { fail(er); }
  };
  raChips();
  raGrid();
  if (RA.dirLast) raDirPaint();
}

function raChips() {
  const el = $("#ra-chips");
  if (!el) return;
  el.innerHTML = raChipsHtml();
  $$("[data-f]", el).forEach((b) => b.onclick = () => { RA.filter = b.dataset.f; raChips(); raGrid(); });
  const a = $("[data-adfree]", el);
  if (a) a.onclick = () => { RA.adfree = !RA.adfree; raChips(); raGrid(); };
}

function raGrid() {
  const el = $("#ra-grid");
  if (!el) return;
  const list = raFiltered();
  const f = RA.filter;
  const title = f === "fav" ? "Favourites" : f === "mine" ? "My stations" : f === "all" ? "Stations" : (RA.groupName[f] || "Stations");
  el.innerHTML = `<h3 class="mu-h">${esc(title)} <span class="muted small">${list.length}</span></h3>` + (list.length
    ? `<div class="ra-grid">${list.map(raCardHtml).join("")}</div>`
    : `<div class="empty-state ra-empty">${f === "fav" ? "No favourites yet. Press ☆ on a station to keep it here." : f === "mine" ? "Nothing saved yet. Add a stream by URL below, or save a station from the directory search." : RA.q ? "No built-in station matches. Try “Search directory” for more." : "No stations."}</div>`);
  raBindCards(el);
  raHydrateLogos(el);
}

// ------------------------------------------------------------------ directory (radio-browser.info)
async function raDirSearch() {
  const q = RA.q.trim();
  const mode = $("#ra-dmode") ? $("#ra-dmode").value : "name";
  if (q.length < 2) { toast("Type at least two letters to search the directory"); return; }
  const btn = $("#ra-dgo");
  if (btn) { btn.disabled = true; btn.textContent = "Searching…"; }
  try {
    const r = await get(`/radio/search?${mode === "tag" ? "tag" : "q"}=${encodeURIComponent(q)}&limit=40`);
    RA.dir = (r.stations || []).map((s) => raCard(s, "directory"));
    RA.dirLast = { q, mode, error: "" };
  } catch (e) {
    RA.dir = [];
    RA.dirLast = { q, mode, error: String(e.message || e) };
  }
  if (btn) { btn.disabled = false; btn.textContent = "Search directory"; }
  raDirPaint(true);
}
function raDirPaint(scroll) {
  const el = $("#ra-dir");
  if (!el || !RA.dirLast) return;
  const d = RA.dirLast;
  el.innerHTML = `<h3 class="mu-h">Directory results for “${esc(d.q)}” <span class="muted small">${RA.dir.length} · radio-browser.info</span>
      <button type="button" class="btn ghost small" id="ra-dclear" style="margin-left:8px">Clear</button></h3>`
    + (d.error ? `<div class="empty-state ra-empty">${esc(d.error)}</div>`
      : RA.dir.length ? `<div class="muted small mu-note">Community-listed stations that answered the directory's last check. Press Play to try one, Save to keep it in My stations.</div><div class="ra-grid">${RA.dir.map(raCardHtml).join("")}</div>`
      : `<div class="empty-state ra-empty">No working stations found for that.</div>`);
  $("#ra-dclear", el).onclick = () => { RA.dir = []; RA.dirLast = null; el.innerHTML = ""; };
  raBindCards(el);
  raHydrateLogos(el);
  if (scroll) el.scrollIntoView({ behavior: "smooth", block: "start" });
}

// ------------------------------------------------------------------ data
async function raLoad(streamsOnly) {
  if (!RA.catalog.length && !streamsOnly) {
    try {
      const c = await (await fetch("/data/radio-stations.json")).json();
      RA.groups = c.groups || [];
      RA.groupName = Object.fromEntries(RA.groups.map((g) => [g.id, g.name]));
      RA.catalog = (c.stations || []).map((s) => raCard(s, "catalog"));
    } catch (e) { /* the saved stations still load */ }
  }
  const r = await get("/music/streams");
  RA.file = r.file || "streams.m3u";
  RA.mine = (r.streams || []).map((s) => raCard(s, "mine"));
}

function raBindCards(root) {
  $$("[data-play]", root).forEach((b) => b.onclick = (e) => { e.stopPropagation(); raPlay(b.dataset.play); });
  $$("[data-fav]", root).forEach((b) => b.onclick = (e) => {
    e.stopPropagation();
    raToggleFav(b.dataset.fav);
    raChips();
    if (RA.filter === "fav") raGrid(); else {
      const on = raIsFav(b.dataset.fav);
      b.setAttribute("aria-pressed", on);
      b.textContent = on ? "★" : "☆";
      b.setAttribute("aria-label", on ? "Remove from favourites" : "Add to favourites");
    }
  });
  $$("[data-tag]", root).forEach((b) => b.onclick = (e) => {
    e.stopPropagation();
    RA.q = b.dataset.tag;
    RA.filter = "all";
    const q = $("#ra-q");
    if (q) q.value = RA.q;
    raChips();
    raGrid();
    if (q) q.scrollIntoView({ block: "center" });
  });
  $$("[data-save]", root).forEach((b) => b.onclick = async (e) => {
    e.stopPropagation();
    const s = raFind(b.dataset.save);
    if (!s) return;
    try {
      await post("/music/streams", { name: s.name, url: s.url });
      toast(`Saved “${s.name}” to My stations`);
      await raLoad(true);
      raChips();
      raGrid();
      raDirPaint();
    } catch (er) { fail(er); }
  });
  $$("[data-srm]", root).forEach((b) => b.onclick = async (e) => {
    e.stopPropagation();
    const s = raFind(b.dataset.srm);
    const name = s ? s.name : "this station";
    if (!(await ask(`Remove “${name}”?`, "It is removed from the station list on this unit.", "Remove"))) return;
    try {
      await api("DELETE", `/music/streams/${b.dataset.srm}`);
      const id = String(b.dataset.srm);
      raSaveList(RA_FAV_KEY, raFavs().filter((x) => x !== id));
      raSaveList(RA_RECENT_KEY, raRecent().filter((x) => x.id !== id));
      toast("Station removed");
      await raLoad(true);
      raChips();
      raGrid();
      raDirPaint();
    } catch (er) { fail(er); }
  });
}

async function raPlay(key) {
  const s = raFind(key);
  if (!s) return;
  const on = raPlayingId() === s.key && raIsLive();
  if (on) { muCtl("stop"); return; }
  raRemember(s);
  await muPlay(s.kind === "mine" ? { kind: "stream", id: s.id } : { kind: "url", id: s.url, title: s.name }, false);
  raPaintNow();
}

function raMarkPlaying() {
  const id = raPlayingId();
  const live = raIsLive();
  $$(".ra .ra-card[data-k]").forEach((card) => {
    const on = card.dataset.k === id;
    card.classList.toggle("now", on);
    const b = $(".ra-play", card);
    if (!b) return;
    const txt = on && live ? "Stop" : "Play";
    if (b.textContent !== txt) {
      b.textContent = txt;
      b.classList.toggle("primary", txt === "Play");
      b.classList.toggle("ghost", txt === "Stop");
    }
  });
}

function raOnPush(d) {
  if (S.view !== "radio" || !$("#ra-now")) return;
  raPaintNow();
}

function raStartPoll() {
  clearInterval(RA.poll);
  raPollNow();
  let n = 0;
  RA.poll = setInterval(() => {
    if (S.view !== "radio" || !$("#ra-now")) { clearInterval(RA.poll); return; }
    const pushed = MU.pushAt && performance.now() - MU.pushAt < 7000;
    const due = pushed ? n % 10 === 0 : (n % 4 === 0 || document.visibilityState === "visible" && n % 2 === 0);
    ++n;
    if (due) raPollNow(); else raPaintNow();
  }, 500);
}

async function raPollNow() {
  try {
    const st = await get("/music/status");
    MU.st = st;
    MU.stAt = performance.now();
  } catch (e) { /* keep the last state */ }
  raPaintNow();
}

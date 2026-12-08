// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Trillium Console: Radio page. Stations, My stations (an ordered personal list kept on the unit),
// stream health, live ICY title, play/stop (no seek or queue). Playback is on the unit (MPD stream URLs) through the same
// output picker and volume as Music. Loaded after music.js; uses its helpers.
"use strict";

const RA = {
  poll: 0, volBound: false,
  catalog: [], groups: [], groupName: {}, cats: [], catName: {}, added: [], dir: [], dirLast: null,
  my: [], hidden: new Set(), played: {}, over: {}, health: {}, skew: 0, offlineDays: 3, bg: "off", migrated: true,
  file: "", filter: "all", cat: "", q: "", adfree: false, showHidden: false, sort: "default", shown: 48, offOpen: false,
  logoCache: new Map(), obs: null, moreObs: null, hl: 0, drag: "",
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
// The browser's old starred list: read once to move it into the unit's My stations list.
function raFavs() { return raLoadList(RA_FAV_KEY, []).map(String); }
function raRecent() { return raLoadList(RA_RECENT_KEY, []); }
function raRemember(s) {
  if (!s) return;
  const at = Date.now();
  const rec = { id: String(s.key), name: s.name, url: s.url, at };
  const rest = raRecent().filter((x) => x.id !== rec.id && x.url !== rec.url);
  raSaveList(RA_RECENT_KEY, [rec, ...rest].slice(0, RA_RECENT_MAX));
}


// ------------------------------------------------------------------ station sources
// Three kinds of card share one shape {key, name, url, place, tags, cats, desc, fmt, codec, br, ads, home, logo, kind}:
//   catalog   the built-in list (data/radio-stations.json); key = its id
//   added     streams you added by URL or from the directory (streams.m3u); key = "u:" + URL
//   directory results of a radio-browser.info search; key = "d:" + URL; not kept until you add it
// "My stations" is a separate, ordered list of keys kept on the unit (/radio/mine), so any kind
// of station can be in it. Remove only takes a key off that list.
function raCard(s, kind) {
  if (kind === "catalog") return { ...s, key: s.id, kind, tags: s.tags || [], cats: s.cats || [], baseUrl: s.url, baseCodec: s.codec, baseBr: s.br };
  if (kind === "added") return { key: "u:" + s.url, id: s.id, name: s.name, url: s.url, place: "", tags: [], cats: [], desc: "", fmt: "", codec: "", br: 0, ads: null, home: "", logo: "", kind, group: "added" };
  return { key: "d:" + s.url, name: s.name, url: s.url, place: s.place || "", tags: s.tags || [], cats: [], desc: "", fmt: "", codec: raCodec(s.codec), br: s.br || 0, ads: null, home: s.home || "", logo: s.logo || "", kind, group: "directory", cc: s.cc, votes: s.votes };
}
function raCodec(c) {
  const k = String(c || "").toLowerCase();
  return k.startsWith("aac") ? "AAC" : k === "mp3" || k === "mpeg" ? "MP3" : k.startsWith("ogg") ? "Ogg" : k === "flac" ? "FLAC" : k.toUpperCase();
}
function raAll() {
  return [...RA.catalog, ...RA.added, ...RA.dir];
}
function raFind(key) { return raAll().find((s) => s.key === String(key)); }
function raSameUrl(a, b) { return String(a).replace(/^https?:\/\//, "") === String(b).replace(/^https?:\/\//, ""); }
// The key the unit tracks health and play times under (not for directory results).
function raHKey(s) { return s && (s.kind === "catalog" || s.kind === "added") ? s.key : ""; }
function raIsMine(key) { return RA.my.includes(String(key)); }

// Time as the unit sees it (the unit's clock, not this browser's).
function raNow() { return Date.now() / 1000 + RA.skew; }
function raAgo(t) {
  const s = Math.max(0, raNow() - t);
  if (s < 90) return "just now";
  if (s < 5400) return `${Math.round(s / 60)} min ago`;
  if (s < 86400 * 1.5) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86400)} days ago`;
}
function raWhen(t) {
  const d = new Date(t * 1000);
  return (raNow() - t) < 6 * 86400
    ? d.toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" })
    : d.toLocaleDateString([], { month: "short", day: "numeric" });
}
function raHealth(s) { const k = raHKey(s); return k ? RA.health[k] || null : null; }
function raDown(s) { const h = raHealth(s); return !!(h && h.since); }
// How the background re-check (Settings > Radio: off, daily, weekly) is worded.
const raBgAgain = () => RA.bg === "off" ? "It is checked again when you play it." : `It is checked again in the background about once a ${RA.bg === "daily" ? "day" : "week"}, and when you play it.`;
const raBgEvery = () => RA.bg === "off" ? "" : ` in the background about once a ${RA.bg === "daily" ? "day" : "week"}`;
function raOffline(s) { const h = raHealth(s); return !!(h && h.since && raNow() - h.since >= RA.offlineDays * 86400); }
function raLangName(code) {
  try { return new Intl.DisplayNames(["en"], { type: "language" }).of(code) || code; } catch (e) { return code; }
}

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
  return (ref && all.find((s) => s.kind === "added" && String(s.id) === ref)) || (url && all.find((s) => raSameUrl(s.url, url))) || null;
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
    ${head("Radio", `<div class="mu-head-ctl">${outChip("ra-out-ind")}</div>`)}
    <div id="ra-now" class="ra-now card" role="region" aria-label="Now playing"></div>
    <div id="ra-body" class="mu-body"></div>
  </div>`;
  outChipBind($("#main"));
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
    </div>`;
    $("#ra-stop", el).onclick = () => {
      const pl = (MU.st && MU.st.player) || {};
      if (pl.state === "play" || pl.state === "pause") muCtl("stop");
    };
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
const RA_PAGE = 48;
function raHealthHtml(s) {
  if (s.kind === "directory") return "";
  if (s.blocked) return `<div class="ra-health bad" data-h="blocked" title="${esc(s.blocked)}. Listed anyway; press Play to try it."><span class="ra-dot" aria-hidden="true"></span>Blocked<span class="ra-h2"> · ${esc(s.blocked)}</span></div>`;
  const h = raHealth(s);
  // A real play on this unit that failed (after its latest good play) outranks the check.
  if (h && h.play_fail_at && h.play_fail_at > (h.play_ok_at || 0)) {
    return `<div class="ra-health bad" data-h="noplay" title="${esc(h.play_note || "It did not play")}. Press Play to try again; a play that works clears this."><span class="ra-dot" aria-hidden="true"></span>Won't play here<span class="ra-h2"> · tried ${esc(raAgo(h.play_fail_at))}</span></div>`;
  }
  if (!h || !h.checked) return `<div class="ra-health" data-h="new"><span class="ra-dot" aria-hidden="true"></span>Not checked yet</div>`;
  if (h.since) {
    const off = raOffline(s);
    return `<div class="ra-health bad" data-h="down" title="${esc(h.note || "No audio")}. ${raBgAgain()}"><span class="ra-dot" aria-hidden="true"></span>${off ? "Offline" : "Unreachable"} since ${esc(raWhen(h.since))}<span class="ra-h2"> · checked ${esc(raAgo(h.checked))}</span></div>`;
  }
  return `<div class="ra-health ok" data-h="ok" title="Opened from this unit and delivered audio"><span class="ra-dot" aria-hidden="true"></span>Checked ${esc(raAgo(h.checked))}</div>`;
}
function raReorderOn() {
  return RA.filter === "mine" && RA.sort === "default" && !RA.q.trim() && !RA.cat && !RA.adfree;
}
function raCardHtml(s, pos) {
  const mine = raIsMine(s.key);
  const now = raPlayingId() === s.key;
  const live = now && raIsLive();
  const fmt = [s.codec, s.br ? `${s.br} kbps` : ""].filter(Boolean).join(" ");
  const ads = RA_ADS[s.ads];
  const hidden = s.kind === "catalog" && RA.hidden.has(s.key);
  const tagRank = (t) => ["left", "right", "official", "unofficial", "seasonal"].includes(t) ? 0 : 1;
  const tags = (s.tags || []).slice().sort((x, y) => tagRank(x) - tagRank(y)).slice(0, 5).map((t) => `<button type="button" class="ra-tag" data-act="tag" data-v="${esc(t)}" title="Find more ${esc(t)}">${esc(t)}</button>`).join("");
  const lang = s.lang && s.lang !== "en" ? raLangName(s.lang) : "";
  const sub = [s.place, lang, s.kind === "added" ? "Added by you" : ""].filter(Boolean).join(" · ");
  const reorder = raReorderOn() && pos != null;
  const k = esc(s.key);
  const star = s.kind === "directory"
    ? `<button type="button" class="btn ghost" data-act="save" data-k="${k}" title="Keep this stream on this unit and put it in My stations">Add to My stations</button>`
    : `<button type="button" class="btn ghost ra-star${RA.filter === "mine" && mine ? " rm" : ""}" data-act="star" data-k="${k}" aria-pressed="${mine}" title="${mine ? (RA.filter === "mine" ? "Take it off this list. The station itself is kept." : "In My stations. Press to take it off the list.") : "Put it in My stations"}">${RA.filter === "mine" && mine ? "Remove from list" : mine ? "★ In My stations" : "☆ My stations"}</button>`;
  const extra = [];
  if (reorder) extra.push(`<button type="button" class="btn ghost small ra-mv" data-act="up" data-k="${k}" aria-label="Move ${esc(s.name)} up" title="Move earlier in My stations">↑</button><button type="button" class="btn ghost small ra-mv" data-act="down" data-k="${k}" aria-label="Move ${esc(s.name)} down" title="Move later in My stations">↓</button>`);
  if (s.kind !== "directory" && (raDown(s) || s.replaced)) extra.push(`<button type="button" class="btn ghost small" data-act="find" data-k="${k}" title="Search the directory for a working address for this station">Find new stream</button>`);
  if (s.kind === "catalog" && hidden) extra.push(`<button type="button" class="btn ghost small" data-act="unhide" data-k="${k}">Unhide</button>`);
  else if (s.kind === "catalog" && !mine) extra.push(`<button type="button" class="btn ghost small" data-act="hide" data-k="${k}" title="Hide this built-in station from the lists (Show hidden brings it back)">Hide</button>`);
  if (s.kind === "added") extra.push(`<button type="button" class="btn ghost small ra-del" data-act="del" data-k="${k}" aria-label="Delete ${esc(s.name)}" title="Delete this stream you added, from this unit">Delete…</button>`);
  const catNames = (s.cats || []).map((c) => RA.catName[c] || c);
  return `<article class="ra-card${now ? " now" : ""}${hidden ? " is-hidden" : ""}${raDown(s) ? " is-down" : ""}${reorder ? " can-drag" : ""}" data-k="${k}" ${reorder ? 'draggable="true"' : ""}>
    <div class="ra-top">
      <div class="mu-art ra-logo" ${s.logo ? `data-logo="${esc(s.logo)}"` : ""} aria-hidden="true"><span>${esc(raInitials(s.name))}</span></div>
      <div class="ra-id"><h4 class="ra-name" title="${esc(s.name)}">${esc(s.name)}</h4>${sub ? `<div class="ra-place" title="${esc(sub)}">${esc(sub)}</div>` : ""}</div>
      ${reorder ? `<span class="ra-handle" aria-hidden="true" title="Drag to reorder">⋮⋮</span>` : ""}
    </div>
    ${s.desc ? `<p class="ra-desc" title="Press to read it all">${esc(s.desc)}</p>` : (s.kind === "added" ? `<p class="ra-desc ra-url mono">${esc(s.url)}</p>` : "")}
    ${s.fmt && s.kind === "catalog" ? `<div class="ra-fmt"><span class="muted">Format</span> ${esc(s.fmt)}</div>` : ""}
    ${s.source ? `<div class="ra-source">${esc(s.source)}</div>` : ""}
    ${catNames.length || tags ? `<div class="ra-tags">${catNames.map((n, i) => `<button type="button" class="ra-tag ra-cat" data-act="cat" data-v="${esc(s.cats[i])}" title="Show ${esc(n)}">${esc(n)}</button>`).join("")}${tags}</div>` : ""}
    <div class="ra-meta">
      ${fmt ? `<span class="badge mono" title="Stream format">${esc(fmt)}</span>` : ""}
      ${ads ? `<span class="badge ${s.ads === "none" ? "ok" : "info"}" title="${esc(ads[1])}">${esc(ads[0])}</span>` : ""}
      ${s.replaced ? `<span class="badge info" title="You picked another stream address for this station">Your stream</span>` : ""}
    </div>
    ${raHealthHtml(s)}
    <div class="ra-act">
      <button type="button" class="btn ${live ? "ghost" : "primary"} ra-play" data-act="play" data-k="${k}" aria-label="${live ? "Stop" : "Play"} ${esc(s.name)}">${live ? "Stop" : "Play"}</button>
      ${star}
      ${s.home && webLinksOn() ? `<a class="btn ghost ra-home" href="${esc(s.home)}" target="_blank" rel="noopener noreferrer" title="Open the station's website" aria-label="Website for ${esc(s.name)}">Website ↗</a>` : ""}
    </div>
    ${extra.length ? `<div class="ra-act ra-sub">${extra.join("")}</div>` : ""}
  </article>`;
}

// ------------------------------------------------------------------ filters
const RA_QUICK = [["all", "All"], ["mine", "My stations"], ["added", "Added by you"]];
const RA_SORTS = [["default", "Featured"], ["name", "Name"], ["genre", "Genre"], ["recent", "Recently played"]];
function raMatches(s, q) {
  if (!q) return true;
  if (!s._h) s._h = [s.name, s.place, s.desc, s.fmt, s.source, s.lang ? raLangName(s.lang) : "", (s.tags || []).join(" "), (s.cats || []).map((c) => RA.catName[c] || c).join(" "), RA.groupName[s.group] || "", s.codec].join(" ").toLowerCase();
  return q.toLowerCase().split(/\s+/).filter(Boolean).every((w) => s._h.includes(w));
}
function raPlayedAt(s) {
  const t = RA.played[s.key] || 0;
  const r = raRecent().find((x) => x.id === s.key);
  return Math.max(t, r ? r.at / 1000 : 0);
}
function raSortList(list) {
  const f = RA.filter;
  let l = list.slice();
  if (RA.sort === "name") l.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  else if (RA.sort === "genre") l.sort((a, b) => (RA.groupName[a.group] || "~").localeCompare(RA.groupName[b.group] || "~") || a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  else if (RA.sort === "recent") l.sort((a, b) => raPlayedAt(b) - raPlayedAt(a));
  // Stations that are not answering sink to the end of the list. In My stations, "My order" is
  // exactly the order you set (the card still says it is unreachable).
  if (f === "mine" && RA.sort === "default") return l;
  return [...l.filter((s) => !raDown(s)), ...l.filter(raDown)];
}
function raView() {
  const f = RA.filter, q = RA.q.trim();
  let list = f === "mine" ? RA.my.map(raFind).filter(Boolean) : f === "added" ? RA.added.slice() : [...RA.catalog, ...RA.added];
  if (f === "offline") list = list.filter(raOffline);
    if (f !== "mine" && f !== "added") list = list.filter((s) => RA.showHidden || !RA.hidden.has(s.key));
  if (RA.cat) list = list.filter((s) => (s.cats || []).includes(RA.cat));
  if (RA.adfree) list = list.filter((s) => s.ads === "none");
  list = list.filter((s) => raMatches(s, q));
  const off = f === "offline" ? [] : list.filter(raOffline);
  const main = f === "offline" ? list : list.filter((s) => !raOffline(s));
  return { main: raSortList(main), off: raSortList(off) };
}
function raVisible(s) { return !RA.hidden.has(s.key); }
function raChipsHtml() {
  const offN = [...RA.catalog, ...RA.added].filter(raOffline).length;
  const n = (id) => id === "mine" ? RA.my.map(raFind).filter(Boolean).length : id === "added" ? RA.added.length : RA.catalog.filter(raVisible).length + RA.added.length;
  // "All" is lit only when no view and no genre are chosen.
  const isOn = (id) => id === "all" ? RA.filter === "all" && !RA.cat : RA.filter === id;
  return RA_QUICK.map(([id, name]) => `<button type="button" class="ra-chip${isOn(id) ? " on" : ""}" data-f="${id}" aria-pressed="${isOn(id)}">${esc(name)}<span class="ra-n">${n(id)}</span></button>`).join("")
    + (offN || RA.filter === "offline" ? `<button type="button" class="ra-chip${RA.filter === "offline" ? " on" : ""}" data-f="offline" aria-pressed="${RA.filter === "offline"}" title="Not answering for ${RA.offlineDays} days or more">Offline<span class="ra-n">${offN}</span></button>` : "");
}
function raCatsHtml() {
  const cnt = {};
  RA.catalog.filter(raVisible).forEach((s) => (s.cats || []).forEach((c) => { cnt[c] = (cnt[c] || 0) + 1; }));
  // One genre row, from the category tags, so each name appears once with one count.
  return `<span class="ra-lbl">Genre</span>` + RA.cats.filter((c) => cnt[c.id]).map((c) => `<button type="button" class="ra-chip ra-chip-s${RA.cat === c.id ? " on" : ""}" data-c="${esc(c.id)}" aria-pressed="${RA.cat === c.id}">${esc(c.name)}<span class="ra-n">${cnt[c.id]}</span></button>`).join("");
}
function raToolsExtraHtml() {
  const opts = RA_SORTS.map(([id, name]) => `<option value="${id}"${RA.sort === id ? " selected" : ""}>${esc(id === "default" && RA.filter === "mine" ? "My order" : name)}</option>`).join("");
  return `<label class="ra-sort">Sort <select id="ra-sort" aria-label="Sort stations">${opts}</select></label>
    <button type="button" class="ra-chip${RA.adfree ? " on" : ""}" data-adfree="1" aria-pressed="${RA.adfree}" title="Only stations with no advertising at all">No ads</button>
    ${RA.hidden.size ? `<button type="button" class="ra-chip${RA.showHidden ? " on" : ""}" data-showhidden="1" aria-pressed="${RA.showHidden}" title="Hidden built-in stations">Show hidden<span class="ra-n">${RA.hidden.size}</span></button>` : ""}`;
}

async function raBody() {
  const el = $("#ra-body");
  if (!el) return;
  try { await raLoad(); } catch (e) { el.innerHTML = `<div class="empty-state">${esc(e.message || e)}</div>`; return; }
  if (!$("#ra-body")) return;
  const net = (S.sys && S.sys.network) || {};
  const dirOff = net.offline ? "Offline mode is on (Settings, Internet use)" : net.radio_directory === false ? "The station directory is off (Settings, Internet use)" : "";
  el.innerHTML = `
    ${net.offline ? `<div class="risk caution ra-offline"><b>!</b> Offline mode is on. A station is opened only when you press Play, and may not play without the internet. Logos already on this unit still show; the directory is off.</div>` : ""}
    <div class="ra-tools">
      <input class="input ra-search" id="ra-q" type="search" placeholder="Search stations by name, place, genre or language" aria-label="Search stations" autocomplete="off" value="${esc(RA.q)}">
      <div class="ra-dsearch">
        <select id="ra-dmode" aria-label="Search the directory by"><option value="name">name</option><option value="tag">genre</option></select>
        <button type="button" class="btn ghost" id="ra-dgo" ${dirOff ? "disabled" : ""} title="${dirOff ? esc(dirOff) : "Search the public radio-browser.info directory for more stations"}">Search directory</button>
      </div>
    </div>
    <div class="ra-chips" id="ra-chips" role="group" aria-label="Views"></div>
    <div class="ra-chips ra-cats" id="ra-cats" role="group" aria-label="Genre filters"></div>
    <button type="button" class="ra-chip ra-chip-s ra-tagmore" id="ra-tagmore" hidden aria-expanded="false"></button>
    <div class="ra-tools ra-tools2" id="ra-tools2"></div>
    <div id="ra-grid"></div>
    <div id="ra-dir"></div>
    <form class="mu-add" id="ra-add"><h3 class="mu-h">Add a station by URL</h3>
      <input class="input" name="name" placeholder="Name" aria-label="Station name" autocomplete="off">
      <input class="input mono" name="url" placeholder="https://…" aria-label="Stream URL" inputmode="url" autocomplete="off" required>
      <button class="btn primary" type="submit">Add</button></form>
    <div class="muted small mu-note">${RA.catalog.length} built-in stations: free, public streams with no login. Every station is opened from this unit (a few seconds of audio) when it is first added and again just before you press Play${RA.bg === "off" ? "" : `, and${raBgEvery()} (one station at a time, spread out; change this in Settings, Radio)`}, so the cards show whether it still works. A station that has not answered for ${RA.offlineDays} days moves to Offline; it stays listed and is checked again. Internet radio plays on this unit only while you choose to. Streams you add are kept in ${esc(RA.file)}, and your list in My stations is kept on this unit. Logos are fetched once by this unit and kept on its data drive. The directory is radio-browser.info; its stations are community-listed and not checked here.</div>`;
  const q = $("#ra-q", el);
  q.oninput = () => { RA.q = q.value; raGrid(true); };
  q.onkeydown = (e) => { if (e.key === "Enter") { e.preventDefault(); raDirSearch(); } };
  $("#ra-dgo", el).onclick = raDirSearch;
  const form = $("#ra-add", el);
  form.onsubmit = async (e) => {
    e.preventDefault();
    try {
      const url = form.url.value.trim();
      await post("/music/streams", { name: form.name.value, url });
      await raLoadAdded();
      await raStar("u:" + url, true);
      toast("Station added to My stations");
      form.reset();
      raChips();
      raGrid(true);
    } catch (er) { fail(er); }
  };
  el.onclick = raClick;
  el.onchange = (e) => { if (e.target.id === "ra-sort") { RA.sort = e.target.value; raGrid(true); } };
  raDragBind(el);
  raChips();
  raGrid(true);
  if (RA.dirLast) raDirPaint();
  raHealthTimer();
}

// The Genre row shows two lines; a toggle reveals the rest, so every genre is reachable at any width.
// It stays open while a genre is chosen so the lit chip is never hidden.
function raTagsFit() {
  const c = $("#ra-cats"), b = $("#ra-tagmore");
  if (!c || !b) return;
  const forced = !!RA.cat, want = !!RA.tagsOpen || forced;
  c.classList.remove("open");
  const clipped = c.scrollHeight > c.clientHeight + 2;
  c.classList.toggle("open", want);
  b.hidden = forced || !clipped;
  b.textContent = want ? "Fewer genres" : "More genres";
  b.setAttribute("aria-expanded", String(want));
}
let raFitTimer = 0;
window.addEventListener("resize", () => { clearTimeout(raFitTimer); raFitTimer = setTimeout(raTagsFit, 120); });
function raChips() {
  const el = $("#ra-chips");
  if (!el) return;
  el.innerHTML = raChipsHtml();
  const c = $("#ra-cats");
  if (c) { c.innerHTML = raCatsHtml(); raTagsFit(); }
  const t = $("#ra-tools2");
  if (t) t.innerHTML = raToolsExtraHtml();
}

function raSectionNote() {
  const f = RA.filter;
  if (f === "mine") return `<p class="muted small ra-help">Your own list, in your own order. Press ☆ on any station (built-in, from the directory, or one you added) to put it here. “Remove from list” only takes it off this list; the station is kept. Choose Sort → My order, then drag a card or use ↑ ↓ to rearrange.</p>`;
  if (f === "added") return `<p class="muted small ra-help">Streams you added by URL or from a directory search. They are new stations on this unit, so you can delete them here; deleting does not touch anything else.</p>`;
  if (f === "offline") return `<p class="muted small ra-help">Stations that have not delivered audio from this unit for ${RA.offlineDays} days or more. They stay listed and are checked again${raBgEvery()}, and when you play them; one that answers moves back by itself. “Find new stream” looks for another address for the same station.</p>`;
  return "";
}
function raGrid(reset) {
  const el = $("#ra-grid");
  if (!el) return;
  if (reset) RA.shown = RA.filter === "mine" ? 1e9 : RA_PAGE;
  const { main, off } = raView();
  const f = RA.filter;
  const title = f === "mine" ? "My stations" : f === "added" ? "Added by you" : f === "offline" ? "Offline" : RA.cat ? (RA.catName[RA.cat] || "Stations") : "Stations";
  const shown = main.slice(0, RA.shown);
  const left = main.length - shown.length;
  const empty = f === "mine" && !RA.q ? "Nothing here yet. Press ☆ on any station to keep it in My stations, in the order you like."
    : f === "added" ? "Nothing added yet. Add a stream by URL below, or add a station from the directory search."
    : f === "offline" ? "Nothing is offline. Every station has answered within the last 3 days."
    : RA.q || RA.cat ? "No built-in station matches. Try “Search directory” for more." : "No stations.";
  const pos = (s, i) => (raReorderOn() ? i : null);
  el.innerHTML = `<h3 class="mu-h">${esc(title)} <span class="muted small">${main.length}</span></h3>${raSectionNote()}`
    + (main.length ? `<div class="ra-grid" id="ra-cards">${shown.map((s, i) => raCardHtml(s, pos(s, i))).join("")}</div>` : `<div class="empty-state ra-empty">${esc(empty)}</div>`)
    + (left > 0 ? `<div class="ra-more"><button type="button" class="btn ghost" data-act="more" id="ra-more">Show ${Math.min(left, RA_PAGE)} more <span class="muted">(${left} left)</span></button></div>` : "")
    + (off.length ? `<details class="ra-offline" id="ra-offline"${RA.offOpen ? " open" : ""}><summary><h3 class="mu-h">Offline <span class="muted small">${off.length}</span></h3></summary>
        <p class="muted small ra-help">Not answering from this unit for ${RA.offlineDays} days or more. Still listed, ${RA.bg === "off" ? "checked again when you play it" : `still checked${raBgEvery()} and when you play it`}.</p>
        <div class="ra-grid">${off.map((s) => raCardHtml(s, null)).join("")}</div></details>` : "");
  const od = $("#ra-offline", el);
  if (od) od.ontoggle = () => { RA.offOpen = od.open; };
  raHydrateLogos(el);
  raMoreWatch();
  raMarkPlaying();
}
// More cards load as the end of the list scrolls into view (and by button).
function raMoreWatch() {
  const b = $("#ra-more");
  if (!b) return;
  if (RA.moreObs) RA.moreObs.disconnect();
  RA.moreObs = new IntersectionObserver((e) => { if (e.some((x) => x.isIntersecting)) { RA.moreObs.disconnect(); raShowMore(); } }, { rootMargin: "400px" });
  RA.moreObs.observe(b);
}
function raShowMore() {
  RA.shown += RA_PAGE;
  const { main } = raView();
  const grid = $("#ra-cards");
  if (!grid) { raGrid(); return; }
  const from = grid.children.length;
  grid.insertAdjacentHTML("beforeend", main.slice(from, RA.shown).map((s) => raCardHtml(s, null)).join(""));
  const left = main.length - Math.min(main.length, RA.shown);
  const b = $("#ra-more");
  if (b) {
    if (left > 0) { b.innerHTML = `Show ${Math.min(left, RA_PAGE)} more <span class="muted">(${left} left)</span>`; raMoreWatch(); } else b.parentElement.remove();
  }
  raHydrateLogos(grid);
  raMarkPlaying();
}

// ------------------------------------------------------------------ actions
async function raClick(e) {
  const dsc = e.target.closest(".ra-desc");
  if (dsc) { dsc.classList.toggle("open"); return; }
  const t = e.target.closest("[data-act],[data-f],[data-c],[data-adfree],[data-showhidden],#ra-tagmore");
  if (!t) return;
  if (t.dataset.f) {
    const f = t.dataset.f;
    // Views only (All, My stations, Added, Offline). All also clears the genre; clicking a lit view turns it off, which is All again.
    if (f === "all") { RA.filter = "all"; RA.cat = ""; } else RA.filter = RA.filter === f ? "all" : f;
    raChips(); raGrid(true); return;
  }
  if (t.dataset.c) { RA.cat = RA.cat === t.dataset.c ? "" : t.dataset.c; raChips(); raGrid(true); return; }
  if (t.id === "ra-tagmore") { RA.tagsOpen = !RA.tagsOpen; raTagsFit(); return; }
  if (t.dataset.adfree) { RA.adfree = !RA.adfree; raChips(); raGrid(true); return; }
  if (t.dataset.showhidden) { RA.showHidden = !RA.showHidden; raChips(); raGrid(true); return; }
  const k = t.dataset.k, act = t.dataset.act;
  try {
    if (act === "play") await raPlay(k);
    else if (act === "star") { await (raIsMine(k) ? raUnstar(k) : raStar(k)); }
    else if (act === "save") await raSaveDir(k);
    else if (act === "up" || act === "down") await raMove(k, act === "up" ? -1 : 1);
    else if (act === "hide" || act === "unhide") await raHide(k, act === "hide");
    else if (act === "del") await raDelete(k);
    else if (act === "find") raFindDialog(k);
    else if (act === "more") raShowMore();
    else if (act === "tag") { RA.q = t.dataset.v; RA.filter = "all"; const q = $("#ra-q"); if (q) q.value = RA.q; raChips(); raGrid(true); if (q) q.scrollIntoView({ block: "center" }); }
    else if (act === "cat") { RA.cat = t.dataset.v; raChips(); raGrid(true); }
  } catch (er) { fail(er); }
}
async function raStar(key, quiet) {
  if (!raIsMine(key)) {
    RA.my = [...RA.my, key];
    try { await post("/radio/mine", { add: [key] }); } catch (e) { await raLoadState(); throw e; }
  }
  if (!quiet) { raChips(); raGrid(); const s = raFind(key); toast(`“${s ? s.name : "Station"}” is in My stations`); }
}
async function raUnstar(key) {
  const s = raFind(key);
  RA.my = RA.my.filter((x) => x !== key);
  try { await post("/radio/mine", { remove: [key] }); } catch (e) { await raLoadState(); throw e; }
  raChips(); raGrid();
  toast(`Removed “${s ? s.name : "station"}” from My stations. The station itself is kept${s && s.kind === "added" ? " under Added by you" : ""}.`);
}
async function raMove(key, dir) {
  const online = RA.my.filter((k) => { const s = raFind(k); return s && !raOffline(s); });
  const i = online.indexOf(key), j = i + dir;
  if (i < 0 || j < 0 || j >= online.length) return;
  const a = RA.my.indexOf(key), b = RA.my.indexOf(online[j]);
  const next = RA.my.slice();
  next.splice(a, 1);
  next.splice(b, 0, key);
  await raSetOrder(next);
}
async function raSetOrder(next) {
  RA.my = next;
  raGrid();
  try { await put("/radio/mine", { keys: next }); } catch (e) { await raLoadState(); raGrid(); throw e; }
}
async function raHide(key, on) {
  if (on) RA.hidden.add(key); else RA.hidden.delete(key);
  try { await put("/radio/hidden", { ids: [...RA.hidden] }); } catch (e) { await raLoadState(); throw e; }
  raChips(); raGrid(true);
  const s = raFind(key);
  toast(on ? `Hid “${s ? s.name : "station"}”. “Show hidden” (next to Sort) brings it back.` : `“${s ? s.name : "Station"}” is back in the lists`);
}
async function raDelete(key) {
  const s = raFind(key);
  if (!s) return;
  if (!(await ask(`Delete “${s.name}”?`, "This deletes the stream you added from this unit, and takes it off My stations. It cannot be undone, but you can add the same address again.", "Delete"))) return;
  await api("DELETE", `/music/streams/${s.id}`);
  RA.my = RA.my.filter((x) => x !== key);
  try { await post("/radio/mine", { remove: [key] }); } catch (e) { /* the list is reconciled on the next load */ }
  raSaveList(RA_RECENT_KEY, raRecent().filter((x) => x.id !== key));
  await raLoadAdded();
  raChips(); raGrid();
  toast("Station deleted");
}
async function raSaveDir(key) {
  const s = raFind(key);
  if (!s) return;
  await post("/music/streams", { name: s.name, url: s.url });
  await raLoadAdded();
  await raStar("u:" + s.url, true);
  toast(`Added “${s.name}” to My stations`);
  raChips(); raGrid(); raDirPaint();
}

// Drag a card onto another to move it (My stations, Sort → My order). ↑ ↓ do the same without a pointer.
function raDragBind(root) {
  root.addEventListener("dragstart", (e) => {
    const c = e.target.closest && e.target.closest(".ra-card.can-drag");
    if (!c) return;
    RA.drag = c.dataset.k;
    e.dataTransfer.effectAllowed = "move";
    try { e.dataTransfer.setData("text/plain", RA.drag); } catch (er) { /* ignore */ }
    c.classList.add("dragging");
  });
  root.addEventListener("dragover", (e) => {
    const c = e.target.closest && e.target.closest(".ra-card.can-drag");
    if (!c || !RA.drag) return;
    e.preventDefault();
    $$(".ra-card.drop", root).forEach((x) => x !== c && x.classList.remove("drop"));
    if (c.dataset.k !== RA.drag) c.classList.add("drop");
  });
  root.addEventListener("drop", async (e) => {
    const c = e.target.closest && e.target.closest(".ra-card.can-drag");
    if (!c || !RA.drag) return;
    e.preventDefault();
    const from = RA.drag, to = c.dataset.k;
    RA.drag = "";
    if (from === to) { raGrid(); return; }
    const next = RA.my.filter((k) => k !== from);
    const at = next.indexOf(to);
    const before = RA.my.indexOf(from) > RA.my.indexOf(to);
    next.splice(before ? at : at + 1, 0, from);
    try { await raSetOrder(next); } catch (er) { fail(er); }
  });
  root.addEventListener("dragend", () => { RA.drag = ""; $$(".ra-card.dragging,.ra-card.drop", root).forEach((x) => x.classList.remove("dragging", "drop")); });
}

// ------------------------------------------------------------------ health on the page
function raHealthTimer() {
  clearInterval(RA.hl);
  RA.hl = setInterval(async () => {
    if (S.view !== "radio" || !$("#ra-grid")) { clearInterval(RA.hl); return; }
    const before = JSON.stringify([...RA.catalog, ...RA.added].filter(raOffline).map((s) => s.key));
    try { await raLoadState(true); } catch (e) { return; }
    const after = JSON.stringify([...RA.catalog, ...RA.added].filter(raOffline).map((s) => s.key));
    if (before !== after) { raChips(); raGrid(); } else raHealthPaint();
  }, 120000);
}
function raHealthPaint() {
  $$("#ra-grid .ra-card[data-k]").forEach((card) => {
    const s = raFind(card.dataset.k);
    if (!s || s.kind === "directory") return;
    const h = $(".ra-health", card);
    if (!h) return;
    const tmp = document.createElement("div");
    tmp.innerHTML = raHealthHtml(s);
    if (tmp.firstElementChild) h.replaceWith(tmp.firstElementChild);
    card.classList.toggle("is-down", raDown(s));
  });
}

// ------------------------------------------------------------------ Find new stream
function raFindDialog(key) {
  const s = raFind(key);
  if (!s) return;
  const d = document.createElement("dialog");
  d.className = "dlg ra-find";
  const h = raHealth(s);
  const status = h && h.since ? `It has not answered from this unit since ${raWhen(h.since)}.` : "It answers from this unit now.";
  d.innerHTML = `<h3>Find a new stream</h3>
    <div class="dlg-body"><p>${esc(s.name)}: ${esc(status)} Search the public directory (radio-browser.info) for another address. Each stream you pick is tested from this unit before it replaces the old one.</p></div>
    <form class="ra-fq" id="ra-fqf"><input class="input" id="ra-fq" value="${esc(s.name)}" aria-label="Station name to search for" autocomplete="off"><button class="btn primary" type="submit">Search</button></form>
    <div class="ra-fres" id="ra-fres" aria-live="polite"></div>
    <div class="row" style="justify-content:flex-end;margin-top:14px">${s.replaced ? `<button class="btn ghost" type="button" data-x="reset">Use the built-in stream again</button>` : ""}<button class="btn ghost" type="button" data-x="close">Close</button></div>`;
  document.body.appendChild(d);
  const done = () => { d.close(); d.remove(); };
  $('[data-x="close"]', d).onclick = done;
  d.addEventListener("cancel", () => { d.remove(); });
  const rs = $('[data-x="reset"]', d);
  if (rs) rs.onclick = async () => {
    try {
      await put("/radio/override", { key: s.key, url: "" });
      await raLoadState(); raApplyOver(); done(); raChips(); raGrid(); toast(`“${s.name}” uses its built-in stream again`);
    } catch (er) { fail(er); }
  };
  const run = async () => {
    const q = $("#ra-fq", d).value.trim();
    const box = $("#ra-fres", d);
    if (q.length < 2) return;
    box.innerHTML = `<div class="muted small">Searching…</div>`;
    let list = [];
    try { list = (await get(`/radio/search?q=${encodeURIComponent(q)}&limit=30`)).stations || []; } catch (er) { box.innerHTML = `<div class="muted small">${esc(er.message || er)}</div>`; return; }
    list = list.filter((x) => !raSameUrl(x.url, s.url));
    box.innerHTML = list.length ? list.map((x, i) => `<div class="ra-fr" role="listitem"><div class="ra-fr-t"><b>${esc(x.name)}</b><span class="muted small">${esc([x.place, raCodec(x.codec), x.br ? x.br + " kbps" : ""].filter(Boolean).join(" · "))}</span></div><button type="button" class="btn ghost small" data-use="${i}">Use this stream</button></div>`).join("")
      : `<div class="muted small">No other working stream found for that name. Try a shorter name.</div>`;
    $$("[data-use]", box).forEach((b) => b.onclick = async () => {
      const x = list[+b.dataset.use];
      b.disabled = true; b.textContent = "Testing…";
      try {
        const r = await post("/radio/check", { url: x.url });
        if (!r.ok) { toast(`That stream did not deliver audio from this unit (${r.note || "no answer"})`, true); b.disabled = false; b.textContent = "Use this stream"; return; }
        if (s.kind === "catalog") {
          await put("/radio/override", { key: s.key, url: x.url, codec: raCodec(x.codec), br: x.br || 0 });
        } else {
          await post("/music/streams", { name: s.name, url: x.url });
          const next = RA.my.slice();
          const i = next.indexOf(s.key);
          const nk = "u:" + x.url;
          if (i >= 0) { next.splice(i, 1, nk); await put("/radio/mine", { keys: next }); }
          await api("DELETE", `/music/streams/${s.id}`);
          await raLoadAdded();
        }
        await raLoadState(); raApplyOver(); done(); raChips(); raGrid();
        toast(`“${s.name}” now uses the new stream`);
      } catch (er) { fail(er); b.disabled = false; b.textContent = "Use this stream"; }
    });
  };
  $("#ra-fqf", d).onsubmit = (e) => { e.preventDefault(); run(); };
  d.showModal();
  run();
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
      : RA.dir.length ? `<div class="muted small mu-note">Community-listed stations that answered the directory's last check. Press Play to try one, or Add to My stations to keep it.</div><div class="ra-grid">${RA.dir.map((s) => raCardHtml(s, null)).join("")}</div>`
      : `<div class="empty-state ra-empty">No working stations found for that.</div>`);
  $("#ra-dclear", el).onclick = () => { RA.dir = []; RA.dirLast = null; el.innerHTML = ""; };
  raHydrateLogos(el);
  raMarkPlaying();
  if (scroll) el.scrollIntoView({ behavior: "smooth", block: "start" });
}

// ------------------------------------------------------------------ data
async function raLoadState() {
  const st = await get("/radio/state");
  RA.my = st.mine || [];
  RA.hidden = new Set(st.hidden || []);
  RA.played = st.played || {};
  RA.over = st.overrides || {};
  RA.health = st.health || {};
  RA.skew = (st.now || 0) - Date.now() / 1000;
  RA.offlineDays = st.offline_days || 3;
  RA.bg = ["off", "daily", "weekly"].includes(st.background_check) ? st.background_check : "off";
  RA.migrated = !!st.migrated;
}
// A replacement stream picked with "Find new stream" is applied over the built-in address.
function raApplyOver() {
  RA.catalog.forEach((s) => {
    const o = RA.over[s.key];
    s.replaced = !!o;
    s.url = o ? o.url : s.baseUrl;
    s.codec = o && o.codec ? o.codec : s.baseCodec;
    s.br = o && o.br ? o.br : s.baseBr;
  });
}
async function raLoadAdded() {
  const r = await get("/music/streams");
  RA.file = r.file || "streams.m3u";
  RA.added = (r.streams || []).map((s) => raCard(s, "added"));
}
async function raLoad(addedOnly) {
  if (!RA.catalog.length && !addedOnly) {
    try {
      const c = await (await fetch("/data/radio-stations.json")).json();
      RA.groups = c.groups || [];
      RA.groupName = Object.fromEntries(RA.groups.map((g) => [g.id, g.name]));
      RA.groupName.added = "Added by you";
      RA.cats = c.cats || [];
      RA.catName = Object.fromEntries(RA.cats.map((g) => [g.id, g.name]));
      RA.catalog = (c.stations || []).map((s) => raCard(s, "catalog"));
    } catch (e) { /* the added stations still load */ }
  }
  await raLoadAdded();
  await raLoadState();
  // First visit with the new list: the browser's old stars and every stream added before become My stations.
  if (!RA.migrated) {
    const favs = raFavs().map((k) => (RA.catalog.some((s) => s.key === k) ? k : (RA.added.find((a) => String(a.id) === k) || {}).key)).filter(Boolean);
    try {
      await post("/radio/migrate", { favs: [...favs, ...RA.added.map((a) => a.key)] });
      await raLoadState();
    } catch (e) { /* tried again on the next visit */ }
  }
  raApplyOver();
}

async function raPlay(key) {
  const s = raFind(key);
  if (!s) return;
  const on = raPlayingId() === s.key && raIsLive();
  if (on) { muCtl("stop"); return; }
  raRemember(s);
  // A short probe from the unit first, so a dead stream says so instead of hanging on "Play".
  const btns = $$(`.ra-card[data-k="${CSS.escape(s.key)}"] .ra-play`);
  btns.forEach((b) => { b.disabled = true; b.textContent = "Checking…"; });
  const hk = raHKey(s);
  try {
    const r = await post("/radio/check", hk ? { url: s.url, key: hk } : { url: s.url });
    if (hk) {
      const h = RA.health[hk] || { checked: 0, ok: false, ok_at: 0, fail_at: 0, since: 0, fails: 0, note: "" };
      RA.health[hk] = { ...h, checked: r.checked, ok: r.ok, note: r.note || "", since: r.ok ? 0 : (h.since || r.checked), ok_at: r.ok ? r.checked : h.ok_at };
      raHealthPaint();
    }
    if (!r.ok) toast(`“${s.name}” is not answering from this unit right now (${r.note || "no audio"}). Trying anyway.`, true);
  } catch (e) { /* the check itself failed: just play */ }
  btns.forEach((b) => { b.disabled = false; });
  await muPlay(s.kind === "added" ? { kind: "stream", id: s.id } : { kind: "url", id: s.url, title: s.name }, false);
  if (raHKey(s)) { RA.played[s.key] = raNow(); post("/radio/played", { key: s.key }).catch(() => {}); }
  raPaintNow();
  // The unit checks the play itself (up to ~15 s): show "Won't play here" when it did not.
  if (hk) [6000, 17000].forEach((ms) => setTimeout(async () => {
    try { const st = await get("/radio/state"); RA.health = st.health || RA.health; raHealthPaint(); const h = RA.health[hk]; if (ms > 10000 && h && h.play_fail_at > (h.play_ok_at || 0) && raNow() - h.play_fail_at < 60) toast(`“${s.name}” did not play: ${h.play_note || "no audio"}`, true); } catch (e) { /* keep */ }
  }, ms));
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

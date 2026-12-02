// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Trillium Console: Radio page. Stations, favourites, live ICY title, play/stop
// (no seek or queue). Playback is on the unit (MPD stream URLs) through the same
// output picker and volume as Music. Loaded after music.js; uses its helpers.
"use strict";

const RA = { streams: [], poll: 0, volBound: false };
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
  const rec = { id: String(s.id), name: s.name, url: s.url, at };
  const rest = raRecent().filter((x) => x.id !== rec.id && x.url !== rec.url);
  raSaveList(RA_RECENT_KEY, [rec, ...rest].slice(0, RA_RECENT_MAX));
}

function raCurrent() {
  const p = MU.st && MU.st.player;
  const cur = p && p.current;
  if (!cur || !cur.stream) return null;
  return { player: p, cur };
}
function raPlayingId() {
  const c = raCurrent();
  if (!c) return "";
  const ref = c.cur.ref != null ? String(c.cur.ref) : "";
  if (ref) return ref;
  const url = c.cur.url || "";
  const hit = RA.streams.find((s) => s.url && (s.url === url || s.url === c.cur.title));
  return hit ? String(hit.id) : "";
}
function raIsLive() {
  const c = raCurrent();
  return !!(c && c.player.state === "play");
}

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
  const p = (MU.st && MU.st.player) || { connected: false, state: "stop" };
  const playing = !!(c && p.state === "play");
  const paused = !!(c && p.state === "pause");
  const live = !!(c && c.cur.live);
  const title = c ? (c.cur.title || "Internet radio") : "Choose a station";
  const sub = !p.connected
    ? (p.error || "Player is not connected")
    : c
      ? (c.cur.subtitle || "Internet radio")
      : (p.state === "play" && p.current ? `Music is playing: ${p.current.title || "a track"}` : "Internet radio plays on this unit.");
  const liveLine = live ? c.cur.live : (playing ? "On air" : (paused ? "Paused" : ""));
  const fmt = c && (c.cur.codec || p.audio) ? [c.cur.codec, p.audio].filter(Boolean).join(" · ") : "";
  const vmax = (MU.st && MU.st.volume_max) || 100;
  const vol = p.volume >= 0 ? p.volume : 0;
  const canStop = !!(c || p.state === "play" || p.state === "pause");
  el.classList.toggle("idle", !c);
  if (!el.dataset.built) {
    el.dataset.built = "1";
    el.innerHTML = `<div class="mu-art ra-now-art mu-glyph" aria-hidden="true"><span>≋</span></div>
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

function raRow(s, extra) {
  const id = String(s.id);
  const fav = raIsFav(id);
  const now = raPlayingId() === id;
  return `<div class="mu-row${now ? " now" : ""}" data-stream="${esc(id)}" tabindex="0" role="button">
    <div class="mu-art sm mu-glyph" aria-hidden="true"><span>≋</span></div>
    <div class="grow"><div class="mu-t1">${esc(s.name)}</div><div class="mu-t2${extra ? "" : " mono"}">${esc(extra || s.url || "")}</div></div>
    <button class="btn ghost mu-more ra-star" data-fav="${esc(id)}" aria-label="${fav ? "Remove from favourites" : "Add to favourites"}" aria-pressed="${fav}" title="Favourite">★</button>
    <button class="btn ghost mu-more" data-srm="${esc(id)}" aria-label="Remove ${esc(s.name)}">✕</button>
  </div>`;
}

async function raBody() {
  const el = $("#ra-body");
  if (!el) return;
  let r;
  try { r = await get("/music/streams"); } catch (e) { el.innerHTML = `<div class="empty-state">${esc(e.message || e)}</div>`; return; }
  RA.streams = r.streams || [];
  const byId = Object.fromEntries(RA.streams.map((s) => [String(s.id), s]));
  const favs = raFavs().map((id) => byId[id]).filter(Boolean);
  const rec = raRecent().map((x) => {
    const s = byId[x.id] || RA.streams.find((t) => t.url === x.url);
    return s ? { ...s, heard: x.at } : null;
  }).filter(Boolean);
  const file = r.file || "";
  el.innerHTML = `
    ${favs.length ? `<h3 class="mu-h">Favourites</h3><div class="mu-list ra-fav">${favs.map((s) => raRow(s)).join("")}</div>` : ""}
    <h3 class="mu-h">Stations</h3>
    <div class="mu-list" id="ra-all">${RA.streams.map((s) => raRow(s)).join("") || `<div class="empty-state ra-empty">No stations yet. Add one by URL below.</div>`}</div>
    ${rec.length ? `<h3 class="mu-h">Recently played</h3><div class="mu-list" id="ra-recent">${rec.map((s) => raRow(s)).join("")}</div>` : ""}
    <form class="mu-add" id="ra-add"><h3 class="mu-h">Add a station</h3>
      <input class="input" name="name" placeholder="Name" aria-label="Station name" autocomplete="off">
      <input class="input mono" name="url" placeholder="https://…" aria-label="Stream URL" inputmode="url" autocomplete="off" required>
      <button class="btn primary" type="submit">Add</button></form>
    <div class="muted small mu-note">Internet radio plays on this unit only while you choose to. Stations are listed in ${esc(file)}. Play and stop a live stream here; Music still has the queue and seek for albums.</div>`;
  raBindRows(el);
  const form = $("#ra-add", el);
  form.onsubmit = async (e) => {
    e.preventDefault();
    try {
      await post("/music/streams", { name: form.name.value, url: form.url.value });
      toast("Station added");
      form.reset();
      raBody();
    } catch (er) { fail(er); }
  };
}

function raBindRows(root) {
  $$("[data-stream]", root).forEach((row) => {
    row.onclick = (e) => {
      if (e.target.closest("button")) return;
      raPlay(row.dataset.stream);
    };
    row.onkeydown = (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); raPlay(row.dataset.stream); } };
  });
  $$("[data-fav]", root).forEach((b) => b.onclick = (e) => {
    e.stopPropagation();
    raToggleFav(b.dataset.fav);
    raBody();
  });
  $$("[data-srm]", root).forEach((b) => b.onclick = async (e) => {
    e.stopPropagation();
    const s = RA.streams.find((x) => String(x.id) === b.dataset.srm);
    const name = s ? s.name : "this station";
    if (!(await ask(`Remove “${name}”?`, "It is removed from the station list on this unit.", "Remove"))) return;
    try {
      await api("DELETE", `/music/streams/${b.dataset.srm}`);
      const id = String(b.dataset.srm);
      raSaveList(RA_FAV_KEY, raFavs().filter((x) => x !== id));
      raSaveList(RA_RECENT_KEY, raRecent().filter((x) => x.id !== id));
      toast("Station removed");
      raBody();
    } catch (er) { fail(er); }
  });
}

async function raPlay(id) {
  const s = RA.streams.find((x) => String(x.id) === String(id));
  const on = raPlayingId() === String(id) && raIsLive();
  if (on) { muCtl("stop"); return; }
  raRemember(s);
  await muPlay({ kind: "stream", id }, false);
  raBody();
  raPaintNow();
}

function raMarkPlaying() {
  const id = raPlayingId();
  $$(".ra .mu-row[data-stream]").forEach((row) => row.classList.toggle("now", row.dataset.stream === id));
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

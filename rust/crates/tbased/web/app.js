// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Trillium Console web UI. Vanilla JS, no build step; served from the tbased binary.
"use strict";

// Browser settings were stored as "pilab.*" before the rename to Trillium Base: copy them
// across once so a paired browser stays paired and keeps its favourites and tabs.
(function () {
  try {
    for (let i = localStorage.length - 1; i >= 0; i--) {
      const k = localStorage.key(i);
      if (k && k.startsWith("pilab.") && localStorage.getItem("tbase." + k.slice(6)) === null) {
        localStorage.setItem("tbase." + k.slice(6), localStorage.getItem(k));
      }
    }
  } catch (e) { /* storage unavailable: nothing to carry over */ }
})();

const API = "/api/v1";
const PRODUCT = document.body.dataset.product || "Trillium Console";
const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => Array.from(el.querySelectorAll(s));
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const NOTE = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const noteName = (n) => NOTE[n % 12] + (Math.floor(n / 12) - 1);
const fmtDb = (d) => (d <= -119 ? "−∞" : (d >= 0 ? "+" : "") + d.toFixed(1)) + " dB";
const WAVES = ["sine", "saw", "square", "pulse", "triangle", "table", "sampler"];
const WAVE_LABEL = { table: "wavetable" };

const S = {
  token: localStorage.getItem("tbase.token") || "",
  view: (location.hash || "#music").slice(1),
  info: null, sys: null, status: null, scene: null, dirty: false, inputs: [],
  scenes: [], settings: null, graph: null, akwf: null, akwfGroup: null, akwfFiles: [], akwfFrames: null, cat: null, wtQuery: "", wtTag: "",
  fav: JSON.parse(localStorage.getItem("tbase.fav") || "[]"),
  selSlot: 1, midiLog: [], samples: null, presets: null, browserTab: localStorage.getItem("tbase.tab") || "samples",
  out: localStorage.getItem("tbase.out") || "dac", prevSel: localStorage.getItem("tbase.previewOnSelect") === "1", activity: {}, kbdOct: 4, kbdTarget: "route", ws: null,
};

// ------------------------------------------------------------------ API
// Resilience (docs/console-resilience.md): every request has a deadline, identical mutating
// requests in flight share one answer, and the button that started one is held busy.
const API_TIMEOUT = 20000, API_TIMEOUT_LONG = 180000;
const LONG_API = /^\/(updates|firmware|storage|system|drivetest|eq\/measure|eq\/calibration\/fetch|aoip\/discover|music\/(scan|jobs|import|trash))/;
const inflight = new Map();
let lastBtn = null, lastBtnAt = 0;
document.addEventListener("click", (e) => {
  const b = e.target && e.target.closest ? e.target.closest("button") : null;
  if (!b) return;
  if (b.getAttribute("aria-busy") === "true") { e.preventDefault(); e.stopImmediatePropagation(); return; }
  lastBtn = b; lastBtnAt = performance.now();
}, true);
const recentButton = () => (lastBtn && lastBtn.isConnected && performance.now() - lastBtnAt < 1000 ? lastBtn : null);
// For handlers that do more than one request: hold the button busy until fn settles.
async function busy(btn, fn) {
  if (btn && btn.getAttribute("aria-busy") === "true") return undefined;
  if (btn) btn.setAttribute("aria-busy", "true");
  try { return await fn(); } finally { if (btn) btn.removeAttribute("aria-busy"); }
}
function api(method, path, body, opts = {}) {
  if (method === "GET") return apiFetch(method, path, body, opts);
  const key = method + " " + path + " " + (body === undefined ? "" : JSON.stringify(body));
  if (inflight.has(key)) return inflight.get(key);
  const btn = recentButton();
  if (btn) btn.setAttribute("aria-busy", "true");
  const p = apiFetch(method, path, body, opts).finally(() => { inflight.delete(key); if (btn) btn.removeAttribute("aria-busy"); });
  inflight.set(key, p);
  return p;
}
async function apiFetch(method, path, body, opts) {
  const ms = opts.timeout || (LONG_API.test(path) ? API_TIMEOUT_LONG : API_TIMEOUT);
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), ms);
  try {
    const r = await fetch(API + path, {
      method,
      headers: { "Authorization": "Bearer " + S.token, ...(body !== undefined ? { "Content-Type": "application/json" } : {}) },
      body: body !== undefined ? JSON.stringify(body) : undefined,
      signal: ctl.signal,
    });
    if (r.status === 401) { showPair("The pairing token was not accepted."); throw new Error("unauthorized"); }
    const ct = r.headers.get("content-type") || "";
    const data = ct.includes("json") ? await r.json() : await r.text();
    if (!r.ok) throw new Error((data && data.error) || r.statusText);
    return data;
  } catch (e) {
    if (e && e.name === "AbortError") throw new Error("No answer from the device within " + Math.round(ms / 1000) + " s; it may still be working");
    throw e;
  } finally { clearTimeout(timer); }
}
const get = (p) => api("GET", p);
const post = (p, b = {}) => api("POST", p, b);
const put = (p, b) => api("PUT", p, b);

let toastTimer;
function toast(msg, err = false) {
  const t = $("#toast");
  t.textContent = msg; t.className = "toast" + (err ? " err" : ""); t.setAttribute("role", err ? "alert" : "status");
  clearTimeout(toastTimer); toastTimer = setTimeout(() => t.classList.add("hidden"), err ? 6000 : 3200);
}
const fail = (e) => toast(e.message || String(e), true);

// ------------------------------------------------------------------ audition
// Plays a ~1.5 s phrase: on the DAC (Pi headphone/line out) at the current master, or
// rendered by tbased to a small WAV and played here with Web Audio.
let audCtx, audSrc;
async function audition(src) {
  const q = Object.entries(src).map(([k, v]) => `${k}=${encodeURIComponent(v)}`).join("&");
  try {
    if (S.out === "browser") {
      toast("Rendering…");
      const r = await fetch(`${API}/audition/render?${q}`, { headers: { "Authorization": "Bearer " + S.token } });
      if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || r.statusText);
      audCtx = audCtx || new AudioContext();
      const buf = await audCtx.decodeAudioData(await r.arrayBuffer());
      if (audSrc) try { audSrc.stop(); } catch (e) {}
      audSrc = audCtx.createBufferSource(); audSrc.buffer = buf; audSrc.connect(audCtx.destination); audSrc.start();
      toast(`Playing in this browser (rendered at the Pi's master level)`);
    } else {
      const r = await post("/audition/play", src);
      toast(`Playing on ${r.label} at ${fmtDb(r.master_db)}: ${r.playing} · ${r.phrase}`);
    }
  } catch (e) { fail(e); }
}
const playBtn = (attrs, title = "Play") => `<button class="btn ghost small play" ${attrs} title="${esc(title)}" aria-label="${esc(title)}">▶</button>`;
function bindPlay(root = document) {
  $$("[data-play]", root).forEach((b) => b.addEventListener("click", (e) => {
    e.stopPropagation();
    const [k, ...v] = b.dataset.play.split(":");
    audition({ [k]: k === "slot" ? +v.join(":") : v.join(":") });
  }));
}
function outputSeg() {
  return `<div class="row tight"><span class="muted small">Play on</span><div class="seg" id="out-seg">
    <button data-o="dac" class="${S.out === "dac" ? "on" : ""}" title="DAC: headphone / line out of this Trillium Base, at the current master">DAC</button>
    <button data-o="browser" class="${S.out === "browser" ? "on" : ""}" title="Render on the device, play in this browser">This browser</button></div>
    <span class="row tight muted small" title="Play a short phrase whenever you select a sound or table"><span>Preview on select</span><label class="switch"><input type="checkbox" id="prev-sel" aria-label="Preview on select" ${S.prevSel ? "checked" : ""}><span></span></label></span></div>`;
}
function bindOutput(rerender) {
  $$("#out-seg button").forEach((b) => b.addEventListener("click", () => { S.out = b.dataset.o; localStorage.setItem("tbase.out", S.out); rerender(); }));
  const ps = $("#prev-sel"); if (ps) ps.addEventListener("change", (e) => { S.prevSel = e.target.checked; localStorage.setItem("tbase.previewOnSelect", S.prevSel ? "1" : "0"); });
}

// ------------------------------------------------------------------ pairing
// Cover art is loaded as ordinary <img> tags, so the token is also kept in a
// same-site cookie the browser will send without an Authorization header.
function syncArtCookie() {
  if (S.token) document.cookie = `tbase_token=${encodeURIComponent(S.token)}; path=/; SameSite=Lax; max-age=31536000`;
  else document.cookie = "tbase_token=; path=/; max-age=0";
}
function showPair(msg) {
  $("#app").classList.add("hidden");
  $("#pair").classList.remove("hidden");
  $("#pair-msg").textContent = msg || "";
  if (S.ws) { S.ws.onclose = null; S.ws.close(); S.ws = null; }
}
// One-time pairing code (from `trillium-base pair --qr`): exchange it for the token.
async function redeemCode(code) {
  const r = await fetch(API + "/pair/redeem", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ code }) });
  if (!r.ok) return false;
  const j = await r.json();
  if (!j.token) return false;
  S.token = j.token;
  localStorage.setItem("tbase.token", S.token);
  syncArtCookie();
  return true;
}
const looksLikeCode = (v) => v.replace(/[^A-Za-z0-9]/g, "").length === 8;
$("#pair-form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const v = $("#pair-token").value.trim();
  if (looksLikeCode(v)) {
    try {
      if (await redeemCode(v)) { $("#pair").classList.add("hidden"); start(); return; }
    } catch (e) { /* fall through */ }
    $("#pair-msg").textContent = "Code not accepted (expired, used or mistyped). Run trillium-base pair --qr on the device for a new one.";
    return;
  }
  S.token = v;
  try {
    await post("/pair/check");
    localStorage.setItem("tbase.token", S.token);
    syncArtCookie();
    $("#pair").classList.add("hidden");
    start();
  } catch (e) { $("#pair-msg").textContent = "Not accepted. Check the token and try again."; }
});

// ------------------------------------------------------------------ new version check
// The page knows the build it was served with; if the server reports a different build
// (redeployed while this tab was open), offer a reload.
const PAGE_BUILD = (document.querySelector('meta[name="tbase-build"]') || {}).content || "";
function checkBuild(info) {
  if (!info || !info.build || !PAGE_BUILD || PAGE_BUILD.includes("{{")) return;
  if (info.build === PAGE_BUILD || S.newverDismissed === info.build) return;
  $("#newver-detail").textContent = `${PAGE_BUILD.split("-")[0]} → ${(info.commit || info.build).slice(0, 7)}`;
  $("#newver").classList.remove("hidden");
  S.newverBuild = info.build;
}
async function pollBuild() {
  try { checkBuild(await (await fetch(API + "/info", { cache: "no-store" })).json()); } catch (e) { /* offline */ }
}
$("#newver-reload").addEventListener("click", () => location.reload());
$("#newver-close").addEventListener("click", () => { S.newverDismissed = S.newverBuild; $("#newver").classList.add("hidden"); });
setInterval(pollBuild, 60000);
document.addEventListener("visibilitychange", () => { if (!document.hidden) pollBuild(); });

// ------------------------------------------------------------------ console-wide update prompt
// Shows a slim dismissible banner across any view when /api/v1/updates reports a newer
// signed release waiting to be installed. Dismissing remembers that exact version so a
// later release prompts again.
let lastUpdPoll = 0;
function updDismissKey() {
  try { return localStorage.getItem("tbase.updDismissed") || ""; } catch (e) { return ""; }
}
function renderUpdateBanner(u) {
  const bar = $("#upd-banner");
  if (!bar) return;
  const av = u && u.state && u.state.available;
  const running = !!(u && u.running);
  const newverVisible = $("#newver") && !$("#newver").classList.contains("hidden");
  if (!av || !av.version || av.version === u.version || newverVisible) {
    S.updAvail = null;
    bar.classList.add("hidden");
    return;
  }
  S.updAvail = av.version;
  if (!running && updDismissKey() === av.version) {
    bar.classList.add("hidden");
    return;
  }
  const text = $("#upd-banner-text");
  const note = $("#upd-banner-note");
  const btn = $("#upd-banner-install");
  if (text) text.innerHTML = running ? `Installing <b>${esc(av.version)}</b>…` : `Update <b>${esc(av.version)}</b> available`;
  if (note) {
    const clean = String(av.notes || "").replace(/\*\*/g, "").trim();
    note.textContent = clean ? clean.slice(0, 110) + (clean.length > 110 ? "…" : "") : "";
    note.title = clean;
  }
  if (btn) {
    btn.disabled = running;
    btn.textContent = running ? "Installing…" : "Install";
  }
  bar.classList.remove("hidden");
}
async function pollUpdates(force = false) {
  if (!S.token) return;
  const now = Date.now();
  if (!force && now - lastUpdPoll < 60000) return;
  lastUpdPoll = now;
  try { renderUpdateBanner(await get("/updates")); } catch (e) { /* offline or unsupported */ }
}
$("#upd-banner-install").addEventListener("click", async () => {
  const ver = S.updAvail;
  if (!ver) return;
  if (!confirm(`Install ${ver}? The console restarts for a few seconds; if it does not come back, the previous build is put back automatically.`)) return;
  const btn = $("#upd-banner-install");
  if (btn) { btn.disabled = true; btn.textContent = "Installing…"; }
  try {
    await post("/updates/apply");
    toast("Installing; the console will reconnect");
    setTimeout(() => pollUpdates(true), 15000);
  } catch (e) {
    if (btn) { btn.disabled = false; btn.textContent = "Install"; }
    fail(e);
  }
});
$("#upd-banner-link").addEventListener("click", () => {
  setTimeout(() => {
    const el = $("#upd-state");
    if (el) { const card = el.closest(".card"); if (card) card.scrollIntoView({ behavior: "smooth", block: "center" }); }
  }, 150);
});
$("#upd-banner-close").addEventListener("click", () => {
  if (S.updAvail) {
    try { localStorage.setItem("tbase.updDismissed", S.updAvail); } catch (e) { /* ignore */ }
  }
  $("#upd-banner").classList.add("hidden");
});
setInterval(() => { if (!document.hidden) pollUpdates(true); }, 600000);
document.addEventListener("visibilitychange", () => { if (!document.hidden) pollUpdates(false); });

// ------------------------------------------------------------------ boot
async function boot() {
  try { S.info = await (await fetch(API + "/info", { cache: "no-store" })).json(); } catch (e) { S.info = null; }
  checkBuild(S.info);
  if (S.info) {
    $("#pair-device").textContent = `${S.info.hostname} · device ${S.info.device_id} · v${S.info.version}`;
    $("#foot-ver").textContent = `Console v${S.info.version} · ${S.info.device_id}`;
    $("#foot-ver").title = `${S.info.product} ${S.info.version}, commit ${S.info.commit}`;
  }
  const pm = location.hash.match(/pair=([A-Za-z0-9-]+)/);
  if (pm) {
    history.replaceState(null, "", location.pathname + location.search);
    let ok = false;
    try { ok = await redeemCode(pm[1]); } catch (e) { ok = false; }
    if (!ok && !S.token) return showPair("That pairing code has expired or was already used. Run trillium-base pair --qr on the device for a new one.");
  }
  if (!S.token) return showPair();
  try { await post("/pair/check"); start(); } catch (e) { if (e.message !== "unauthorized") showPair("Cannot reach the device: " + e.message); }
}

async function inlineIcons() {
  for (const img of $$(".side a img")) {
    try {
      const svg = await (await fetch(img.src)).text();
      const span = document.createElement("span");
      span.innerHTML = svg;
      img.replaceWith(span.firstElementChild);
    } catch (e) { /* keep the img */ }
  }
}

async function start() {
  syncArtCookie();
  $("#app").classList.remove("hidden");
  $("#hostline").textContent = S.info ? `${S.info.hostname} · ${S.info.device_id}` : "";
  inlineIcons();
  buildKeyboard();
  connectWs();
  await refreshScene();
  try { S.sys = await get("/system"); } catch (e) {}
  await loadConsoleApps();
  if (typeof radioHashRedirect === "function" && radioHashRedirect(true)) return;
  await maybeOpenSetup();
  render();
  firstRunCard();
  pollUpdates(true);
}

// First start on a new unit: a one-time welcome card that asks about each network feature
// one by one (cover art, artwork lookup, station directory, update checks, website links).
// Each switch starts on today's default, which the unit sends with the question. Until the card
// is saved all five stay off. Units that were already set up are never asked
// (docs/first-run.md). Closing the card keeps everything off and asks again the next time the
// console is opened.
async function firstRunCard() {
  let st;
  try { st = await get("/firstrun"); } catch (e) { return; }
  if (!st || st.done || $("#firstrun-dlg") || !Array.isArray(st.questions)) return;
  const q = st.questions;
  const ans = {};
  q.forEach((x) => { ans[x.id] = x.default === "allow" ? "allow" : "not_now"; });
  const d = document.createElement("dialog");
  d.className = "dlg"; d.id = "firstrun-dlg";
  d.innerHTML = `<h3>Welcome to Trillium Base</h3>
    <div class="dlg-body" style="max-height:62vh;overflow:auto"><p>Trillium Base works fully offline. Before it uses the internet, it asks about each feature below. Each one is set to the usual default; change any of them, then save. You can change them later in Settings.</p>
    ${q.map((x, i) => `<div class="fr-q" style="margin:14px 0"><div class="row" style="gap:10px;align-items:center"><label class="switch"><input type="checkbox" data-q="${esc(x.id)}" aria-label="${esc(x.text)}" ${ans[x.id] === "allow" ? "checked" : ""}><span></span></label><b style="flex:1">${i + 1}. ${esc(x.text)}</b><span class="muted small" data-s="${esc(x.id)}" style="min-width:52px;text-align:right"></span></div>
      <div class="muted small" style="margin:4px 0 0 46px">${esc(x.why)}</div></div>`).join("")}
    </div>
    <div class="row" style="justify-content:space-between;align-items:center;margin-top:14px"><button class="btn ghost small" data-x="later" title="Everything stays off; you will be asked again next time">Ask me next time</button><button class="btn primary" data-x="save">Save my choices</button></div>`;
  document.body.appendChild(d);
  const label = (id) => { const el = $(`[data-s="${id}"]`, d); if (el) el.textContent = ans[id] === "allow" ? "Allow" : "Not now"; };
  q.forEach((x) => label(x.id));
  $$("[data-q]", d).forEach((c) => c.addEventListener("change", () => { ans[c.dataset.q] = c.checked ? "allow" : "not_now"; label(c.dataset.q); }));
  const close = () => { d.close(); d.remove(); };
  $('[data-x="later"]', d).addEventListener("click", close);
  d.addEventListener("cancel", () => d.remove());
  const save = $('[data-x="save"]', d);
  save.addEventListener("click", async () => {
    save.disabled = true;
    try { await post("/firstrun", ans); close(); toast("Saved. You can change this in Settings."); if (S.view === "settings") render(); } catch (e) { save.disabled = false; fail(e); }
  });
  d.showModal();
}

// ------------------------------------------------------------------ console apps
// Apps that plug into the console (docs/app-manager.md, [console] in their manifest): each
// enabled one gets a nav entry before Settings, its page script and style are loaded once,
// and the script registers its page with tbRegisterApp(page, render).
const APPS = { list: [], pages: {}, loaded: {} };
window.tbRegisterApp = (page, renderFn) => { APPS.pages[page] = renderFn; if (S.view === page || S.view.startsWith(page + "/")) render(); };
function appAsset(url) { return url + (url.includes("?") ? "&" : "?") + "v=" + encodeURIComponent(document.querySelector('meta[name="tbase-build"]').content || ""); }
async function loadConsoleApps() {
  try { APPS.list = (await get("/apps/console")).apps || []; } catch (e) { APPS.list = []; }
  $$("#nav a[data-app]").forEach((a) => a.remove());
  // Console apps (Spoken) sit directly after Music, in their own order; Settings is the fallback.
  const music = $('#nav a[data-view="music"]');
  const before = $('#nav a[data-view="settings"]');
  let anchor = music;
  for (const a of APPS.list) {
    if (!a.enabled) { delete APPS.pages[a.page]; continue; }
    VIEW_TITLE[a.page] = a.nav;
    const link = document.createElement("a");
    link.href = "#" + a.page; link.dataset.view = a.page; link.dataset.app = a.id;
    link.innerHTML = `${a.icon ? `<img src="${esc(appAsset(a.icon))}" alt="">` : ""}<span>${esc(a.nav)}</span>`;
    if (anchor) { anchor.after(link); anchor = link; } else before.parentNode.insertBefore(link, before);
    if (APPS.loaded[a.id]) continue;
    APPS.loaded[a.id] = true;
    if (a.style) { const l = document.createElement("link"); l.rel = "stylesheet"; l.href = appAsset(a.style); document.head.appendChild(l); }
    const sc = document.createElement("script"); sc.src = appAsset(a.script); sc.defer = true; document.body.appendChild(sc);
  }
  inlineIcons();
}

function connectWs() {
  clearTimeout(wsTimer);
  const proto = location.protocol === "https:" ? "wss" : "ws";
  const ws = new WebSocket(`${proto}://${location.host}${API}/ws?token=${encodeURIComponent(S.token)}`);
  S.ws = ws;
  ws.onmessage = (m) => {
    const d = JSON.parse(m.data);
    if (d.t === "status") onStatus(d);
    else if (d.t === "sys") { S.sys = d; onSys(); }
    else if (d.t === "meters") { SP.meters = d.m || {}; SP.metersAt = performance.now(); if (S.view === "signals") paintMeters(); }
    else if (d.t === "music") { onMusicPlayer(d.player, d.volume_max); if (typeof muOnPush === "function") muOnPush(d); }
    else if (d.t === "playback") onPlayback(d.playback);
  };
  ws.onopen = () => { wsRetry = 0; wsDownSince = 0; setLink(true); get("/playback").then(onPlayback).catch(() => {}); };
  ws.onclose = () => { S.ws = null; if (!wsDownSince) wsDownSince = Date.now(); setTimeout(pollBuild, 3000); scheduleWs(); };
}
// Reconnect with bounded exponential backoff (1 s, 2 s, 4 s ... 30 s, with jitter); after a
// long outage a banner offers Retry now and the zero-dependency /recovery page.
const WS_BACKOFF_MAX = 30000, WS_LONG_OUTAGE = 20000;
let wsRetry = 0, wsTimer = 0, wsDownSince = 0;
function scheduleWs() {
  clearTimeout(wsTimer);
  if ($("#app").classList.contains("hidden")) return;
  const base = Math.min(WS_BACKOFF_MAX, 1000 * 2 ** wsRetry);
  wsRetry = Math.min(wsRetry + 1, 5);
  const delay = Math.round(base * (0.8 + Math.random() * 0.4));
  setLink(false, delay);
  wsTimer = setTimeout(() => { if (!S.ws) connectWs(); }, delay);
}
function setLink(up, retryMs) {
  const d = $("#st-link"), v = $("#st-link-v"), bar = $("#connlost");
  if (d) d.className = "dot" + (up ? " ok" : " warn");
  if (v) v.textContent = up ? "live" : "retry " + Math.max(1, Math.round((retryMs || 0) / 1000)) + " s";
  if (bar) bar.classList.toggle("hidden", up || !wsDownSince || Date.now() - wsDownSince < WS_LONG_OUTAGE);
}
$("#connlost-retry").addEventListener("click", () => { wsRetry = 0; clearTimeout(wsTimer); if (!S.ws) connectWs(); });

// ------------------------------------------------------------------ now playing (playback arbiter)
// One player per destination: the header chip shows what plays where with one-click Stop, and
// a one-line note on Music, Radio and Spoken says when the other player is playing or was paused by a switch.
const PB = { snap: null };
const PB_PAGE = { music: "music", spoken: "spoken" };
function onPlayback(p) {
  if (!p) return;
  PB.snap = p;
  const el = $("#np-chip");
  if (!el) return;
  const act = p.active || [];
  const a = act[0];
  const parked = (p.zones || []).map((z) => z.parked).find((x) => x && x.switched && !act.some((y) => y.kind === x.kind));
  if (!a) { el.classList.add("hidden"); el.innerHTML = ""; pbNote(); return; }
  const where = (a.dests || []).join(", ");
  const more = act.length > 1 ? ` + ${act.length - 1}` : "";
  el.innerHTML = `<a class="np-main" href="#${PB_PAGE[a.kind] || "music"}" title="${esc(`${a.label}: ${a.title || ""} on ${where}`)}"><span class="np-k">${esc(a.label)}</span><span class="np-t">${esc(a.title || "Playing")}</span><span class="np-w">${esc(where)}${more}</span></a>`
    + (parked ? `<button type="button" class="np-btn" data-np-switch="${esc(parked.kind)}" title="Switch back to ${esc(parked.label)} (pauses ${esc(a.label)})">⇄ ${esc(parked.label)}</button>` : "")
    + '<a class="np-btn" href="#fabric" title="Signal fabric: who plays where" aria-label="Signal fabric">⋯</a>'
    + `<button type="button" class="np-btn" data-np-stop="${esc(a.kind)}" title="Stop ${esc(a.label)} (the position is kept)" aria-label="Stop ${esc(a.label)}">■</button>`;
  el.classList.remove("hidden");
  pbNote();
}
document.addEventListener("click", (e) => {
  const st = e.target.closest("[data-np-stop]");
  if (st) { post("/playback/stop", { kind: st.dataset.npStop }).then(onPlayback).catch(fail); return; }
  const sw = e.target.closest("[data-np-switch]");
  if (sw) {
    const k = sw.dataset.npSwitch;
    (k === "spoken" ? post("/spoken/control", { action: "resume" }) : post("/music/control", { action: "play" })).catch(fail);
  }
});
function pbNote() {
  const main = $("#main");
  if (!main) return;
  const page = (S.view || "").split("/")[0];
  let n = $("#pb-note", main);
  const p = PB.snap;
  let text = "", kind = "";
  if (p && (page === "music" || page === "spoken" || page === "radio")) {
    const me = page === "spoken" ? "spoken" : "music";
    const act = p.active || [];
    const other = act.find((x) => x.kind !== me);
    const parked = (p.zones || []).map((z) => z.parked).find((x) => x && x.kind === me && x.switched);
    const meOn = act.some((x) => x.kind === me);
    if (other) { text = `${other.label} is playing${other.title ? ` “${other.title}”` : ""} on ${(other.dests || []).join(", ")}. Playing here pauses it.`; kind = other.kind; }
    else if (parked && !meOn) text = `${parked.label} was paused when ${parked.by === "spoken" ? "Spoken" : "Music"} started.`;
  }
  if (!text) { if (n) n.remove(); return; }
  if (!n) { n = document.createElement("div"); n.id = "pb-note"; n.className = "pb-note"; n.setAttribute("role", "status"); main.prepend(n); }
  n.innerHTML = esc(text) + (kind ? ` <button type="button" class="np-btn" data-np-stop="${esc(kind)}">Stop ${kind === "spoken" ? "Spoken" : "Music"}</button>` : "");
}
setInterval(pbNote, 1500);

// ------------------------------------------------------------------ live header
function onStatus(d) {
  S.status = d;
  const pct = (db) => Math.max(0, Math.min(100, (db + 60) / 60 * 100));
  $("#m-l").style.width = pct(d.peak_db[0]) + "%";
  $("#m-r").style.width = pct(d.peak_db[1]) + "%";
  $("#st-voices").textContent = `${d.voices}/32`;
  $("#st-dsp").textContent = d.dsp_load ? d.dsp_load.toFixed(1) + "%" : "—";
  $("#st-xruns").textContent = d.xrun_rate > 0 ? `${d.xruns} (${d.xrun_rate}/s)` : d.xruns;
  $("#st-engine").className = "dot" + (d.running ? " ok" : "");
  $("#st-engine-v").textContent = d.running ? "on" : "off";
  $("#st-scene").textContent = d.scene;
  $("#st-dirty").classList.toggle("hidden", !d.dirty);
  S.dirty = d.dirty;
  if (d.input && $("#in-l")) {
    $("#in-l").style.width = pct(d.input.peak_db[0]) + "%";
    $("#in-r").style.width = pct(d.input.peak_db[1]) + "%";
  }
  if (d.input) paintInputLive(d.input);
  ctlServer("synth", d.master_db);
  const rec = $("#btn-rec");
  rec.classList.toggle("on", d.rec.recording);
  rec.setAttribute("aria-pressed", d.rec.recording ? "true" : "false");
  $("#rec-label").textContent = d.rec.recording ? fmtTime(d.rec.seconds) : "Rec";
  for (const ev of d.midi) {
    S.midiLog.unshift(ev); S.activity[ev.port] = performance.now();
    if (ev.port !== 8 && ev.port !== 9 && (ev.kind === "note-on" || ev.kind === "note-off")) markKey(ev.bytes[1], ev.kind === "note-on");
  }
  if (S.midiLog.length > 200) S.midiLog.length = 200;
  if (d.midi.length) { updateMonitor(); updateRouterMonitor(); }
  const lim = $("#lim-v"); if (lim) lim.textContent = d.limiter_db < -0.05 ? d.limiter_db.toFixed(1) + " dB" : "0.0 dB";
  $$(".act[data-port]").forEach((el) => el.classList.toggle("hot", performance.now() - (S.activity[el.dataset.port] || -1e9) < 400));
}
const fmtTime = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
function paintInputLive(inp) {
  if (!inp) return;
  const pct = (db) => Math.max(0, Math.min(100, (db + 60) / 60 * 100));
  if (SP.input && inp.sources) {
    for (const s of inp.sources) {
      const row = (SP.input.sources || []).find((x) => x.id === s.id || x.match === s.match);
      if (!row) continue;
      if (s.peak_db) row.peak_db = s.peak_db;
      if (s.record != null) row.record = s.record;
      if (s.monitor != null) row.monitor = s.monitor;
      if (s.enabled != null) row.enabled = s.enabled;
      if (s.gain_db != null) { row.gain_db = s.gain_db; ctlServer("ingain:" + row.id, s.gain_db); }
    }
  }
  $$("[data-in-mtr]").forEach((el) => {
    const s = (inp.sources || []).find((x) => x.id === el.dataset.inMtr) || (SP.input && (SP.input.sources || []).find((x) => x.id === el.dataset.inMtr));
    const v = (s && s.peak_db) || [-120, -120];
    el.querySelectorAll("b").forEach((b, i) => { b.style.width = pct(v[i] ?? v[0] ?? -120) + "%"; });
  });
  const gain = $("#in-gain"), src = $("#in-src"), rec = $("#in-rec"), mon = $("#in-mon");
  const focus = document.activeElement;
  if (gain && focus !== gain && inp.gain_db != null) gain.value = inp.gain_db;
  if (src && focus !== src && inp.source != null) src.value = inp.source;
  if (rec && focus !== rec && inp.record != null) rec.checked = !!inp.record;
  if (mon && focus !== mon && inp.monitor != null) mon.checked = !!inp.monitor;
  const note = $("#in-armed-note");
  if (note) {
    const n = ((inp.sources && inp.sources.length ? inp.sources : (SP.input && SP.input.sources)) || []).filter((s) => s.enabled && s.record).length;
    note.textContent = n > 1 ? n + " sources armed for record — details on Signals." : n === 1 ? "One source armed — full routing on Signals." : "Arm sources on Signals, or use this picker.";
  }
  if (S.view === "signals" && SP.input && !SP.drag && !ctlAnyBusy() && !document.querySelector(".inctl input:focus, .inctl input:active, .inctl input.mini:active")) {
    const k = inputKey(SP.input);
    if (SP.inKey !== k) { SP.inKey = k; renderSignalsNoFetch(); }
  }
}


function onSys() {
  const s = S.sys; if (!s) return;
  $("#st-temp").textContent = s.temp_c != null ? s.temp_c.toFixed(0) + "°C" : "—";
  const dac = s.dac;
  $("#st-dac").className = "dot" + (dac ? (dac.state === "RUNNING" ? " ok" : dac.state === "SUSPENDED" || dac.state === "IDLE" ? "" : " warn") : "");
  $("#st-dac-v").textContent = dac ? dac.state.toLowerCase() : "none";
  if (S.view === "overview") {
    S.sysTick = (S.sysTick || 0) + 1;
    if (S.sysTick % 2 === 0) get("/midi/inputs").then((v) => { S.inputs = v; }).catch(() => {});
    const f = document.activeElement;
    if (!(f && $("#main").contains(f) && f.matches(":focus-visible"))) renderOverview();
  }
}

$("#btn-panic").addEventListener("click", () => post("/panic").then(() => toast("All sound off")).catch(fail));
// Start or stop a take. Starting refuses when an armed input is not attached to the unit
// (its stem would be silent); the person can record anyway after the warning.
async function recPost(on) {
  if (!on) return post("/record", { on });
  try { return await post("/record", { on }); }
  catch (e) {
    const msg = String((e && e.message) || e);
    if (/nothing to record/.test(msg)) {
      if (!(await ask("Nothing to record", "The player is stopped and no input is armed, so the take would hold only the synth (silence unless you play it). Start playback or arm an input on Signals first, or record the synth anyway.", "Record the synth anyway"))) return null;
      return post("/record", { on, from: "synth" });
    }
    if (!/not attached to/.test(msg)) throw e;
    if (!(await ask("Armed input not attached", esc(msg), "Record anyway"))) return null;
    return post("/record", { on, allow_missing: true });
  }
}
// Restart audio devices (WirePlumber) from Settings or an unclaimed-card notice. Volumes are kept.
async function restartAudioDevices(btn) {
  const st = $("#aud-restart-st");
  if (btn) btn.disabled = true;
  if (st) st.textContent = "Restarting audio devices…";
  try {
    const r = await post("/audio/restart-devices");
    if (st) st.textContent = r.message + ` (${(r.took_ms / 1000).toFixed(1)} s)`;
    toast(r.message, !r.ok);
  } catch (e) { if (st) st.textContent = ""; fail(e); }
  finally { if (btn) btn.disabled = false; }
}
document.addEventListener("click", (e) => { const b = e.target.closest && e.target.closest("[data-restart-audio]"); if (b) { e.preventDefault(); restartAudioDevices(b); } });
$("#btn-rec").addEventListener("click", async () => {
  const on = !(S.status && S.status.rec.recording);
  try { const r = await recPost(on); if (!r) return; toast(on ? `Recording ${r.what === "player" ? `what is playing${r.playing ? `: ${r.playing}` : ""}` : "the synth"} (${r.id})` : `Saved ${r.card.id} (${r.card.duration_s.toFixed(1)} s)${recSilent(r.card) ? ", but it is silent" : ""}. Stays on this device until filed to the NAS.`); } catch (e) { fail(e); }
});

const timers = {};
function debounce(key, fn, ms) { clearTimeout(timers[key]); timers[key] = setTimeout(fn, ms); }

// ------------------------------------------------------------------ shared slider behaviour
// Every level slider (header Music/Synth, player volume, Now Playing, Play/Listen/Signals
// synth master, input gains, Signals faders) goes through these. While a person moves a
// slider (pointer down, until ~300 ms after release or the last key/wheel step) its value
// is theirs: sends go out at most every 50 ms, one request in flight per control (a newer
// value replaces a queued one, stale ones are dropped), plus a final send on release.
// Values from the server are applied only when the control is idle. All copies of one
// control (data-ctl="synth" etc.) move together.
const CTL_IDLE_MS = 300, CTL_GAP_MS = 50;
const CTL = {}, CTL_SHOW = new WeakMap();
function ctlOf(key) { return CTL[key] || (CTL[key] = { down: false, until: 0, inflight: false, pending: null, sent: null, last: 0, timer: 0, send: null, stats: { sends: 0, dropped: 0 } }); }
function ctlBusy(key) { const c = CTL[key]; return !!c && (c.down || c.inflight || c.pending !== null || performance.now() < c.until); }
function ctlAnyBusy(prefix = "") { return Object.keys(CTL).some((k) => k.startsWith(prefix) && ctlBusy(k)); }
function ctlPush(key, v, final = false) {
  const c = ctlOf(key);
  if (c.pending !== null) c.stats.dropped++;
  if (final && c.pending === null && !c.inflight && c.sent === v) return;
  c.pending = v; ctlPump(key);
}
function ctlPump(key) {
  const c = ctlOf(key);
  if (c.inflight || c.pending === null || !c.send) return;
  const wait = CTL_GAP_MS - (performance.now() - c.last);
  if (wait > 0) { if (!c.timer) c.timer = setTimeout(() => { c.timer = 0; ctlPump(key); }, wait); return; }
  const v = c.pending; c.pending = null; c.inflight = true; c.last = performance.now(); c.stats.sends++;
  Promise.resolve().then(() => c.send(v)).then(() => { c.sent = v; }, (e) => fail(e)).finally(() => { c.inflight = false; c.until = Math.max(c.until, performance.now() + 120); ctlPump(key); });
}
// Show value v on every copy of the control (`except` is the one being moved).
function ctlShow(key, v, except) {
  $$(`[data-ctl="${CSS.escape(key)}"]`).forEach((el) => { if (el !== except && +el.value !== v) el.value = v; const f = CTL_SHOW.get(el); if (f) f(v, el); });
}
// A value from the server: applied unless someone is moving this control.
function ctlServer(key, v) {
  if (v == null || Number.isNaN(+v) || ctlBusy(key)) return false;
  ctlShow(key, +v, null); return true;
}
// Make `el` a copy of control `key`. send(v) returns a promise; show(v, el) paints labels.
function bindCtl(el, key, send, show) {
  if (!el) return;
  const c = ctlOf(key); c.send = send;
  el.dataset.ctl = key;
  if (show) CTL_SHOW.set(el, show);
  const touch = () => { c.until = performance.now() + CTL_IDLE_MS; };
  const release = () => { if (!c.down) return; c.down = false; touch(); ctlPush(key, +el.value, true); };
  el.addEventListener("pointerdown", () => {
    c.down = true; touch();
    const up = () => { window.removeEventListener("pointerup", up, true); window.removeEventListener("pointercancel", up, true); release(); };
    window.addEventListener("pointerup", up, true); window.addEventListener("pointercancel", up, true);
  });
  el.addEventListener("input", () => { touch(); const v = +el.value; ctlShow(key, v, el); ctlPush(key, v); });
  el.addEventListener("change", () => { touch(); if (!c.down) ctlPush(key, +el.value, true); });
}
const showDb = (out) => (v) => { const o = typeof out === "string" ? $(out) : out; if (o) o.textContent = fmtDb(v); };
const showSv = (v, el) => { const sv = el.parentElement && el.parentElement.querySelector(".sv"); if (sv) sv.textContent = fmtDb(v).replace(" dB", ""); };
const sendSynth = (db) => post("/master", { db });
// The synth master: header, Play, Listen and the Signals synth strip.
function bindSynthCtl(el, out) { bindCtl(el, "synth", sendSynth, (v, e) => { if (out) showDb(out)(v); if (e.matches("[data-syn-fader]")) showSv(v, e); if (e.id === "master") $("#master-v").textContent = fmtDb(v); if (e.id === "p-master") { const o = $("#p-master-v"); if (o) o.textContent = fmtDb(v); } if (e.id === "l-master") { const o = $("#l-master-v"); if (o) o.textContent = fmtDb(v); } }); }
// The player volume: header, Music bar and Now Playing.
function bindMusicCtl(el) {
  bindCtl(el, "music", (v) => post("/music/control", { action: "volume", value: v }).then((r) => {
    if (r && r.capped) toast(`Volume is capped at ${r.volume_max}% on this unit`);
    if (typeof MU !== "undefined" && MU.st && r && r.player) { MU.st.player = r.player; MU.stAt = performance.now(); }
  }), (v, e) => { const o = e.id === "hdr-music" ? $("#hdr-music-v") : e.id === "mu-vol" ? $("#mu-vol-v") : e.id === "mu-now-vol" ? $("#mu-now-vol-v") : e.dataset.pct ? e.parentElement.querySelector(".sv") : null; if (o) o.textContent = v + "%"; });
}
// A music frame (pushed by the server on player change) or a status read.
function onMusicPlayer(p, vmax) {
  if (!p) return;
  const h = $("#hdr-music");
  if (h) { if (vmax) h.max = vmax; h.disabled = !p.connected || p.volume < 0; if (p.volume < 0) $("#hdr-music-v").textContent = "—"; }
  if (p.volume >= 0) ctlServer("music", p.volume);
}
// Header faders.
bindSynthCtl($("#master"), "#master-v");
bindMusicCtl($("#hdr-music"));

// ------------------------------------------------------------------ router
$("#nav").addEventListener("click", (e) => { const a = e.target.closest("a[data-view]"); if (a) { location.hash = a.dataset.view; } });
window.addEventListener("hashchange", () => {
  if (typeof radioHashRedirect === "function" && radioHashRedirect(false)) return;
  S.view = location.hash.slice(1) || "music";
  render();
});

const VIEW_TITLE = { play: "Play", listen: "Listen", music: "Music", radio: "Radio", record: "Record", setup: "Set up", overview: "System", sounds: "Sounds & apps", midimap: "Scene MIDI map", scenes: "Scenes", signals: "Patch panel", devices: "Devices", firmware: "Firmware", eq: "Output chain", settings: "Settings", fabric: "Signal fabric" };
// Views reached from inside another view: the nav highlights the parent, and the page shows a way back.
const PARENT = { overview: "settings", signals: "settings", setup: "settings", scenes: "sounds", midimap: "sounds", eq: "settings", fabric: "settings" };
function render() {
  // Console apps own sub-routes under their page ("#spoken/item/…"); the nav highlights the page.
  const navView = PARENT[S.view] || (S.view.includes("/") ? S.view.split("/")[0] : S.view);
  // The page decides which header controls make sense (the Synth slider is hidden on players).
  document.body.dataset.view = navView;
  $$("#nav a").forEach((a) => { const on = a.dataset.view === navView; a.classList.toggle("on", on); if (on) a.setAttribute("aria-current", "page"); else a.removeAttribute("aria-current"); });
  document.title = `${VIEW_TITLE[S.view] || VIEW_TITLE[navView] || "Overview"} · ${PRODUCT} · ${(S.info && S.info.device) || "Trillium Base"}`;
  const views = { play: renderPlay, listen: renderListen, music: renderMusic, radio: renderRadio, record: renderRecord, setup: renderSetup, overview: renderOverview, sounds: renderSounds, midimap: renderMidiMap, scenes: renderScenes, signals: renderSignals, devices: renderDevices, firmware: renderFirmware, eq: renderEq, settings: renderSettings, fabric: renderFabric };
  const app = APPS.list.find((a) => a.page === navView && a.enabled);
  if (app && !views[S.view]) {
    if (APPS.pages[navView]) guardView(S.view, () => APPS.pages[navView](S.view.slice(navView.length + 1)));
    else $("#main").innerHTML = head(app.nav, "Loading…");
    return;
  }
  guardView(S.view, views[S.view] || renderPlay);
}

// Error boundary per page: a view that throws or rejects shows an inline notice with Retry
// (and a link to /recovery) above whatever it managed to draw; nav, header and Settings stay live.
function guardView(name, fn) {
  const oops = (e) => viewError(name, e);
  try { const r = fn(); if (r && typeof r.then === "function") r.catch(oops); } catch (e) { oops(e); }
}
function viewError(name, e) {
  if (S.view !== name || (e && e.message === "unauthorized")) return;
  console.error(e);
  const main = $("#main");
  $$(".view-error", main).forEach((x) => x.remove());
  const box = document.createElement("div");
  box.className = "card view-error";
  box.setAttribute("role", "alert");
  box.innerHTML = '<b>This page hit a problem</b><div class="muted small"></div><div class="row tight"><button class="btn small" type="button">Retry</button><a class="small" href="/recovery">Recovery page</a></div>';
  box.querySelector(".muted").textContent = (e && e.message) || String(e);
  box.querySelector("button").addEventListener("click", () => render());
  main.prepend(box);
}
window.addEventListener("unhandledrejection", (ev) => {
  const m = ev.reason && ev.reason.message;
  if (m && m !== "unauthorized") toast(m, true);
});

// Accessibility pass over whatever a view just rendered: label the controls the views
// build as plain markup, and make clickable rows reachable and operable from the keyboard.
let uid = 0, a11yTimer = 0;
const ROW_SEL = ".slot, .bank, .wt, .preset, .akwf-groups > div, .akwf-files > div, td.cell";
const SCROLL_SEL = ".tbl-scroll, .api-list, .banks, .monitor, .wt-grid, .akwf-groups, .akwf-files";
function a11y(root) {
  $$(".field", root).forEach((f) => {
    const lab = f.querySelector(":scope > label:not([for])"), ctl = f.querySelector("input, select, textarea");
    if (lab && ctl) { if (!ctl.id) ctl.id = "f" + (++uid); lab.htmlFor = ctl.id; }
  });
  $$("label.switch input:not([aria-label])", root).forEach((i) => {
    let name = "";
    if (i.dataset.svc) { const td = i.closest("tr") && i.closest("tr").firstElementChild; name = td ? td.textContent.trim() : ""; }
    if (!name) { const h = i.closest(".card-head") && i.closest(".card-head").querySelector("h3"); name = h ? h.textContent.trim() : ""; }
    if (!name) { const fl = i.closest(".field") && i.closest(".field").querySelector("label:not(.switch)"); name = fl ? fl.textContent.trim() : ""; }
    if (!name) { const nx = i.closest("label.switch").nextElementSibling; name = nx ? nx.textContent.trim() : ""; }
    if (!name) { const pv = i.closest("label.switch").previousElementSibling; name = pv ? pv.textContent.trim() : ""; }
    if (name) i.setAttribute("aria-label", name);
  });
  // Rows that hold their own button (a play button) stay plain focusable rows; the rest act as buttons.
  $$(ROW_SEL, root).forEach((el) => { if (!el.hasAttribute("tabindex")) { el.setAttribute("tabindex", "0"); if (!el.querySelector("button, input, select, a")) el.setAttribute("role", "button"); } });
  $$(SCROLL_SEL + ", .card", root).forEach((el) => {
    if (el.hasAttribute("tabindex") || (el.scrollHeight <= el.clientHeight + 1 && el.scrollWidth <= el.clientWidth + 1)) return;
    el.setAttribute("tabindex", "0"); // keyboard users can scroll it with the arrow keys
  });
  $$("[title]:is(input, select, button, textarea):not([aria-label])", root).forEach((el) => { if (!(el.labels && el.labels.length) && !el.textContent.trim()) el.setAttribute("aria-label", el.title); });
  $$("input:not([aria-label]):not([type=hidden])", root).forEach((el) => { if (!(el.labels && el.labels.length) && el.title) el.setAttribute("aria-label", el.title); });
  $$(".param", root).forEach((p) => { const i = p.querySelector("input:not([aria-label])"), l = p.querySelector(".lbl"); if (i && l) i.setAttribute("aria-label", l.textContent.trim()); });
  $$(".card-head h3", root).forEach((h) => h.setAttribute("aria-level", "2")); // sections under the page's h1
  $$("th:empty", root).forEach((th) => { th.innerHTML = `<span class="sr">${th.cellIndex === th.parentElement.children.length - 1 ? "Actions" : "Status"}</span>`; });
  $$("select:not([aria-label]):not([id])", root).forEach((el) => { const t = el.title || el.closest("td") && el.closest("table").querySelectorAll("th")[el.closest("td").cellIndex]; if (t) el.setAttribute("aria-label", typeof t === "string" ? t : t.textContent.trim()); });
  $$("input.input:not([aria-label]):not([id])", root).forEach((el) => { const th = el.closest("td") && el.closest("table").querySelectorAll("th")[el.closest("td").cellIndex]; if (th) el.setAttribute("aria-label", th.textContent.trim()); });
}
new MutationObserver(() => { if (!a11yTimer) a11yTimer = setTimeout(() => { a11yTimer = 0; a11y($("#main")); }, 120); }).observe($("#main"), { childList: true, subtree: true });
$("#main").addEventListener("keydown", (e) => {
  const el = e.target;
  if ((e.key === "Enter" || e.key === " ") && el.matches && el.matches(ROW_SEL)) { e.preventDefault(); el.click(); }
});

// Scene TOML uses [[slot]] / [[route]]; the UI works with plural names.
function norm(sc) { sc.slots = sc.slot || []; sc.routes = sc.route || []; return sc; }

async function refreshScene() {
  try { const r = await get("/scene"); S.scene = norm(r.scene); S.dirty = r.dirty; S.inputs = r.midi_inputs; S.devices = r.devices || []; } catch (e) { fail(e); }
}

function head(title, sub, right = "") {
  const up = PARENT[S.view];
  const crumb = up ? `<a class="crumb" href="#${up}">‹ ${esc(VIEW_TITLE[up])}</a>` : "";
  return `<div class="page-head"><div>${crumb}<h1>${esc(title)}</h1>${sub ? `<div class="sub">${sub}</div>` : ""}</div><div class="spacer"></div>${right}</div>`;
}

// ------------------------------------------------------------------ fabric (additive view)
const FB = { timer: null };
async function renderFabric() {
  let f;
  try { f = await get("/fabric"); } catch (e) { fail(e); return; }
  if (S.view !== "fabric") return;
  const t = (rows, cols) => '<div class="tbl-scroll"><table><thead><tr>' + cols.map((c) => "<th>" + esc(c) + "</th>").join("") + "</tr></thead><tbody>" + (rows.length ? rows.join("") : '<tr><td colspan="' + cols.length + '" class="muted">None</td></tr>') + "</tbody></table></div>";
  const tr = (cells) => "<tr>" + cells.map((c) => "<td>" + esc(c == null ? "" : String(c)) + "</td>").join("") + "</tr>";
  const oLabel = {}; (f.origins || []).forEach((o) => (oLabel[o.id] = o.label || o.id));
  const dLabel = {}; (f.destinations || []).forEach((d) => (dLabel[d.name] = d.label || d.name));
  const orphans = f.orphans || [];
  const html = head("Signal fabric", "Every source, every destination and the links between them.", '<button class="btn" id="fb-reconcile"' + (orphans.length ? "" : " disabled") + ">Reconcile</button>")
    + '<div class="card"><h3>Sources</h3>' + t((f.origins || []).map((o) => tr([o.kind, o.label, o.state, (o.tags || []).join(" "), (o.targets || []).map((x) => dLabel[x] || x).join(", "), o.pipewire_node])), ["Kind", "Source", "State", "Tags", "Plays on", "Node"]) + "</div>"
    + '<div class="card"><h3>Destinations</h3>' + t((f.destinations || []).map((d) => tr([d.kind, d.label, d.health, d.owner || "", d.mode])), ["Kind", "Destination", "Health", "Owner", "Mode"]) + "</div>"
    + '<div class="card"><h3>Links</h3>' + t((f.links || []).map((l) => tr([oLabel[l.origin] || l.origin, dLabel[l.destination] || l.destination, l.tracked ? "yes" : "no (orphan)"])), ["From", "To", "Tracked"]) + "</div>"
    + '<div class="card"><h3>Orphans</h3>' + t(orphans.map((o) => tr([o.what, oLabel[o.origin] || o.origin, o.destination ? (dLabel[o.destination] || o.destination) : "", o.action, o.detail])), ["What", "From", "To", "Fix", "Detail"]) + "</div>";
  const root = $("#main");
  if (root) root.innerHTML = html;
  const b = $("#fb-reconcile");
  if (b) b.onclick = async () => { b.disabled = true; try { const r = await post("/fabric/reconcile"); toast("Reconciled: " + (r.actions || []).length + " action(s)"); renderFabric(); } catch (e) { fail(e); b.disabled = false; } };
  clearInterval(FB.timer);
  FB.timer = setInterval(() => { if (S.view !== "fabric") { clearInterval(FB.timer); FB.timer = null; return; } if (!document.hidden) renderFabric(); }, 3000);
}

// ------------------------------------------------------------------ overview
function renderOverview() {
  const s = S.sys;
  if (!s) { $("#main").innerHTML = head("System") + `<div class="empty-state">Waiting for the device…</div>`; return; }
  const b = s.backend;
  const cores = (s.cores || []).map((c) => `<div class="b"><i style="height:${Math.min(100, c).toFixed(0)}%"></i></div>`).join("");
  const coreLbl = (s.cores || []).map((c, i) => `<span>${i === 3 ? "cpu3·rt" : "cpu" + i} ${c.toFixed(0)}%</span>`).join("");
  const svc = (s.services || []).map((x) => `
    <tr>
      <td><span class="dot ${x.active ? "ok" : ""}" style="display:inline-block;margin-right:8px"></span>${esc(x.name)}</td>
      <td class="muted small">${esc(x.ports)}</td>
      <td><span class="badge ${x.severity}" title="${esc(x.risk)}">${x.severity}</span></td>
      <td style="text-align:right">${x.installed === false
        ? `<span class="muted small" title="${esc(x.how)}">not installed</span>`
        : x.control === "console"
        ? `<label class="switch" title="${esc(x.risk)}"><input type="checkbox" data-svc="${x.id}" ${x.active ? "checked" : ""}><span></span></label>`
        : x.id === "tbase-console" ? `<span class="muted small" title="${esc(x.how)}">on · access path</span>`
        : `<span class="muted small mono" title="${esc(x.how)}">${x.active ? "on" : "off"}</span>`}</td>
    </tr>`).join("");
  const ports = (s.listening || []).map((p) => `<tr><td class="mono">${p.proto}</td><td class="num">${p.port}</td><td>${p.scope}</td><td>${p.service === "undeclared" ? `<span class="badge caution">undeclared</span>` : esc(p.service)}</td></tr>`).join("");
  const usb = (s.usb || []).map((u) => `<tr><td>${esc(u.product || u.id)}</td><td class="muted">${esc(u.vendor)}</td><td class="mono small">${u.id}</td><td>${u.midi ? `<span class="badge ok">MIDI</span>` : u.audio ? `<span class="badge">audio</span>` : ""}</td></tr>`).join("") || `<tr><td class="empty" colspan="4">No USB devices connected.</td></tr>`;
  const inputs = (S.inputs || []).filter((i) => i.slot !== 9).map((i) => {
    const who = i.device ? `<span class="badge ok">${esc(i.device)}</span> ` : "";
    const ident = i.identity ? `<div class="mono small muted">${esc(i.identity)}${i.rule ? " · matched by " + esc(i.rule) : ""}</div>` : "";
    if (i.slot == null) return `<tr class="muted"><td><span class="act"></span>${who}${esc(i.label)}${ident}<div class="small">${esc(i.skipped)}</div></td><td class="mono small">not connected</td><td class="num">—</td></tr>`;
    return `<tr><td><span class="act" data-port="${i.slot}"></span>${who}${esc(i.label)}${ident}</td><td class="mono small muted">${i.slot === 0 ? `${(S.info && S.info.synth) || "Trillium Synth"}:midi_in` : i.slot === 8 ? "web keyboard" : "in " + i.slot}</td><td class="num">${i.events}</td></tr>`;
  }).join("");
  const ev = (s.events || []).map((e) => `<div><span class="t">${e.time}</span><span>${e.level}</span><span></span><span>${esc(e.text)}</span></div>`).join("");
  const rec = s.recording;
  $("#main").innerHTML = head("System", `${esc((S.info && S.info.device) || "Trillium Base")} · ${esc(s.hostname)}.local · ${esc((s.addresses || []).filter((a) => !a.includes(":")).join(" · "))} · port ${s.port}`) + `
  <div class="grid g4">
    <div class="card">
      <div class="card-head"><h3>Machine</h3></div>
      <div class="stats"><div class="stat"><div class="big">${s.temp_c != null ? s.temp_c.toFixed(1) : "—"}<small>°C</small></div><div class="lbl">SoC</div></div>
      <div class="stat"><div class="big">${s.mem_pct.toFixed(0)}<small>%</small></div><div class="lbl">Memory</div></div></div>
      <div class="bars">${cores}</div><div class="bars-lbl">${coreLbl}</div>
      <div class="kv" style="margin-top:10px"><span class="k">Load</span><span class="v">${esc(s.load)}</span><span class="k">Uptime</span><span class="v">${fmtUptime(s.uptime_s)}</span></div>
    </div>
    <div class="card">
      <div class="card-head"><h3>Audio</h3></div>
      <div class="stats"><div class="stat"><div class="big">${(b.latency_ms || 0).toFixed(2)}<small>ms</small></div><div class="lbl">Period</div></div>
      <div class="stat"><div class="big">${(b.sample_rate / 1000).toFixed(0)}<small>kHz</small></div><div class="lbl">Rate</div></div></div>
      <div class="kv">
        <span class="k">Backend</span><span class="v">${esc(b.name)}</span>
        <span class="k">Buffer</span><span class="v">${b.buffer} frames</span>
        <span class="k">Audio thread</span><span class="v">${b.pinned === 1 ? "CPU 3" : b.pinned === 0 ? "not started" : "unpinned"} · ${b.policy}${b.rt_prio ? " " + b.rt_prio : ""}</span>
        <span class="k">DAC sink</span><span class="v">${s.dac ? esc(s.dac.state.toLowerCase() + " · " + s.dac.format) : "not found"}</span>
        <span class="k">Limiter</span><span class="v" id="lim-v">—</span>
        <span class="k">Watchdog</span><span class="v">${s.watchdog.enabled ? "on" : "off"}${s.watchdog.last_action ? " · last " + esc(s.watchdog.last_action.slice(11, 19)) : ""}</span>
      </div>
    </div>
    <div class="card span2">
      <div class="card-head"><h3>Services</h3><span class="spacer"></span><span class="muted small">Risk notes show on hover and when switched</span></div>
      <table><tbody>${svc}</tbody></table>
    </div>
    <div class="card">
      <div class="card-head"><h3>MIDI inputs</h3></div>
      <table><tbody>${inputs}</tbody></table>
    </div>
    <div class="card">
      <div class="card-head"><h3>Recording</h3><span class="spacer"></span><a class="muted small" href="#settings">Settings</a></div>
      <div class="kv">
        <span class="k">Local</span><span class="v">${rec.enabled ? "allowed" : "off"}</span>
        <span class="k">Free</span><span class="v">${rec.free_mb != null ? (rec.free_mb / 1024).toFixed(1) + " GB" : "—"}</span>
        <span class="k">Not filed</span><span class="v">${rec.unfiled}${rec.oldest_unfiled_hours != null ? " · oldest " + rec.oldest_unfiled_hours.toFixed(0) + " h" : ""}</span>
        <span class="k">NAS archive</span><span class="v">${esc(s.archive.state)}</span>
      </div>
      ${rec.warn ? `<div class="risk caution" style="margin-top:10px"><b>!</b> ${rec.unfiled} recording(s) exist only on this device. File them to the NAS Archive.</div>` : ""}
    </div>
    <div class="card span2">
      <div class="card-head"><h3>Listening ports</h3><span class="spacer"></span><span class="muted small">From the kernel; anything undeclared is flagged</span></div>
      <div class="tbl-scroll"><table><thead><tr><th>Proto</th><th class="num">Port</th><th>Scope</th><th>Owner</th></tr></thead><tbody>${ports}</tbody></table></div>
    </div>
    <div class="card span2">
      <div class="card-head"><h3>USB devices</h3></div>
      <table><tbody>${usb}</tbody></table>
    </div>
    <div class="card span2">
      <div class="card-head"><h3>Version</h3></div>
      <div id="ov-versions"><div class="muted small">Loading…</div></div>
    </div>
    <div class="card span2">
      <div class="card-head"><h3>Storage</h3><span class="spacer"></span><span class="muted small">lsblk · temperature where the drive reports it</span></div>
      <div id="ov-storage" class="tbl-scroll"><div class="muted small">Loading…</div></div>
    </div>
    <div class="card span2">
      <div class="card-head"><h3>Events</h3></div>
      <div class="monitor">${ev}</div>
    </div>
  </div>`;
  $$("[data-svc]").forEach((el) => el.addEventListener("change", async (e) => {
    const on = e.target.checked;
    const x = s.services.find((v) => v.id === e.target.dataset.svc);
    let confirm = "";
    if (x.kind === "access" && !on) {
      confirm = await dialog({
        title: `Turn off ${x.name}?`,
        body: `<p>${esc(x.name)} is a remote access path. The console stays on, so you can still get in from this page, but if the console stops too, the only way back in is a local monitor and keyboard, or editing the SD card.</p><p>Type <b class="mono">turn off ssh</b> to confirm.</p>`,
        typed: "turn off ssh", ok: "Turn off",
      });
      if (confirm == null) { e.target.checked = !on; return; }
    } else if (on && x.id !== "tbase-synth") {
      const go = await dialog({ title: `Turn on ${x.name}?`, body: `<p>${esc(x.risk)}</p><p class="muted small">Ports: ${esc(x.ports)}</p>`, ok: "Turn on" });
      if (go == null) { e.target.checked = !on; return; }
    }
    e.target.disabled = true;
    try {
      const r = await post(`/services/${x.id}`, { on, confirm });
      toast((on ? "On. " : "Off. ") + (r.message || x.risk));
    } catch (err) { fail(err); e.target.checked = !on; }
    e.target.disabled = false;
  }));
  loadOverviewExtras();
}

// Version and storage panels load once per visit (slow-changing, a few subprocesses).
async function loadOverviewExtras() {
  try {
    if (!S.ovx || Date.now() - S.ovx.t > 60000) {
      if (S.ovxBusy) return; S.ovxBusy = true;
      try { const [v, st, sd] = await Promise.all([get("/versions"), get("/storage"), get("/system/drives").catch(() => null)]); S.ovx = { t: Date.now(), v, st, sd }; } finally { S.ovxBusy = false; }
    }
    const { v, st, sd } = S.ovx;
    const sysd = new Map(((sd && sd.drives) || []).map((d) => [d.name, d]));
    const vEl = $("#ov-versions"), sEl = $("#ov-storage");
    if (vEl) vEl.innerHTML = `<div class="kv">
      <span class="k">Console</span><span class="v">${esc(v.console.name)} ${esc(v.console.version)} · <span class="mono">${esc(v.console.commit)}</span></span>
      <span class="k">Model</span><span class="v">${esc(v.model || "—")}</span>
      <span class="k">OS</span><span class="v">${esc(v.os || "—")}</span>
      <span class="k">Kernel</span><span class="v mono small">${esc(v.kernel || "—")}</span>
      <span class="k">PipeWire</span><span class="v">${esc(v.pipewire || "—")}</span>
      <span class="k">Firmware</span><span class="v small">${esc(v.firmware || "—")}</span>
      <span class="k">Bootloader</span><span class="v small">${esc(v.bootloader || "—")}</span>
      <span class="k">Device id</span><span class="v mono small">${esc(v.device_id)}</span></div>`;
    const gib = (b) => b == null ? "—" : b >= 1e12 ? (b / 1e12).toFixed(2) + " TB" : (b / 1e9).toFixed(1) + " GB";
    const rows = [];
    for (const d of st.blockdevices || []) {
      const x = sysd.get(d.name), xv = x && SYSD_VERDICT[(x.verdict || {}).state];
      const setup = x && x.medium === "nvme" && SYSD_INSTALLABLE.includes((x.verdict || {}).state)
        ? ` <a href="#settings" class="small" data-goto-sysd>Set up as system drive…</a>` : "";
      rows.push(`<tr><td><b>${esc(d.kind)}</b> <span class="mono small muted">${esc(d.name)}</span>${xv ? ` <span class="badge ${xv[0]}">${xv[1]}</span>` : ""}${d.model ? `<div class="small muted">${esc(d.model)}</div>` : ""}${setup}</td><td class="num">${gib(+d.size)}</td><td colspan="4"></td><td class="num">${d.temp_c != null ? d.temp_c.toFixed(0) + " °C" : ""}</td></tr>`);
      for (const p of (d.children || []).concat(d.mountpoint ? [d] : [])) {
        const used = p.fsused != null ? +p.fsused : null, size = p.fssize != null ? +p.fssize : null;
        const pct = used != null && size ? used / size * 100 : null;
        const role = SYSD_PART_ROLE[p.label];
        rows.push(`<tr class="sub"><td class="mono small">${esc(p.name)}${p.label ? ` <span class="muted">${esc(p.label)}</span>` : ""}${role ? `<div class="small muted" style="font-family:inherit">${role}</div>` : ""}</td><td class="num">${gib(+p.size)}</td>
          <td class="num">${gib(used)}</td><td class="num">${gib(p.fsavail != null ? +p.fsavail : null)}</td>
          <td>${pct != null ? `<div class="meter-bar ${pct > 90 ? "hot" : ""}"><i style="width:${pct.toFixed(0)}%"></i></div><span class="small">${pct.toFixed(0)}%</span>` : `<span class="muted small">not mounted</span>`}</td>
          <td class="small">${esc(p.fstype || "")} ${p.mountpoint ? `<span class="mono muted">${esc(p.mountpoint)}</span>` : ""}</td><td></td></tr>`);
      }
    }
    if (sEl) sEl.onclick = (e) => { if (e.target.closest("[data-goto-sysd]")) gotoSystemDrive(); };
    if (sEl) sEl.innerHTML = `<table class="storage"><thead><tr><th>Device</th><th class="num">Size</th><th class="num">Used</th><th class="num">Free</th><th>Use</th><th>Filesystem · mount</th><th class="num">Temp</th></tr></thead><tbody>${rows.join("") || `<tr><td class="empty" colspan="7">No disks found.</td></tr>`}</tbody></table>`;
  } catch (e) { /* panels stay as placeholders */ }
}

// Modal dialog. Resolves to the typed text (or "") on OK, null on cancel.
function dialog({ title, body, typed = "", ok = "OK" }) {
  return new Promise((resolve) => {
    const d = document.createElement("dialog");
    d.className = "dlg";
    d.innerHTML = `<h3>${esc(title)}</h3><div class="dlg-body">${body}</div>${typed ? `<input class="input mono" id="dlg-typed" autocomplete="off" placeholder="${esc(typed)}">` : ""}
      <div class="row" style="justify-content:flex-end;margin-top:14px"><button class="btn ghost" data-x="cancel">Cancel</button><button class="btn" data-x="ok" ${typed ? "disabled" : ""}>${esc(ok)}</button></div>`;
    document.body.appendChild(d);
    const okb = $('[data-x="ok"]', d), inp = $("#dlg-typed", d);
    if (inp) inp.addEventListener("input", () => { okb.disabled = inp.value.trim().toLowerCase() !== typed; });
    const done = (v) => { d.close(); d.remove(); resolve(v); };
    okb.addEventListener("click", () => done(inp ? inp.value.trim() : ""));
    $('[data-x="cancel"]', d).addEventListener("click", () => done(null));
    d.addEventListener("cancel", () => done(null));
    d.showModal();
    (inp || okb).focus();
  });
}
// Styled replacements for the browser's confirm() and prompt(): true/false and text/null.
const ask = async (title, body, ok = "OK") => (await dialog({ title, body: `<p>${body}</p>`, ok })) !== null;
function askText(title, body, value = "", ok = "OK") {
  return new Promise((resolve) => {
    const d = document.createElement("dialog");
    d.className = "dlg";
    d.innerHTML = `<h3>${esc(title)}</h3><form method="dialog"><div class="dlg-body"><p>${body}</p></div><input class="input" id="dlg-text" autocomplete="off" aria-label="${esc(title)}" value="${esc(value)}">
      <div class="row" style="justify-content:flex-end;margin-top:14px"><button class="btn ghost" type="button" data-x="cancel">Cancel</button><button class="btn primary" type="submit" data-x="ok">${esc(ok)}</button></div></form>`;
    document.body.appendChild(d);
    const inp = $("#dlg-text", d);
    const done = (v) => { d.close(); d.remove(); resolve(v); };
    $("form", d).addEventListener("submit", (e) => { e.preventDefault(); const v = inp.value.trim(); done(v || null); });
    $('[data-x="cancel"]', d).addEventListener("click", () => done(null));
    d.addEventListener("cancel", () => done(null));
    d.showModal(); inp.focus(); inp.select();
  });
}
const fmtUptime = (s) => s < 3600 ? `${Math.floor(s / 60)} min` : `${Math.floor(s / 3600)} h ${Math.floor(s % 3600 / 60)} min`;

// ------------------------------------------------------------------ sounds
function slotById(id) { return S.scene.slots.find((s) => s.id === id); }
function defaultSlot(id) { return { id, name: "Init " + id, table: "", sound: { enabled: true, wave: "saw", pulse_width: 0.5, pwm_mod: 0.3, octave: 0, detune_cents: 0, level_db: -6, pan: 0, vel_to_amp: 0.8, amp_env: { a: 0.01, d: 0.3, s: 0.7, r: 0.4 }, filter: { enabled: true, cutoff_hz: 4000, resonance: 0.15, env_amount: 1.5, key_track: 0.5, vel_amount: 1.0 }, filter_env: { a: 0.005, d: 0.4, s: 0.2, r: 0.4 } } }; }

const P = (key, label, min, max, step, fmt, scale) => ({ key, label, min, max, step, fmt, scale });
const OSC_PARAMS = [P("octave", "Octave", -3, 3, 1, (v) => (v > 0 ? "+" : "") + v), P("detune_cents", "Detune", -100, 100, 1, (v) => v + " ct"), P("level_db", "Level", -40, 0, 0.5, (v) => v.toFixed(1) + " dB"), P("pan", "Pan", -1, 1, 0.01, (v) => v === 0 ? "C" : (v < 0 ? "L" : "R") + Math.abs(v * 100).toFixed(0)), P("vel_to_amp", "Velocity", 0, 1, 0.01, (v) => (v * 100).toFixed(0) + "%")];
const PW_PARAMS = [P("pulse_width", "Pulse width", 0.02, 0.98, 0.01, (v) => (v * 100).toFixed(0) + "%"), P("pwm_mod", "Mod wheel → PW", 0, 0.5, 0.01, (v) => (v * 100).toFixed(0) + "%")];
const ENV_PARAMS = [P("a", "Attack", 0.0005, 10, 0, fmtSec, "log"), P("d", "Decay", 0.001, 10, 0, fmtSec, "log"), P("s", "Sustain", 0, 1, 0.01, (v) => (v * 100).toFixed(0) + "%"), P("r", "Release", 0.003, 15, 0, fmtSec, "log")];
const FLT_PARAMS = [P("cutoff_hz", "Cutoff", 20, 20000, 0, (v) => v >= 1000 ? (v / 1000).toFixed(2) + " kHz" : v.toFixed(0) + " Hz", "log"), P("resonance", "Resonance", 0, 0.97, 0.01, (v) => v.toFixed(2)), P("env_amount", "Env → cutoff", -4, 6, 0.1, (v) => (v > 0 ? "+" : "") + v.toFixed(1) + " oct"), P("key_track", "Key track", 0, 1, 0.01, (v) => (v * 100).toFixed(0) + "%"), P("vel_amount", "Vel → cutoff", 0, 4, 0.1, (v) => v.toFixed(1) + " oct")];
const pct = (v) => (v * 100).toFixed(0) + "%";
const spct = (v) => (v > 0 ? "+" : "") + (v * 100).toFixed(0) + "%";
const WT_PARAMS = [P("position", "Position", 0, 1, 0.001, pct)];
const MOD_PARAMS = [P("pos_env", "Mod env → position", -1, 1, 0.01, spct), P("pos_lfo", "LFO → position", 0, 1, 0.01, pct), P("lfo_hz", "LFO rate", 0.05, 20, 0, (v) => v.toFixed(2) + " Hz", "log"), P("pos_mod", "Mod wheel → position", -1, 1, 0.01, spct)];
const WARP_PARAMS = [P("warp_amount", "Warp amount", -1, 1, 0.01, spct)];
const UNI_PARAMS = [P("unison", "Unison", 1, 3, 1, (v) => v === 1 ? "off" : v + " voices"), P("unison_detune", "Detune spread", 0, 50, 0.5, (v) => v.toFixed(1) + " ct"), P("drive", "Drive", 0, 1, 0.01, pct)];
const WARPS = ["none", "bend", "sync", "mirror", "asym", "fold"];
const ALL_SOUND_PARAMS = () => OSC_PARAMS.concat(PW_PARAMS, WT_PARAMS, MOD_PARAMS, WARP_PARAMS, UNI_PARAMS);
// Human names for AKWF folders come from data/akwf-catalog.json (edit that file, not code).
function wtInfo(group) {
  const c = S.cat && S.cat.groups[group];
  return c || { name: String(group || "").replace(/^AKWF_/, "").replace(/_/g, " "), tags: [], about: "" };
}
const waveNum = (f) => { const m = String(f).match(/(\d+)\.wav$/i); return m ? "#" + (+m[1]) : String(f).split("/").pop(); };
function isFav(k) { return S.fav.includes(k); }
function toggleFav(k) { S.fav = isFav(k) ? S.fav.filter((x) => x !== k) : S.fav.concat([k]); localStorage.setItem("tbase.fav", JSON.stringify(S.fav)); }
function fmtSec(v) { return v < 1 ? (v * 1000).toFixed(v < 0.01 ? 1 : 0) + " ms" : v.toFixed(2) + " s"; }
const toPos = (p, v) => p.scale === "log" ? Math.log(v / p.min) / Math.log(p.max / p.min) * 1000 : v;
const fromPos = (p, x) => p.scale === "log" ? p.min * Math.pow(p.max / p.min, x / 1000) : +x;

function paramHtml(group, p, v) {
  const min = p.scale === "log" ? 0 : p.min, max = p.scale === "log" ? 1000 : p.max, step = p.scale === "log" ? 1 : p.step;
  return `<div class="param"><div class="top-line"><span class="lbl">${p.label}</span><span class="val" data-val="${group}.${p.key}">${p.fmt(v)}</span></div>
    <input type="range" min="${min}" max="${max}" step="${step}" value="${toPos(p, v)}" data-p="${group}.${p.key}"></div>`;
}

function renderSoundsBase() {
  if (!S.scene) return;
  const ids = Array.from({ length: 16 }, (_, i) => i + 1);
  const list = ids.map((id) => {
    const s = slotById(id);
    return `<div class="slot ${id === S.selSlot ? "on" : ""} ${s ? "" : "empty"}" data-slot="${id}"><span class="num">${id}</span><span class="nm">${s ? esc(s.name) : "empty"}</span>${s ? `<span class="badge mono" title="${s.sound.wave === "table" && s.wavetable ? esc(wtInfo(s.wavetable).name) : ""}">${WAVE_LABEL[s.sound.wave] || s.sound.wave}</span>` : ""}</div>`;
  }).join("");
  const s = slotById(S.selSlot);
  let editor;
  if (!s) {
    editor = `<div class="card"><div class="empty-state">Slot ${S.selSlot} is empty.<br><br><button class="btn ghost" id="slot-new">Create sound in slot ${S.selSlot}</button></div></div>`;
  } else {
    const snd = s.sound;
    const used = S.scene.routes.filter((r) => r.slot === s.id && r.enabled).length;
    editor = `<div class="card" id="slot-editor">
      <div class="card-head"><input class="input" id="slot-name" value="${esc(s.name)}" title="${s.name_locked ? "Name set by hand" : "Named after its sound; type to set your own"}" style="font-family:var(--font-display);font-size:18px;width:260px">${s.name_locked ? `<button class="btn ghost small" id="slot-autoname" title="Name it after its sound again">Auto name</button>` : ""}
        <span class="spacer"></span>
        <span class="row tight muted small"><span>Enabled</span><label class="switch"><input type="checkbox" id="slot-en" aria-label="Sound enabled" ${snd.enabled ? "checked" : ""}><span></span></label></span>
        <button class="btn ghost small" data-play="slot:${s.id}" title="Play a short phrase">▶ Play</button>
        <button class="btn ghost small" id="slot-del">Remove</button>
      </div>
      <div class="row" style="margin-bottom:10px"><div class="seg" id="wave-seg">${WAVES.map((w) => `<button data-w="${w}" class="${snd.wave === w ? "on" : ""}">${WAVE_LABEL[w] || w}</button>`).join("")}</div>
        <span class="muted small">${snd.wave === "table" ? (s.wavetable ? `Wavetable: <b>${esc(wtInfo(s.wavetable).name)}</b> <span class="mono">${S.akwfFrames && S.akwfFrames.group === s.wavetable ? "· wave " + (Math.round(snd.position * (S.akwfFrames.frames.length - 1)) + 1) + " of " + S.akwfFrames.frames.length : ""}</span>` : s.table ? "Table: <span class='mono'>" + esc(s.table) + "</span>" : "Pick a wavetable from the browser →") : snd.wave === "sampler" ? (s.sample ? "Samples: <b>" + esc(bankTitle(s.sample)) + "</b>" : "Pick a sample bank or preset from the browser →") : ""}</span></div>
      <canvas class="wave" id="wave-cv" width="900" height="240"></canvas>
      <div class="params" style="margin-top:12px">${OSC_PARAMS.map((p) => paramHtml("sound", p, snd[p.key])).join("")}${snd.wave === "pulse" ? PW_PARAMS.map((p) => paramHtml("sound", p, snd[p.key])).join("") : ""}</div>
      ${snd.wave !== "sampler" ? `<div class="card deep" style="margin-top:14px"><div class="card-head"><h3>${snd.wave === "table" ? "Wavetable" : "Shape"}</h3><span class="spacer"></span>
          <div class="seg" id="warp-seg">${WARPS.map((w) => `<button data-warp="${w}" class="${(snd.warp || "none") === w ? "on" : ""}">${w}</button>`).join("")}</div></div>
        ${snd.wave === "table" && s.wavetable ? `<canvas class="stack" id="wt-stack" width="900" height="150"></canvas>` : ""}
        <div class="params">${snd.wave === "table" && s.wavetable ? WT_PARAMS.map((p) => paramHtml("sound", p, snd[p.key] ?? 0)).join("") : ""}${(snd.warp || "none") !== "none" ? WARP_PARAMS.map((p) => paramHtml("sound", p, snd[p.key] ?? 0)).join("") : ""}${UNI_PARAMS.map((p) => paramHtml("sound", p, snd[p.key] ?? (p.key === "unison" ? 1 : 0))).join("")}</div>
        ${snd.wave === "table" && s.wavetable ? `<div class="lbl" style="margin:10px 0 4px">Position modulation</div><div class="params">${MOD_PARAMS.map((p) => paramHtml("sound", p, snd[p.key] ?? (p.key === "lfo_hz" ? 0.5 : 0))).join("")}</div><div class="muted small">The mod envelope is the filter envelope; the LFO is a free-running sine per voice; the mod wheel is CC 1.</div>` : ""}
      </div>` : ""}
      <div class="grid g2" style="margin-top:14px">
        <div class="card deep"><div class="card-head"><h3>Amp envelope</h3></div><canvas class="env" id="env-amp" width="600" height="128"></canvas><div class="params" style="margin-top:8px">${ENV_PARAMS.map((p) => paramHtml("amp_env", p, snd.amp_env[p.key])).join("")}</div></div>
        <div class="card deep"><div class="card-head"><h3>Filter</h3><span class="spacer"></span><label class="switch"><input type="checkbox" id="flt-en" ${snd.filter.enabled ? "checked" : ""}><span></span></label></div>
          <div class="params">${FLT_PARAMS.map((p) => paramHtml("filter", p, snd.filter[p.key])).join("")}</div>
          <div class="lbl" style="margin:10px 0 4px">Filter envelope</div><div class="params">${ENV_PARAMS.map((p) => paramHtml("filter_env", p, snd.filter_env[p.key])).join("")}</div></div>
      </div>
      <div class="muted small" style="margin-top:10px">${used ? `Played by ${used} route(s) in the MIDI map.` : `No route plays this sound yet. Add one in <a href="#midimap">MIDI Map</a>, or use the keyboard in “Selected sound” mode.`}</div>
    </div>`;
  }
  const ak = S.akwf;
  let akHtml;
  if (!ak) akHtml = `<div class="muted">Loading…</div>`;
  else if (!ak.available) akHtml = `<div class="risk">AKWF library not found at <code>${esc(ak.root)}</code>. Run <code>scripts/fetch-akwf.sh</code> on the Pi.</div>`;
  else {
    const q = S.wtQuery.toLowerCase();
    const groups = ak.groups.map((g) => ({ ...g, info: wtInfo(g.name) }))
      .filter((g) => (!S.wtTag || (S.wtTag === "★" ? isFav(g.name) || S.fav.some((f) => f.startsWith(g.name + "/")) : g.info.tags.includes(S.wtTag))) && (!q || (g.info.name + " " + g.name + " " + g.info.tags.join(" ")).toLowerCase().includes(q)))
      .sort((x, y) => (isFav(y.name) - isFav(x.name)) || x.info.name.localeCompare(y.info.name));
    const tags = ["★"].concat((S.cat && S.cat.tags) || []);
    const fr = S.akwfFrames && S.akwfFrames.group === S.akwfGroup ? S.akwfFrames.frames : null;
    const inSlot = s && s.sound.wave === "table" && s.wavetable === S.akwfGroup;
    const cur = inSlot && fr ? Math.round((s.sound.position || 0) * (fr.length - 1)) : -1;
    akHtml = `<input class="input" id="wt-q" placeholder="Search names or tags" value="${esc(S.wtQuery)}" style="width:100%;margin-bottom:6px">
      <div class="tagrow">${tags.map((t) => `<button class="chip ${S.wtTag === t ? "on" : ""}" data-tag="${esc(t)}">${t === "★" ? "★ Favorites" : esc(t)}</button>`).join("")}</div>
      <div class="akwf-groups">${groups.map((g) => `<div data-g="${esc(g.name)}" class="${g.name === S.akwfGroup ? "sel" : ""}" title="${esc(g.info.about)}"><span><span class="fav ${isFav(g.name) ? "on" : ""}" data-fav="${esc(g.name)}">★</span>${esc(g.info.name)}<span class="muted small"> · ${esc(g.info.tags.join(", "))}</span></span><span class="mono muted small">${g.count}</span></div>`).join("") || `<div class="muted small">No match</div>`}</div>
      ${S.akwfGroup ? `<div class="card-head" style="margin-top:6px"><h3 style="text-transform:none">${esc(wtInfo(S.akwfGroup).name)}</h3><span class="spacer"></span><span class="mono muted small">${esc(S.akwfGroup)}</span></div>
        <div class="muted small" style="margin-bottom:6px">${esc(wtInfo(S.akwfGroup).about)} Click a wave to use the whole group as a wavetable at that position.</div>
        <canvas class="scope" id="wt-scope" width="560" height="120"></canvas>
        <div class="wt-grid">${fr ? fr.map((f, i) => `<div class="wt ${i === cur ? "sel" : ""}" data-wi="${i}" data-f="${esc(f.file)}" title="${esc(f.file.split("/").pop())}"><canvas data-thumb="${i}" width="96" height="40"></canvas><span class="mono small">${waveNum(f.file)}</span><span class="fav ${isFav(f.file) ? "on" : ""}" data-fav="${esc(f.file)}">★</span>${playBtn(`data-play="table:${esc(f.file)}"`)}</div>`).join("") : `<div class="muted small">Loading waves…</div>`}</div>` : `<div class="muted small">Pick a group to see its waves.</div>`}`;
  }
  const sm = S.samples, pr = S.presets;
  let smHtml;
  if (!sm || !pr) smHtml = `<div class="muted">Loading…</div>`;
  else if (!sm.available) smHtml = `<div class="risk">No sample banks installed at <code>${esc(sm.root)}</code>. On the device run <code>sh scripts/fetch-samples.sh</code> (CC0 FreePats banks and the VCSL drum kit, about 120 MiB).</div>`;
  else {
    const cats = {};
    sm.banks.forEach((b) => (cats[b.category] = cats[b.category] || []).push(b));
    const CAT = { keys: "Keys", "strings-and-plucked": "Strings and plucked", winds: "Winds", "mallets-and-bells": "Mallets and bells", drums: "Drums and percussion", synths: "Synths" };
    smHtml = `<div class="lbl" style="margin-bottom:6px">Presets</div>
      <div class="presets">${pr.presets.filter((p) => p.installed).map((p) => `<div class="preset" data-preset="${p.id}" title="Use in slot ${S.selSlot}"><span>${esc(p.name)}</span>${p.drum ? `<span class="badge">ch 10</span>` : ""}${playBtn(`data-play="preset:${p.id}"`)}</div>`).join("")}</div>
      <div class="banks">${Object.keys(CAT).filter((c) => cats[c]).map((c) => `<div class="lbl" style="margin:10px 0 4px">${CAT[c]}</div>` + cats[c].map((b) => `<div class="bank ${s && s.sample === b.id ? "sel" : ""}" data-bank="${esc(b.id)}" title="Use in slot ${S.selSlot}"><span>${esc(b.title)}${b.credit ? `<span class="credit">${esc(b.credit)}</span>` : ""}</span><span class="mono muted small">${(b.bytes / 1048576).toFixed(1)} MiB</span>${playBtn(`data-play="bank:${esc(b.id)}"`)}</div>`).join("")).join("")}</div>
      <div class="muted small" style="margin-top:8px">FreePats and VCSL are CC0 1.0${sm.banks.some((b) => b.credit) ? "; banks with a credit line are CC BY 4.0 and the credit goes with them" : ""}. Banks load into RAM on first use${sm.loaded_mib ? ` (${sm.loaded_mib.toFixed(0)} MiB loaded)` : ""}.</div>`;
  }
  const tab = S.browserTab;
  $("#main").innerHTML = head("Sounds & apps", `Sound slots for scene <b>${esc(S.scene.name)}</b>. Edits play live; save the scene in Scenes.`, `${outputSeg()}<button class="btn primary" id="save-now">Save scene</button>`) + `
  <div class="sounds ${tab === "akwf" ? "wide" : ""}">
    <div class="card"><div class="card-head"><h3>Slots</h3></div><div class="slotlist">${list}</div></div>
    ${editor}
    <div class="card"><div class="card-head"><div class="seg" id="tab-seg"><button data-t="samples" class="${tab === "samples" ? "on" : ""}">Samples</button><button data-t="akwf" class="${tab === "akwf" ? "on" : ""}">Wavetables</button></div><span class="spacer"></span><span class="badge">CC0</span></div>
      ${tab === "samples" ? smHtml : akHtml + `<div class="muted small" style="margin-top:8px">Adventure Kid Waveforms, single-cycle, CC0 1.0. Mipmapped on load.</div>`}</div>
  </div>`;
  bindSounds();
  if (s) { drawWave(); drawEnv("env-amp", s.sound.amp_env); }
  if (!S.akwf) get("/library/akwf").then((r) => { S.akwf = r; if (S.view === "sounds") renderSounds(); }).catch(fail);
  if (!S.samples) Promise.all([get("/library/samples"), get("/library/presets")]).then(([a, b]) => { S.samples = a; S.presets = b; if (S.view === "sounds") renderSounds(); }).catch(fail);
  if (!S.cat) fetch("/data/akwf-catalog.json").then((r) => r.json()).then((c) => { S.cat = c; if (S.view === "sounds") renderSounds(); }).catch(() => { S.cat = { groups: {}, tags: [] }; });
  if (!S.akwfGroup && s && s.wavetable) S.akwfGroup = s.wavetable;
  if (S.akwfGroup && (!S.akwfFrames || S.akwfFrames.group !== S.akwfGroup)) loadFrames(S.akwfGroup);
  drawWtViews(s);
  post("/audition", { slot: s ? s.id : 0 }).catch(() => {});
}

function bankTitle(id) { const b = S.samples && S.samples.banks.find((x) => x.id === id); return b ? b.title : id; }

async function applyPreset(body) {
  if (!S.selSlot) return toast("Select a sound slot first.");
  const id = S.selSlot;
  clearTimeout(timers.slot);
  setLoading(true, "Loading " + (body.preset ? body.preset : bankTitle(body.bank)) + "…");
  const job = pushChain.then(async () => {
    try {
      const r = await post(`/scene/slots/${id}/preset`, body);
      S.scene = norm(r.scene); S.dirty = r.dirty;
      setLoading(false);
      renderSounds();
      const s = slotById(id);
      if (s && s.sound.wave === "sampler") { if (S.prevSel) audition({ slot: id }); else toast(`${s.name} ready`); }
    } catch (e) { setLoading(false); fail(e); }
  });
  pushChain = job.catch(() => {});
  return job;
}
function setLoading(on, msg) {
  const ed = $("#slot-editor"); if (ed) ed.classList.toggle("loading", on);
  if (on && msg) toast(msg);
}

function bindSounds() {
  bindOutput(renderSounds);
  bindPlay($("#main"));
  $$("#tab-seg button").forEach((b) => b.addEventListener("click", () => { S.browserTab = b.dataset.t; localStorage.setItem("tbase.tab", S.browserTab); renderSounds(); }));
  $$("[data-preset]").forEach((el) => el.addEventListener("click", () => applyPreset({ preset: el.dataset.preset })));
  $$("[data-bank]").forEach((el) => el.addEventListener("click", () => applyPreset({ bank: el.dataset.bank })));
  $$(".slot").forEach((el) => el.addEventListener("click", () => {
    S.selSlot = +el.dataset.slot; renderSounds();
    if (S.prevSel && slotById(S.selSlot)) audition({ slot: S.selSlot });
  }));
  $("#save-now").addEventListener("click", () => saveScene(S.scene.name));
  const nw = $("#slot-new");
  if (nw) nw.addEventListener("click", () => pushSlot(defaultSlot(S.selSlot), true));
  const s = slotById(S.selSlot);
  if (!s) return bindAkwf(null);
  $("#slot-name").addEventListener("change", (e) => { s.name = e.target.value.trim(); s.name_locked = s.name !== ""; pushSlot(s, true); });
  const an = $("#slot-autoname"); if (an) an.addEventListener("click", () => { s.name = ""; s.name_locked = false; pushSlot(s, true); });
  $("#slot-en").addEventListener("change", (e) => { s.sound.enabled = e.target.checked; pushSlot(s); });
  $("#flt-en").addEventListener("change", (e) => { s.sound.filter.enabled = e.target.checked; pushSlot(s); });
  $("#slot-del").addEventListener("click", async () => { try { const r = await api("DELETE", `/scene/slots/${s.id}`); S.scene = norm(r.scene); renderSounds(); } catch (e) { fail(e); } });
  $$("#wave-seg button").forEach((b) => b.addEventListener("click", () => {
    const w = b.dataset.w;
    s.sound.wave = w;
    if (w === "table") { S.browserTab = "akwf"; if (!s.wavetable && S.akwfGroup) { s.wavetable = S.akwfGroup; s.table = ""; } }
    if (w === "sampler") S.browserTab = "samples";
    selectApply(s, w === "sampler" ? "Loading samples…" : "");
  }));
  $$("#warp-seg button").forEach((b) => b.addEventListener("click", () => { s.sound.warp = b.dataset.warp; if (s.sound.warp !== "none" && !s.sound.warp_amount) s.sound.warp_amount = 0.3; pushSlot(s, true); }));
  $$("input[data-p]").forEach((inp) => inp.addEventListener("input", () => {
    const [g, k] = inp.dataset.p.split(".");
    const list = g === "sound" ? ALL_SOUND_PARAMS() : g === "filter" ? FLT_PARAMS : ENV_PARAMS;
    const p = list.find((x) => x.key === k);
    const v = fromPos(p, +inp.value);
    const obj = g === "sound" ? s.sound : s.sound[g];
    obj[k] = v;
    $(`[data-val="${g}.${k}"]`).textContent = p.fmt(v);
    if (g === "amp_env") drawEnv("env-amp", s.sound.amp_env);
    if (g === "sound" && (k === "pulse_width")) drawWave();
    if (g === "sound" && k === "unison") obj[k] = Math.round(v);
    if (g === "sound" && k === "position") { drawWtViews(s); }
    debounce("slot", () => pushSlot(s), 80);
  }));
  bindAkwf(s);
}

async function loadFrames(group) {
  if (S.framesBusy === group) return; S.framesBusy = group;
  try { const r = await get(`/library/akwf/${encodeURIComponent(group)}/frames?points=64`); S.akwfFrames = { group, frames: r.frames }; } catch (e) { fail(e); }
  S.framesBusy = null;
  if (S.view === "sounds") renderSounds();
}

function drawTrace(cv, pts, color, lw = 1.5) {
  const c = cvCtx(cv), w = cv.width, h = cv.height;
  const peak = Math.max(0.001, ...pts.map(Math.abs));
  c.strokeStyle = color; c.lineWidth = lw; c.lineJoin = "round"; c.beginPath();
  pts.forEach((v, i) => { const x = i / (pts.length - 1) * w, y = h / 2 - v / peak * h * 0.42; i ? c.lineTo(x, y) : c.moveTo(x, y); });
  c.stroke();
}

// Thumbnails, the large scope, and a stacked (pseudo-3D) view of the whole table.
function drawWtViews(s) {
  const fr = S.akwfFrames && S.akwfFrames.group === S.akwfGroup ? S.akwfFrames.frames : null;
  if (fr) $$("canvas[data-thumb]").forEach((cv) => drawTrace(cv, fr[+cv.dataset.thumb].points, css("--text-2")));
  const scope = $("#wt-scope");
  if (scope && fr) {
    const inSlot = s && s.wavetable === S.akwfGroup;
    const i = S.hoverWave != null ? S.hoverWave : inSlot ? Math.round((s.sound.position || 0) * (fr.length - 1)) : 0;
    drawTrace(scope, fr[Math.min(i, fr.length - 1)].points, css("--text"), 2.5);
  }
  const st = $("#wt-stack");
  if (st && s && S.akwfFrames && S.akwfFrames.group === s.wavetable) {
    const f2 = S.akwfFrames.frames, c = cvCtx(st), w = st.width, h = st.height, n = f2.length;
    const cur = (s.sound.position || 0) * (n - 1);
    const dx = Math.min(4, 160 / n), dy = Math.min(2.2, 70 / n), ww = w - 40 - dx * n, hh = h * 0.42;
    const step = Math.max(1, Math.ceil(n / 40)), ci = Math.round(cur);
    for (let k = n - 1; k >= 0; k--) {
      if (k % step && k !== ci) continue;
      const ox = 20 + k * dx, oy = h - 30 - k * dy, pts = f2[k].points, peak = Math.max(0.001, ...pts.map(Math.abs));
      const on = Math.abs(k - cur) < 0.5;
      c.strokeStyle = on ? css("--text") : css("--line"); c.lineWidth = on ? 2.5 : 1; c.beginPath();
      pts.forEach((v, i) => { const x = ox + i / (pts.length - 1) * ww, y = oy - (v / peak) * hh * 0.5 - hh * 0.5; i ? c.lineTo(x, y) : c.moveTo(x, y); });
      c.stroke();
    }
  }
}

function bindAkwf(s) {
  const q = $("#wt-q");
  if (q) q.addEventListener("input", () => { S.wtQuery = q.value; debounce("wtq", () => { renderSounds(); const e = $("#wt-q"); if (e) { e.focus(); e.setSelectionRange(e.value.length, e.value.length); } }, 200); });
  $$("[data-tag]").forEach((b) => b.addEventListener("click", () => { S.wtTag = S.wtTag === b.dataset.tag ? "" : b.dataset.tag; renderSounds(); }));
  $$("[data-fav]").forEach((el) => el.addEventListener("click", (e) => { e.stopPropagation(); toggleFav(el.dataset.fav); renderSounds(); }));
  // Picking a group plays it: the slot becomes a wavetable on that group, at its first
  // audible wave (tbased picks the wave and position when table is empty).
  $$(".akwf-groups [data-g]").forEach((el) => el.addEventListener("click", () => {
    S.akwfGroup = el.dataset.g; S.hoverWave = null;
    if (!s) { if (!S.selSlot) return renderSounds(); s = defaultSlot(S.selSlot); }
    if (s.sound.wave === "table" && s.wavetable === S.akwfGroup) return renderSounds();
    s.sound.wave = "table"; s.wavetable = S.akwfGroup; s.table = "";
    selectApply(s);
  }));
  $$(".wt-grid [data-wi]").forEach((el) => {
    el.addEventListener("mouseenter", () => { S.hoverWave = +el.dataset.wi; drawWtViews(s); });
    el.addEventListener("mouseleave", () => { S.hoverWave = null; drawWtViews(s); });
    el.addEventListener("click", () => {
      if (!s) { if (!S.selSlot) return toast("Select a sound slot first."); s = defaultSlot(S.selSlot); }
      const n = S.akwfFrames.frames.length;
      s.sound.wave = "table"; s.wavetable = S.akwfGroup; s.table = el.dataset.f;
      s.sound.position = n > 1 ? +el.dataset.wi / (n - 1) : 0;
      selectApply(s);
    });
  });
}

// Slot updates go out one at a time, in order (a slider's debounced update can never land
// after a later selection). The body is taken when it is sent, and the fields tbased
// resolves (name, source, and position when it picked the wave) are copied back into the
// object the editor is bound to, so later edits build on the server's state.
let pushChain = Promise.resolve();
function pushSlot(s, rerender = false) {
  clearTimeout(timers.slot);
  const job = pushChain.then(async () => {
    const sentTable = s.table;
    try {
      const r = await put(`/scene/slots/${s.id}`, s);
      S.scene = norm(r.scene); S.dirty = r.dirty;
      const f = slotById(s.id);
      if (f) {
        Object.assign(s, { name: f.name, name_locked: !!f.name_locked, table: f.table, wavetable: f.wavetable, sample: f.sample });
        s.sound.wave = f.sound.wave;
        if (f.table !== sentTable) s.sound.position = f.sound.position;
        if (f.sound.wave === "table" && f.wavetable) S.akwfGroup = f.wavetable;
      }
      if (rerender) renderSounds(); else if (s.sound.wave === "table") drawWave();
      return f;
    } catch (e) { fail(e); return null; }
  });
  pushChain = job.catch(() => {});
  return job;
}
// A selection (type, group, wave, bank): apply it, read the slot back, then preview.
async function selectApply(s, loadingMsg = "") {
  const want = s.sound.wave;
  if (loadingMsg) setLoading(true, loadingMsg);
  const f = await pushSlot(s, true);
  setLoading(false);
  if (!f) return;
  if (f.sound.wave !== want) return toast(`Not applied: slot is ${f.sound.wave}`, true);
  if (S.prevSel) audition({ slot: f.id });
  else if (loadingMsg) toast(`${f.name} ready`);
}

function cvCtx(cv) { const c = cv.getContext("2d"); c.clearRect(0, 0, cv.width, cv.height); return c; }
function css(v) { return getComputedStyle(document.documentElement).getPropertyValue(v).trim(); }

async function drawWave() {
  const cv = $("#wave-cv"); if (!cv) return;
  let pts = [];
  try { pts = (await get(`/scene/slots/${S.selSlot}/wave?points=450`)).points; } catch (e) { return; }
  const c = cvCtx(cv), w = cv.width, h = cv.height;
  c.strokeStyle = css("--line"); c.lineWidth = 1;
  c.beginPath(); c.moveTo(0, h / 2); c.lineTo(w, h / 2); c.stroke();
  const peak = Math.max(1, ...pts.map(Math.abs));
  c.strokeStyle = css("--text"); c.lineWidth = 2.5; c.lineJoin = "round"; c.beginPath();
  pts.concat(pts).forEach((v, i) => { const x = i / (pts.length * 2 - 1) * w, y = h / 2 - v / peak * h * 0.42; i ? c.lineTo(x, y) : c.moveTo(x, y); });
  c.stroke();
}

function drawEnv(id, e) {
  const cv = document.getElementById(id); if (!cv) return;
  const c = cvCtx(cv), w = cv.width, h = cv.height, pad = 8;
  const hold = 0.25 * (e.a + e.d + e.r) + 0.1, total = e.a + e.d + hold + e.r;
  const X = (t) => pad + t / total * (w - 2 * pad), Y = (v) => h - pad - v * (h - 2 * pad);
  c.strokeStyle = css("--text-2"); c.lineWidth = 2; c.beginPath();
  c.moveTo(X(0), Y(0)); c.lineTo(X(e.a), Y(1)); c.lineTo(X(e.a + e.d), Y(e.s)); c.lineTo(X(e.a + e.d + hold), Y(e.s)); c.lineTo(X(total), Y(0)); c.stroke();
}

async function drawPreviews() {
  for (const cv of $$("canvas[data-prev]")) {
    try {
      const pts = (await get(`/library/preview?path=${encodeURIComponent(cv.dataset.prev)}&points=64`)).points;
      const c = cvCtx(cv), w = cv.width, h = cv.height;
      c.strokeStyle = css("--text-2"); c.lineWidth = 2; c.beginPath();
      pts.forEach((v, i) => { const x = i / (pts.length - 1) * w, y = h / 2 - v * h * 0.42; i ? c.lineTo(x, y) : c.moveTo(x, y); });
      c.stroke();
    } catch (e) { break; }
    if (S.view !== "sounds") break;
  }
}

// ------------------------------------------------------------------ MIDI map
function inputChoices() {
  const fixed = [{ v: "*", l: "Any input" }, { v: "console", l: "Web keyboard" }, { v: "virtual", l: "Virtual port (apps)" }]
    .concat((S.devices || []).map((d) => ({ v: "device:" + d.id, l: d.label + " (device)" })));
  const hw = (S.inputs || []).filter((i) => i.slot >= 1 && i.slot <= 7).map((i) => ({ v: `*${i.label}*`, l: i.label }));
  return fixed.concat(hw);
}

function renderMidiMap() {
  if (!S.scene) return;
  const sc = S.scene, slots = sc.slots;
  const rows = inputChoices();
  for (const r of sc.routes) if (!rows.some((x) => x.v === r.input)) rows.push({ v: r.input, l: r.input });
  const portOf = (v) => v === "console" ? 8 : v === "virtual" ? 0 : v === "*" ? null : v.startsWith("device:") ? ((S.inputs || []).find((i) => i.slot != null && i.device_id === v.slice(7)) || {}).slot : ((S.inputs || []).find((i) => `*${i.label}*` === v) || {}).slot;
  const matrix = `<table class="matrix"><thead><tr><th></th>${slots.map((s) => `<th class="col">${s.id} · ${esc(s.name)}</th>`).join("")}</tr></thead><tbody>
    ${rows.map((r) => `<tr><td class="src">${portOf(r.v) != null ? `<span class="act" data-port="${portOf(r.v)}"></span>` : `<span class="act"></span>`}${esc(r.l)}</td>
      ${slots.map((s) => {
        const rs = sc.routes.filter((x) => x.input === r.v && x.slot === s.id && x.enabled);
        const full = rs.some((x) => x.channel === 0 && x.note_lo === 0 && x.note_hi === 127 && x.transpose === 0);
        return `<td class="cell ${full ? "on" : rs.length ? "part" : ""}" data-in="${esc(r.v)}" data-slot="${s.id}" title="${rs.length ? rs.length + " route(s)" : "click to route"}"><i></i></td>`;
      }).join("")}</tr>`).join("")}
  </tbody></table>`;
  const slotOpts = (sel) => slots.map((s) => `<option value="${s.id}" ${s.id === sel ? "selected" : ""}>${s.id} · ${esc(s.name)}</option>`).join("");
  const inOpts = (sel) => rows.map((r) => `<option value="${esc(r.v)}" ${r.v === sel ? "selected" : ""}>${esc(r.l)}</option>`).join("");
  const chOpts = (sel) => `<option value="0" ${sel === 0 ? "selected" : ""}>omni</option>` + Array.from({ length: 16 }, (_, i) => `<option value="${i + 1}" ${sel === i + 1 ? "selected" : ""}>ch ${i + 1}</option>`).join("");
  const routes = sc.routes.map((r, i) => `<tr data-i="${i}">
    <td><label class="switch"><input type="checkbox" data-k="enabled" aria-label="Route enabled" ${r.enabled ? "checked" : ""}><span></span></label></td>
    <td><input class="input w-md" data-k="label" value="${esc(r.label)}" placeholder="label"></td>
    <td><select data-k="input">${inOpts(r.input)}</select></td>
    <td><select data-k="channel">${chOpts(r.channel)}</select></td>
    <td><input class="input mono w-sm" data-k="note_lo" value="${noteName(r.note_lo)}" title="lowest note (name or number)"></td>
    <td><input class="input mono w-sm" data-k="note_hi" value="${noteName(r.note_hi)}" title="highest note"></td>
    <td><input class="input mono w-sm" type="number" min="-48" max="48" data-k="transpose" value="${r.transpose}"></td>
    <td><input class="input mono w-sm" type="number" min="0" max="2" step="0.05" data-k="velocity_scale" value="${r.velocity_scale}"></td>
    <td class="nowrap"><select data-k="slot">${slotOpts(r.slot)}</select> ${playBtn(`data-play="slot:${r.slot}"`, "Play this sound")}</td>
    <td><div class="range-bar"><i style="left:${r.note_lo / 127 * 100}%;width:${Math.max(1, (r.note_hi - r.note_lo) / 127 * 100)}%"></i></div></td>
    <td><button class="btn ghost small" data-del="${i}">✕</button></td></tr>`).join("");
  // keyboard lanes: one lane per slot showing which notes reach it (splits and layers)
  const lanes = slots.map((s) => {
    const rs = sc.routes.filter((r) => r.enabled && r.slot === s.id);
    return `<div class="lane"><span class="small">${s.id} · ${esc(s.name)}</span><div class="bar">${rs.map((r, k) => `<i class="l${k % 3}" style="left:${r.note_lo / 127 * 100}%;width:${Math.max(0.8, (r.note_hi - r.note_lo + 1) / 128 * 100)}%" title="${esc(r.input)} ${r.channel ? "ch" + r.channel : "omni"} ${noteName(r.note_lo)}–${noteName(r.note_hi)}${r.transpose ? " " + (r.transpose > 0 ? "+" : "") + r.transpose : ""}"></i>`).join("")}</div></div>`;
  }).join("");
  const axis = [0, 24, 36, 48, 60, 72, 84, 96, 108, 127].map((n) => `<span style="left:${n / 127 * 100}%">${noteName(n)}</span>`).join("");
  $("#main").innerHTML = head("Scene MIDI map", "Inputs × channels × note ranges → sounds. Overlapping routes layer; separate ranges split. Changes apply live.", `<button class="btn ghost" id="add-route">Add route</button><button class="btn primary" id="save-now">Save scene</button>`) + `
  <div class="grid g3">
    <div class="card span2"><div class="card-head"><h3>Routing matrix</h3><span class="spacer"></span><span class="muted small">● full-range route · ◍ split or channel-specific · click to toggle a full-range route</span></div>${matrix}</div>
    <div class="card"><div class="card-head"><h3>MIDI monitor</h3><span class="spacer"></span><button class="btn ghost small" id="mon-clear">Clear</button></div><div class="monitor" id="monitor"></div></div>
    <div class="card span4"><div class="card-head"><h3>Routes</h3><span class="spacer"></span><span class="muted small">Inputs: a known device (<code>device:trillium</code>, from Settings), <code>console</code>, <code>virtual</code>, or a glob on the source name</span></div>
      <div style="overflow-x:auto"><table class="routes"><thead><tr><th>On</th><th>Label</th><th>Input</th><th>Channel</th><th>Low</th><th>High</th><th>Transpose</th><th>Vel ×</th><th>Sound</th><th>Range</th><th></th></tr></thead><tbody>${routes || `<tr><td colspan="11" class="muted">No routes. Add one, or click a matrix cell.</td></tr>`}</tbody></table></div></div>
    <div class="card span4"><div class="card-head"><h3>Keyboard lanes</h3><span class="spacer"></span><span class="muted small">Which notes reach each sound</span></div>
      <div class="keys-axis"><span></span><div class="ax">${axis}</div></div><div class="lanes">${lanes}</div></div>
  </div>`;
  updateMonitor();
  $("#save-now").addEventListener("click", () => saveScene(S.scene.name));
  $("#mon-clear").addEventListener("click", () => { S.midiLog = []; updateMonitor(); });
  bindPlay($("#main")); bindOutput(renderMidiMap);
  $("#add-route").addEventListener("click", () => { const r = { enabled: true, label: "", input: "*", channel: 0, note_lo: 0, note_hi: 127, transpose: 0, velocity_scale: 1, slot: (slots[0] || {}).id || 1 }; pushRoutes(sc.routes.concat([r])); });
  $$("td.cell").forEach((td) => td.addEventListener("click", () => {
    const inp = td.dataset.in, slot = +td.dataset.slot;
    const idx = sc.routes.findIndex((x) => x.input === inp && x.slot === slot && x.channel === 0 && x.note_lo === 0 && x.note_hi === 127 && x.transpose === 0);
    const next = sc.routes.slice();
    if (idx >= 0) next.splice(idx, 1); else next.push({ enabled: true, label: "", input: inp, channel: 0, note_lo: 0, note_hi: 127, transpose: 0, velocity_scale: 1, slot });
    pushRoutes(next);
  }));
  $$("table.routes [data-del]").forEach((b) => b.addEventListener("click", () => { const n = sc.routes.slice(); n.splice(+b.dataset.del, 1); pushRoutes(n); }));
  $$("table.routes [data-k]").forEach((el) => el.addEventListener("change", () => {
    const i = +el.closest("tr").dataset.i, k = el.dataset.k, n = sc.routes.map((r) => ({ ...r }));
    let v = el.type === "checkbox" ? el.checked : el.value;
    if (k === "note_lo" || k === "note_hi") { v = parseNote(v); if (v == null) return toast("Note: a name like C4 or a number 0–127", true); }
    else if (["channel", "transpose", "slot"].includes(k)) v = parseInt(v, 10);
    else if (k === "velocity_scale") v = parseFloat(v);
    n[i][k] = v; pushRoutes(n);
  }));
}

function parseNote(s) {
  s = String(s).trim();
  if (/^\d+$/.test(s)) { const n = +s; return n >= 0 && n <= 127 ? n : null; }
  const m = s.match(/^([A-Ga-g])(#|b)?(-?\d)$/);
  if (!m) return null;
  let n = { c: 0, d: 2, e: 4, f: 5, g: 7, a: 9, b: 11 }[m[1].toLowerCase()] + (m[2] === "#" ? 1 : m[2] === "b" ? -1 : 0);
  n += (parseInt(m[3], 10) + 1) * 12;
  return n >= 0 && n <= 127 ? n : null;
}

async function pushRoutes(routes) {
  try { const r = await put("/scene/routes", routes); S.scene = norm(r.scene); S.dirty = r.dirty; S.inputs = r.midi_inputs; if (r.devices) S.devices = r.devices; renderMidiMap(); } catch (e) { fail(e); }
}

function updateMonitor() {
  const el = $("#monitor"); if (!el) return;
  el.innerHTML = S.midiLog.slice(0, 120).map((m) => `<div><span class="t">${m.t.toFixed(2)}</span><span>${esc(m.source || "port " + m.port)}</span><span>ch${m.ch}</span><span>${esc(m.text)}</span></div>`).join("") || `<div class="muted" style="display:block">Play a controller or the keyboard below.</div>`;
}

// ------------------------------------------------------------------ scenes
async function renderScenes() {
  try { const r = await get("/scenes"); S.scenes = r.scenes; } catch (e) { fail(e); }
  const rows = S.scenes.map((s) => `<tr>
    <td>${s.name === S.scene.name ? `<span class="badge ok">active</span>` : ""}</td>
    <td style="font-family:var(--font-display);font-size:15px">${esc(s.name)}</td>
    <td class="muted">${s.error ? `<span class="badge caution">invalid</span> ${esc(s.error)}` : esc(s.description)}</td>
    <td class="num">${s.slots}</td><td class="num">${s.routes}</td>
    <td class="mono small muted">${new Date(s.modified * 1000).toLocaleString()}</td>
    <td style="text-align:right;white-space:nowrap">
      <button class="btn ghost small" data-load="${esc(s.name)}" ${s.error ? "disabled" : ""}>Load</button>
      <button class="btn ghost small" data-dup="${esc(s.name)}">Duplicate</button>
      <a class="btn ghost small" href="${API}/scenes/${encodeURIComponent(s.name)}" data-dl="${esc(s.name)}">TOML</a>
      <button class="btn ghost small" data-rm="${esc(s.name)}" ${s.name === S.scene.name ? "disabled" : ""}>Delete</button></td></tr>`).join("");
  $("#main").innerHTML = head("Scenes", "A scene is the whole setup: sound slots, MIDI routing, master level and tuning, saved as versioned TOML in <code>~/.config/trillium-base/scenes</code>.") + `
  <div class="grid g3">
    <div class="card span2"><div class="card-head"><h3>Saved scenes</h3></div>
      <table><thead><tr><th></th><th>Name</th><th>Description</th><th class="num">Sounds</th><th class="num">Routes</th><th>Modified</th><th></th></tr></thead><tbody>${rows}</tbody></table></div>
    <div class="card"><div class="card-head"><h3>Active scene</h3>${S.dirty ? `<span class="badge caution">unsaved changes</span>` : `<span class="badge ok">saved</span>`}</div>
      <div class="field"><label>Name</label><input class="input" id="sc-name" value="${esc(S.scene.name)}"></div>
      <div class="field" style="margin-top:8px"><label>Description</label><input class="input" id="sc-desc" value="${esc(S.scene.description)}"></div>
      <div class="row" style="margin-top:8px">
        <div class="field"><label>A4 (Hz)</label><input class="input mono" id="sc-a4" type="number" min="380" max="480" step="0.1" value="${S.scene.a4_hz}" style="width:100px"></div>
        <div class="field"><label>Bend range</label><input class="input mono" id="sc-bend" type="number" min="0" max="24" step="1" value="${S.scene.bend_range}" style="width:90px"></div>
      </div>
      <div class="row" style="margin-top:14px"><button class="btn primary" id="sc-save">Save scene</button><span class="muted small">Saving under a new name keeps the old scene.</span></div>
      <div class="risk" style="margin-top:14px">Loading a scene never raises the level above what is playing now, and the service always starts at −18 dBFS or lower.</div>
    </div>
  </div>`;
  $("#sc-save").addEventListener("click", async () => {
    try { await api("PATCH", "/scene", { description: $("#sc-desc").value, a4_hz: +$("#sc-a4").value, bend_range: +$("#sc-bend").value }); await saveScene($("#sc-name").value.trim()); } catch (e) { fail(e); }
  });
  $$("[data-load]").forEach((b) => b.addEventListener("click", async () => {
    if (S.dirty && !(await ask("Load this scene?", "The active scene has unsaved changes. Loading another scene discards them.", "Load anyway"))) return;
    try { const r = await post(`/scenes/${encodeURIComponent(b.dataset.load)}/load`); S.scene = norm(r.scene); S.dirty = r.dirty; toast(`Loaded ${b.dataset.load}`); renderScenes(); } catch (e) { fail(e); }
  }));
  $$("[data-dup]").forEach((b) => b.addEventListener("click", async () => {
    const to = await askText("Duplicate scene", `Name for the copy of <b>${esc(b.dataset.dup)}</b>.`, b.dataset.dup + " copy", "Duplicate"); if (!to) return;
    try { await post(`/scenes/${encodeURIComponent(b.dataset.dup)}/duplicate`, { to }); renderScenes(); } catch (e) { fail(e); }
  }));
  $$("[data-rm]").forEach((b) => b.addEventListener("click", async () => {
    if (!(await ask("Delete scene?", `Delete <b>${esc(b.dataset.rm)}</b>? A .bak copy of the last save stays on the device.`, "Delete"))) return;
    try { await api("DELETE", `/scenes/${encodeURIComponent(b.dataset.rm)}`); renderScenes(); } catch (e) { fail(e); }
  }));
  $$("[data-dl]").forEach((a) => a.addEventListener("click", async (e) => {
    e.preventDefault();
    try { const t = await get(`/scenes/${encodeURIComponent(a.dataset.dl)}`); const u = URL.createObjectURL(new Blob([t], { type: "text/plain" })); const x = document.createElement("a"); x.href = u; x.download = a.dataset.dl + ".toml"; x.click(); URL.revokeObjectURL(u); } catch (er) { fail(er); }
  }));
}

async function saveScene(name) {
  if (!name) return toast("Scene name required", true);
  try { await post(`/scenes/${encodeURIComponent(name)}/save`); await refreshScene(); toast(`Saved scene ${name}`); if (S.view === "scenes") renderScenes(); } catch (e) { fail(e); }
}

// ------------------------------------------------------------------ signals
// ------------------------------------------------------------------ signals: patch panel
// Sources (outputs) on the left, destinations (inputs) on the right. Each side is a grid:
// device | port | stereo bracket | jack, mirrored on the right. Cables run jack centre to
// jack centre. Jacks: filled = connected, ring = free, dimmed = cannot take the cable
// being dragged. Audio jacks are warm white, MIDI jacks ash. Orange only marks the cable
// or jack under the pointer or selected.
const SP = { kind: "all", hideFree: false, monitors: false, q: "", sel: null, pick: null, undo: [], drag: null, graph: null, gkey: "", mixer: null, meters: {}, lvl: {}, timer: null, tick: 0, input: null, inKey: "" };
const SYN = () => (S.info && S.info.synth) || "Trillium Synth";

function pairKey(short) {
  let m = short.match(/^(.*?)(FL|FR)$/); if (m) return [m[1], m[2] === "FL" ? 0 : 1];
  m = short.match(/^(.*?[_-])(l|r|L|R|left|right)$/); if (m) return [m[1], /^l/i.test(m[2]) ? 0 : 1];
  m = short.match(/^(.*?)(\d+)$/); if (m) { const n = +m[2]; return [m[1] + "#" + Math.floor((n - 1) / 2), (n - 1) % 2]; }
  return null;
}
// Rows of a node: [{p, pair: "a"|"b"|null}], pairs only between neighbours of one kind.
function rowsOf(ps) {
  const rows = ps.map((p) => ({ p, pair: null }));
  for (let i = 0; i + 1 < rows.length; i++) {
    const a = rows[i].p, b = rows[i + 1].p;
    if (rows[i].pair || a.kind !== "audio" || b.kind !== "audio") continue;
    const ka = pairKey(a.short), kb = pairKey(b.short);
    if (ka && kb && ka[0] === kb[0] && ka[1] === 0 && kb[1] === 1) { rows[i].pair = "a"; rows[i + 1].pair = "b"; i++; }
  }
  return rows;
}
// A card's mixer node by client label. A USB card has a sink and a source with the same label,
// so the card's side decides: sources/captures on the left (dir "out"), sinks on the right (dir "in").
const mixNode = (client, dir) => {
  const all = SP.mixer ? SP.mixer.nodes.filter((n) => n.label === client) : [];
  if (all.length < 2 || !dir) return all[0];
  const want = dir === "in" ? ["sink", "stream"] : ["source", "jack", "stream"];
  return all.find((n) => want.includes(n.role)) || all[0];
};


function inputKey(inp) {
  return JSON.stringify((inp && inp.sources || []).map((s) => [s.id, s.enabled, s.record, s.monitor, +s.gain_db, !!s.absent, s.client || ""]));
}
function isMusicOutput(c) {
  const out = SP.input && SP.input.output;
  if (!out) return false;
  const n = mixNode(c, "in");
  if (!n) return false;
  const used = out.used || [], chosen = out.chosen || [];
  if (used.includes(n.name) || chosen.includes(n.name) || (chosen.length === 0 && n.name === out.dac)) return true;
  return (out.outputs || []).some((o) => (o.used || o.chosen) && o.name === n.name);
}
function attachInputRouting(L, R, links, linked) {
  const inp = SP.input;
  if (!inp || (SP.kind !== "all" && SP.kind !== "audio")) return { L, R, links, linked };
  const busPorts = (inp.buses || []).map((b) => ({
    name: "tbase-bus:" + b.id, client: "Buses", short: b.label + (b.coming ? " (coming)" : ""),
    kind: "audio", dir: "in", logical: true, coming: !!b.coming, connections: []
  }));
  R = [{ c: "Buses", ps: busPorts, r: -1, logical: true }, ...R];
  const used = new Set();
  for (const g of L) {
    const src = (inp.sources || []).find((s) =>
      !used.has(s.id) && (s.client === g.c || (s.ports || []).some((p) => g.ps.some((x) => x.name === p)))
    );
    if (!src) continue;
    used.add(src.id);
    g.input = src;
    g.ps = g.ps.concat([{ name: "tbase-src:" + src.id, client: g.c, short: "route", kind: "audio", dir: "out", logical: true, connections: [] }]);
  }
  for (const s of inp.sources || []) {
    if (used.has(s.id)) continue;
    const c = s.label || s.client || s.id;
    L.push({
      c, ps: [{ name: "tbase-src:" + s.id, client: c, short: "route", kind: "audio", dir: "out", logical: true, connections: [] }],
      r: 3, input: s, virtualSrc: true
    });
    used.add(s.id);
  }
  const logical = [];
  for (const s of inp.sources || []) {
    if (!s.enabled) continue;
    const a = "tbase-src:" + s.id;
    if (s.record) logical.push({ a, b: "tbase-bus:record", kind: "audio", logical: true });
    if (s.monitor) logical.push({ a, b: "tbase-bus:monitor", kind: "audio", logical: true });
  }
  for (const l of logical) { linked.add(l.a); linked.add(l.b); }
  return { L, R, links: links.concat(logical), linked };
}
function inCtlHtml(src) {
  if (!src) return "";
  const id = esc(src.id);
  const peak = `<span class="mtr" data-in-mtr="${id}" title="Live peak after gain"><i><b></b></i><i><b></b></i></span>`;
  const fmt = src.detail ? `<span class="fmt">${esc(src.detail)}${src.absent ? " · not present" : ""}</span>` : "";
  const db = src.gain_db == null ? 0 : src.gain_db;
  return `<div class="inctl" data-in="${id}">${peak}<label title="Enable this source"><input type="checkbox" data-in-en="${id}" ${src.enabled ? "checked" : ""}> On</label><input type="range" class="mini" data-in-gain="${id}" min="-60" max="24" step="0.5" value="${db}" title="Gain (−60 to +24 dB)"><span class="sv mono" data-in-gv="${id}">${fmtDb(db).replace(" dB", "")}</span><label title="Arm for the next take"><input type="checkbox" data-in-rec="${id}" ${src.record ? "checked" : ""}> Rec</label><label title="Monitor to the DAC"><input type="checkbox" data-in-mon="${id}" ${src.monitor ? "checked" : ""}> Mon</label>${fmt}</div>`;
}
function isLogicalPort(p) { return /^tbase-(src|bus):/.test(p); }

function sigModel() {
  const all = SP.graph.ports.filter((p) => p.kind === "audio" || p.kind === "midi");
  const names = new Set(all.map((p) => p.name));
  let links = all.filter((p) => p.dir === "out").flatMap((p) => p.connections.filter((c) => names.has(c)).map((c) => ({ a: p.name, b: c, kind: p.kind })));
  let linked = new Set(links.flatMap((l) => [l.a, l.b]));
  const q = SP.q.trim().toLowerCase();
  const show = (p) => (SP.kind === "all" || p.kind === SP.kind)
    && (SP.monitors || !(p.dir === "out" && p.short.startsWith("monitor_")))
    && (!SP.hideFree || linked.has(p.name))
    && (!q || p.client.toLowerCase().includes(q) || p.short.toLowerCase().includes(q));
  const side = (dir) => {
    const m = new Map();
    for (const p of all.filter((x) => x.dir === dir && show(x))) { if (!m.has(p.client)) m.set(p.client, []); m.get(p.client).push(p); }
    const rank = (c, ps) => {
      const n = mixNode(c, dir);
      if (c === SYN()) return dir === "out" ? 0 : 1;
      if (n && SP.mixer && n.name === SP.mixer.dac_sink) return dir === "in" ? 0 : 5;
      if (ps.every((p) => p.short.startsWith("monitor_"))) return 6;
      if (n && n.airplay) return 4;
      if (ps.some((p) => p.physical)) return 3;
      return 2;
    };
    return Array.from(m.entries()).map(([c, ps]) => ({ c, ps, r: rank(c, ps) })).sort((x, y) => x.r - y.r || x.c.localeCompare(y.c));
  };
  let L = side("out"), R = side("in");
  ({ L, R, links, linked } = attachInputRouting(L, R, links, linked));
  const vis = new Set([...L, ...R].flatMap((g) => g.ps.map((p) => p.name)));
  return { links: links.filter((l) => vis.has(l.a) && vis.has(l.b)), allLinks: links, linked, L, R };
}

function devTags(c, ps, dir, g) {
  if ((g && g.logical) || c === "Buses") return ["routing"];
  const n = mixNode(c, dir), t = [];
  if (c === SYN()) { t.push("this synth"); if (ps.every((p) => p.kind === "midi")) t.push("MIDI in"); return t; }
  if (n && SP.mixer && n.name === SP.mixer.dac_sink) t.push("DAC");
  if (isMusicOutput(c)) t.push("Music output");
  if (g && g.input && g.input.absent) t.push("not present");
  if (n && n.airplay) t.push("AirPlay · output only");
  else if (n && n.role === "sink") t.push(/^alsa_output\.usb-/.test(n.name) ? "USB output" : "output");
  else if (n && n.role === "source") t.push("capture");
  else if (ps.every((p) => p.short.startsWith("monitor_"))) t.push("monitor");
  else if (ps.some((p) => p.physical)) t.push("hardware");
  else if (n && n.role === "jack") t.push("JACK app");
  if (ps.every((p) => p.kind === "midi")) t.push("MIDI");
  return t;
}

// Level strip: meter (Amber), fader, mute. Synth: its master (capped at -6 dBFS) and fade.
function stripHtml(c, ps, dir) {
  if (!ps.some((p) => p.kind === "audio")) return "";
  const id = esc(c);
  const meter = `<span class="mtr" data-mtr="${id}"><i><b></b></i><i><b></b></i></span>`;
  if (c === SYN()) {
    const db = S.status ? S.status.master_db : -18, on = S.status ? S.status.running : true;
    return `<div class="strip">${meter}<input type="range" class="mini" data-syn-fader min="-60" max="-6" step="0.5" value="${db}" title="Synth master (capped at −6 dBFS)"><button class="mute ${on ? "" : "on"}" data-syn-mute title="Fade the synth out / in">M</button><span class="sv mono">${fmtDb(db).replace(" dB", "")}</span></div>`;
  }
  const n = mixNode(c, dir);
  if (!n || n.volume == null) return `<div class="strip">${meter}<span class="muted tiny">${n && n.role === "jack" ? "level set in the app" : "no volume control"}</span></div>`;
  const v = Math.round(n.volume * 100), db = n.volume > 0 ? 60 * Math.log10(n.volume) : -120;
  return `<div class="strip">${meter}<input type="range" class="mini" data-vol="${n.id}" data-name="${esc(n.name)}" min="0" max="${Math.round(SP.mixer.cap * 100)}" value="${v}" title="Volume (WirePlumber scale; capped at 100%, never boosts)"><button class="mute ${n.mute ? "on" : ""}" data-mute="${n.id}" data-name="${esc(n.name)}" title="Mute">M</button><span class="sv mono">${n.volume > 0 ? db.toFixed(1) : "−∞"}</span></div>`;
}

function groupHtml(g, dir, model) {
  const rows = rowsOf(g.ps), n = rows.length, src = dir === "out";
  const strip = g.logical ? "" : stripHtml(g.c, g.ps, dir);
  const inctl = g.input ? inCtlHtml(g.input) : "";
  const title = (g.input && g.input.label) ? g.input.label : g.c;
  const tags = devTags(g.c, g.ps, dir, g).map((t) => `<span class="dtag${t === "Music output" ? " music" : ""}">${esc(t)}</span>`).join("");
  const dev = `<div class="dev" style="grid-row:1 / span ${Math.max(n, (strip || inctl) && n < 2 ? 2 : n)}"><div class="dhead"><span class="dn" title="${esc(g.c)}">${esc(title)}</span><span class="dtags">${tags}</span></div>${strip}${inctl}</div>`;
  const cells = rows.map((r, i) => {
    const p = r.p, on = model.linked.has(p.name), row = i + 1;
    const coming = p.coming ? "coming" : "";
    const jk = `<span class="jkc" style="grid-row:${row}"><span class="jk ${p.kind} ${on ? "on" : ""} ${coming} ${SP.pick === p.name ? "hot" : ""}" data-port="${esc(p.name)}" data-dir="${dir}" data-kind="${p.kind}" data-coming="${p.coming ? "1" : "0"}" title="${esc(p.name)} · ${p.coming ? "coming" : on ? "connected" : "free"}"></span></span>`;
    const pn = `<span class="pn ${i % 2 ? "odd" : ""} ${coming}" style="grid-row:${row}" data-port="${esc(p.name)}" data-dir="${dir}" data-kind="${p.kind}" data-coming="${p.coming ? "1" : "0"}">${esc(p.short)}</span>`;
    const br = r.pair === "a" ? `<span class="brk" style="grid-row:${row} / span 2" data-pair="${esc(p.name)}|${esc(rows[i + 1].p.name)}" data-dir="${dir}" title="Drag to patch the stereo pair"></span>` : r.pair === "b" ? "" : `<span class="brc" style="grid-row:${row}"></span>`;
    return src ? pn + br + jk : jk + br + pn;
  }).join("");
  const filler = strip && n < 2 ? `<span class="pn" style="grid-row:2"></span>` : "";
  return `<div class="pg ${src ? "src" : "dst"}">${dev}${cells}${filler}</div>`;
}

async function renderSignals() {
  try {
    const [g, m, inp] = await Promise.all([get("/graph"), get("/mixer").catch(() => SP.mixer || { nodes: [], cap: 1 }), get("/input").catch(() => SP.input)]);
    SP.graph = g; SP.mixer = m; SP.input = inp; SP.inKey = inputKey(inp);
    SP.gkey = JSON.stringify(g.ports) + JSON.stringify(m && m.nodes) + SP.inKey;
  } catch (e) { fail(e); return; }
  renderSignalsNoFetch();
  if (!SP.timer) SP.timer = setInterval(sigTick, 125);
}

// Renders from the data in hand (filters, patching, polling); keeps the scroll position.
function renderSignalsNoFetch() {
  if (!SP.graph) return;
  const main = $("#main"), sc = main.scrollTop;
  const model = sigModel();
  const tool = `<div class="pp-tools">
    <div class="seg" id="sp-kind">${[["all", "All"], ["audio", "Audio"], ["midi", "MIDI"]].map(([k, l]) => `<button data-k="${k}" class="${SP.kind === k ? "on" : ""}">${l}</button>`).join("")}</div>
    <label class="row tight small"><input type="checkbox" id="sp-free" ${SP.hideFree ? "checked" : ""}> Hide unconnected</label>
    <label class="row tight small"><input type="checkbox" id="sp-mon" ${SP.monitors ? "checked" : ""}> Monitors</label>
    <input class="input small" id="sp-q" placeholder="Search devices or ports" value="${esc(SP.q)}" style="width:200px">
    <span class="spacer"></span>
    <span class="legend"><span class="jk audio on"></span>connected <span class="jk audio"></span>free <span class="jk audio dimj"></span>can't take this cable <span class="sep"></span><span class="jk audio on"></span>audio <span class="jk midi on"></span>MIDI</span>
    <span class="mono muted small">${model.links.length} cable${model.links.length === 1 ? "" : "s"}</span>
    <button class="btn ghost small" id="sp-undo" ${SP.undo.length ? "" : "disabled"} title="Undo (⌘Z / Ctrl+Z)">Undo</button>
  </div>`;
  const empty = (t) => `<div class="pp-empty muted small">${t}</div>`;
  $("#main").innerHTML = head("Patch panel", `Sources on the left, destinations on the right (PipeWire via JACK, ${esc(SP.graph.backend)}). Input routing uses the route jack on each capture to the Record and Monitor buses — the same state as the Devices picker and Rec. Drag a jack to connect; click a cable to select it, Delete removes it.`, `<button class="btn ghost" id="sig-refresh">Refresh</button>`) + `
  <div class="card pp-card">${tool}
    <div class="pp-wrap"><div class="pp" id="pp">
      <div class="pp-side src"><div class="pp-h"><span>Source</span><span class="r">Output</span><span></span><span></span></div>${model.L.map((g) => groupHtml(g, "out", model)).join("") || empty("No sources match.")}</div>
      <div class="pp-gut"></div>
      <div class="pp-side dst"><div class="pp-h"><span></span><span></span><span>Input</span><span class="r">Destination</span></div>${model.R.map((g) => groupHtml(g, "in", model)).join("") || empty("No destinations match.")}</div>
      <svg id="pp-svg"></svg>
    </div></div>
    <div class="muted small pp-foot">Solid jack: has at least one cable. Ring: free. Dimmed while dragging: wrong type or direction. Route jacks on captures go to the Record bus and Monitor/master (logical; kept in sync with Devices). Effects, sidechain and control destinations are coming. A take writes a master WAV plus a stem per armed input. Hardware MIDI sources are connected to <span class="mono">${esc(SYN())}:in_N</span> automatically; other apps can use <span class="mono">${esc(SYN())}:midi_in</span>. The current Music output is tagged on the right. Per-speaker EQ and delay: <a href="#eq">Output chain</a>. Volumes never go above 100% (no boost), so the synth's −6 dBFS cap and limiter still bound the DAC.</div>
  </div>`;
  SP.model = model;
  main.scrollTop = sc;
  drawCables();
  bindSignals();
  paintMeters();
}

// Meters arrive over the WebSocket (~7.5 Hz) after a {t:'meters'} request, renewed every
// 5 s; without the socket (or with no meter frames for 2 s) they are read once a second.
// Graph every 3 s (re-rendered only when it changed and no control is being moved), mixer
// every 6 s (which also keeps the meter links up).
async function sigTick() {
  if (S.view !== "signals") { clearInterval(SP.timer); SP.timer = null; return; }
  SP.tick++;
  const wsOk = S.ws && S.ws.readyState === 1;
  if (wsOk && SP.tick % 40 === 1) S.ws.send(JSON.stringify({ t: "meters" }));
  const fresh = performance.now() - (SP.metersAt || 0) < 2000;
  if (!fresh && (!wsOk || SP.tick % 8 === 0)) {
    try { SP.meters = await get("/meters"); } catch (e) { /* ignore */ }
    paintMeters();
  } else if (!fresh) paintMeters();
  if (SP.tick % 24 === 0 && !SP.drag && !ctlAnyBusy() && !document.querySelector(".pp input.mini:active") && document.activeElement !== $("#sp-q")) {
    try {
      const g = await get("/graph"), m = SP.tick % 48 === 0 ? await get("/mixer") : SP.mixer;
      const inp = SP.tick % 24 === 0 ? await get("/input").catch(() => SP.input) : SP.input;
      const k = JSON.stringify(g.ports) + JSON.stringify((m && m.nodes) || []) + inputKey(inp);
      if (k !== SP.gkey) { SP.graph = g; SP.mixer = m; SP.input = inp; SP.gkey = k; SP.inKey = inputKey(inp); renderSignalsNoFetch(); }
    } catch (e) { /* offline */ }
  }
}
function paintMeters() {
  const lv = {};
  const dbOf = (c) => {
    if (c === SYN() && S.status) return S.status.peak_db;
    return SP.meters[c];
  };
  // sinks without their own meter show what their sources send
  const model = SP.model; if (!model) return;
  const clientOf = (port) => port.split(":")[0];
  for (const g of [...model.L, ...model.R]) {
    let v = dbOf(g.c);
    if (!v) {
      const srcs = model.allLinks.filter((l) => clientOf(l.b) === g.c).map((l) => dbOf(clientOf(l.a))).filter(Boolean);
      if (srcs.length) v = [Math.max(...srcs.map((s) => s[0])), Math.max(...srcs.map((s) => s[s.length > 1 ? 1 : 0]))];
    }
    lv[g.c] = v || [-120, -120];
  }
  $$("[data-mtr]").forEach((el) => {
    const c = el.dataset.mtr, v = lv[c] || [-120, -120], old = SP.lvl[c] || [-120, -120];
    const now = [0, 1].map((i) => Math.max(v[Math.min(i, v.length - 1)] ?? -120, old[i] - 2.5));
    SP.lvl[c] = now;
    el.querySelectorAll("b").forEach((b, i) => { b.style.width = Math.max(0, Math.min(100, (now[i] + 60) / 60 * 100)) + "%"; });
    el.title = `${c}: ${now.map((x) => (x <= -119 ? "−∞" : x.toFixed(0))).join(" / ")} dBFS`;
  });
}

function jackPos(name, dir) {
  const box = $("#pp"); if (!box) return null;
  const el = box.querySelector(`.jk[data-dir="${dir}"][data-port="${CSS.escape(name)}"]`); if (!el) return null;
  const R = box.getBoundingClientRect(), r = el.getBoundingClientRect();
  return { x: r.left + r.width / 2 - R.left, y: r.top + r.height / 2 - R.top };
}
const bez = (a, b) => { const d = Math.max(50, Math.abs(b.x - a.x) * 0.5); return `M${a.x},${a.y} C${a.x + d},${a.y} ${b.x - d},${b.y} ${b.x},${b.y}`; };

function drawCables() {
  const svg = $("#pp-svg"), box = $("#pp"); if (!svg || !box) return;
  svg.setAttribute("width", box.clientWidth); svg.setAttribute("height", box.clientHeight);
  const out = [];
  for (const l of SP.model.links) {
    const a = jackPos(l.a, "out"), b = jackPos(l.b, "in"); if (!a || !b) continue;
    const key = l.a + "|" + l.b, d = bez(a, b), sel = SP.sel === key;
    out.push(`<g class="cg" data-key="${esc(key)}"><path class="cb ${l.kind}${l.logical ? " logical" : ""} ${sel ? "sel" : ""}" d="${d}"/><path class="hit" d="${d}"/>${sel ? `<g class="del" data-del="${esc(key)}" transform="translate(${(a.x + b.x) / 2},${(a.y + b.y) / 2})"><circle r="8"/><path d="M-3,-3 L3,3 M3,-3 L-3,3"/></g>` : ""}</g>`);
  }
  svg.innerHTML = out.join("") + `<path id="pp-temp" class="cb temp" d=""/><path id="pp-temp2" class="cb temp" d=""/>`;
  $$("#pp-svg .cg").forEach((g) => {
    const [a, b] = g.dataset.key.split("|");
    g.addEventListener("mouseenter", () => { g.querySelector(".cb").classList.add("hot"); hotJacks([a, b], true); svg.appendChild(g); });
    g.addEventListener("mouseleave", () => { g.querySelector(".cb").classList.remove("hot"); hotJacks([a, b], false); });
    g.querySelector(".hit").addEventListener("click", (e) => { e.stopPropagation(); SP.sel = SP.sel === g.dataset.key ? null : g.dataset.key; drawCables(); });
  });
  $$("#pp-svg [data-del]").forEach((d) => d.addEventListener("click", (e) => { e.stopPropagation(); const [a, b] = d.dataset.del.split("|"); patch("disconnect", [[a, b]]); }));
}
function hotJacks(names, on) { names.forEach((n) => $$(`#pp .jk[data-port="${CSS.escape(n)}"]`).forEach((j) => j.classList.toggle("hot", on))); }

// Connect or disconnect a set of links; recorded for undo unless it is the undo itself.
async function patchLogical(op, pairs, record = true) {
  const done = [];
  for (const [from, to] of pairs) {
    const a = isLogicalPort(from) ? from : to, b = isLogicalPort(from) ? to : from;
    const src = (a.startsWith("tbase-src:") ? a : b).slice("tbase-src:".length);
    const bus = (b.startsWith("tbase-bus:") ? b : a).slice("tbase-bus:".length);
    if (["fx", "sidechain", "control"].includes(bus)) { toast("Effects, sidechain and control routing is coming."); continue; }
    if (!src || (bus !== "record" && bus !== "monitor")) continue;
    const on = op === "connect";
    const body = bus === "record" ? { record: on } : { monitor: on };
    if (body.monitor && on) {
      const row = (SP.input && SP.input.sources || []).find((s) => s.id === src);
      if (row && row.needs_monitor_confirm) {
        if (!(await ask("Send this input to the DAC?", "A microphone near the speakers can feed back. Keep the master level low the first time.", "Monitor to DAC"))) continue;
        body.confirm = true;
      }
    }
    if (on) body.enabled = true;
    try { SP.input = await post(`/input/sources/${encodeURIComponent(src)}`, body); done.push([from, to]); }
    catch (e) { fail(e); }
  }
  if (done.length && record) { SP.undo.push({ op, pairs: done, logical: true }); if (SP.undo.length > 50) SP.undo.shift(); }
  if (done.length) toast(`${op === "connect" ? "Routed" : "Cleared"} ${done.map(([a, b]) => `${a.split(":").pop()} → ${b.split(":").pop()}`).join(", ")}${record ? " · ⌘Z to undo" : ""}`);
  SP.sel = null; SP.inKey = inputKey(SP.input);
  renderSignalsNoFetch();
}
async function patch(op, pairs, record = true) {
  const logical = pairs.filter(([a, b]) => isLogicalPort(a) || isLogicalPort(b));
  const jack = pairs.filter(([a, b]) => !isLogicalPort(a) && !isLogicalPort(b));
  if (logical.length) await patchLogical(op, logical, record);
  if (!jack.length) return;
  const done = [];
  for (const [from, to] of jack) {
    try { await post(op === "connect" ? "/graph/connect" : "/graph/disconnect", { from, to }); done.push([from, to]); }
    catch (e) { if (!/Exist/i.test(e.message)) fail(e); }
  }
  if (done.length && record) { SP.undo.push({ op, pairs: done }); if (SP.undo.length > 50) SP.undo.shift(); }
  if (done.length) toast(`${op === "connect" ? "Connected" : "Disconnected"} ${done.map(([a, b]) => `${a.split(":").pop()} → ${b}`).join(", ")}${record ? " · ⌘Z to undo" : ""}`);
  SP.sel = null;
  try { SP.graph = await get("/graph"); } catch (e) {}
  renderSignalsNoFetch();
}
function undoPatch() {
  const u = SP.undo.pop(); if (!u) return toast("Nothing to undo");
  patch(u.op === "connect" ? "disconnect" : "connect", u.pairs, false);
}

function bindSignals() {
  $("#sig-refresh").addEventListener("click", renderSignals);
  $$("#sp-kind button").forEach((b) => b.addEventListener("click", () => { SP.kind = b.dataset.k; renderSignalsNoFetch(); }));
  $("#sp-free").addEventListener("change", (e) => { SP.hideFree = e.target.checked; renderSignalsNoFetch(); });
  $("#sp-mon").addEventListener("change", (e) => { SP.monitors = e.target.checked; renderSignalsNoFetch(); });
  $("#sp-q").addEventListener("input", (e) => { SP.q = e.target.value; debounce("spq", () => { renderSignalsNoFetch(); const q = $("#sp-q"); q.focus(); q.setSelectionRange(q.value.length, q.value.length); }, 180); });
  $("#sp-undo").addEventListener("click", undoPatch);
  $("#pp").addEventListener("click", (e) => { if (!e.target.closest(".jk,.pn,.brk,.cg") && SP.sel) { SP.sel = null; drawCables(); } });
  // levels
  // Each fader is one PipeWire node (by name; ids are reused): one wpctl call per send.
  $$("[data-vol]").forEach((f) => bindCtl(f, "vol:" + f.dataset.name, (pos) => {
    const t0 = performance.now();
    return post(`/mixer/${f.dataset.vol}`, { name: f.dataset.name, volume: pos / 100 }).then((n) => { SP.applyMs = performance.now() - t0; const x = SP.mixer && SP.mixer.nodes.find((m) => m.id === n.id); if (x) Object.assign(x, n); });
  }, (pos, el) => { const v = pos / 100, sv = el.parentElement.querySelector(".sv"); if (sv) sv.textContent = v > 0 ? (60 * Math.log10(v)).toFixed(1) : "−∞"; }));
  $$("[data-mute]").forEach((b) => b.addEventListener("click", async () => {
    const on = !b.classList.contains("on");
    try { const n = await post(`/mixer/${b.dataset.mute}`, { name: b.dataset.name, mute: on }); b.classList.toggle("on", !!n.mute); const x = SP.mixer && SP.mixer.nodes.find((m) => m.id === n.id); if (x) Object.assign(x, n); } catch (e) { fail(e); }
  }));
  const sf = $("[data-syn-fader]");
  if (sf) bindSynthCtl(sf, null);
  const sm = $("[data-syn-mute]");
  if (sm) sm.addEventListener("click", async () => { const run = sm.classList.contains("on"); try { await post("/engine", { run }); sm.classList.toggle("on", !run); } catch (e) { fail(e); } });
  // drag to connect (jack, port name or stereo bracket); click-click also works
  $$("#pp .jk, #pp .pn[data-port], #pp .brk").forEach((el) => el.addEventListener("pointerdown", startDrag));
  bindInputCtl();
}
function bindInputCtl() {
  $$("[data-in-en],[data-in-rec],[data-in-mon]").forEach((el) => {
    el.addEventListener("change", async () => {
      const id = el.dataset.inEn || el.dataset.inRec || el.dataset.inMon;
      const key = el.dataset.inEn != null ? "enabled" : el.dataset.inRec != null ? "record" : "monitor";
      const body = { [key]: el.checked };
      if (key === "monitor" && el.checked) {
        const src = (SP.input && SP.input.sources || []).find((s) => s.id === id);
        if (src && src.needs_monitor_confirm) {
          if (!(await ask("Send this input to the DAC?", "A microphone near the speakers can feed back. Keep the master level low the first time.", "Monitor to DAC"))) { el.checked = false; return; }
          body.confirm = true;
        }
      }
      try { SP.input = await post(`/input/sources/${encodeURIComponent(id)}`, body); SP.inKey = inputKey(SP.input); renderSignalsNoFetch(); }
      catch (e) { fail(e); el.checked = !el.checked; }
    });
  });
  $$("[data-in-gain]").forEach((el) => {
    const id = el.dataset.inGain;
    bindCtl(el, "ingain:" + id, (db) => post(`/input/sources/${encodeURIComponent(id)}`, { gain_db: db }).then((v) => { SP.input = v; SP.inKey = inputKey(v); }),
      (db) => { const gv = document.querySelector(`[data-in-gv="${CSS.escape(id)}"]`); if (gv) gv.textContent = fmtDb(db).replace(" dB", ""); });
  });
}


function targetsFor(d) {
  const want = d.dir === "out" ? "in" : "out";
  $$("#pp .jk").forEach((j) => {
    const ok = j.dataset.dir === want && j.dataset.kind === d.kind && j.dataset.coming !== "1";
    j.classList.toggle("tgt", ok); j.classList.toggle("dim", !ok && j.dataset.port !== d.ports[0]);
  });
}
function startDrag(e) {
  if (e.button !== 0) return;
  const el = e.currentTarget, br = el.classList.contains("brk");
  const ports = br ? el.dataset.pair.split("|") : [el.dataset.port];
  const dir = el.dataset.dir, j = $(`#pp .jk[data-dir="${dir}"][data-port="${CSS.escape(ports[0])}"]`); if (!j) return;
  if (j.dataset.coming === "1") { toast("Effects, sidechain and control routing is coming."); return; }
  let pair = br ? ports : null;
  if (!pair && e.shiftKey) { const b = el.closest(".pg").querySelector(`.brk[data-pair*="${CSS.escape(ports[0])}"]`); if (b) pair = b.dataset.pair.split("|"); }
  const d = { ports: pair || ports, dir, kind: j.dataset.kind, x0: e.clientX, y0: e.clientY, moved: false, pair: !!pair };
  SP.drag = d; e.preventDefault();
  const box = $("#pp"), temp = $("#pp-temp"), temp2 = $("#pp-temp2");
  const from = jackPos(d.ports[0], dir), from2 = d.pair ? jackPos(d.ports[1], dir) : null;
  const move = (ev) => {
    if (!d.moved && Math.hypot(ev.clientX - d.x0, ev.clientY - d.y0) < 4) return;
    if (!d.moved) { d.moved = true; box.classList.add("dragging"); targetsFor(d); }
    const R = box.getBoundingClientRect(), p = { x: ev.clientX - R.left, y: ev.clientY - R.top };
    temp.setAttribute("d", dir === "out" ? bez(from, p) : bez(p, from));
    if (from2) { const p2 = { x: p.x, y: p.y + (from2.y - from.y) }; temp2.setAttribute("d", dir === "out" ? bez(from2, p2) : bez(p2, from2)); }
    $$("#pp .jk.hot2").forEach((x) => x.classList.remove("hot2"));
    const t = dropTarget(ev, d); if (t) t.classList.add("hot2");
  };
  const up = (ev) => {
    window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up);
    box.classList.remove("dragging"); temp.setAttribute("d", ""); temp2.setAttribute("d", ""); SP.drag = null;
    $$("#pp .jk").forEach((x) => x.classList.remove("tgt", "dim", "hot2"));
    if (!d.moved) return clickPort(d.ports[0], dir, d.kind);
    const t = dropTarget(ev, d); if (!t) return;
    connectFrom(d, t.dataset.port, t.closest(".pg"));
  };
  window.addEventListener("pointermove", move); window.addEventListener("pointerup", up);
}
function dropTarget(ev, d) {
  const want = d.dir === "out" ? "in" : "out";
  const el = document.elementFromPoint(ev.clientX, ev.clientY); if (!el) return null;
  const hit = el.closest(`.jk, .pn[data-port], .brk`); if (!hit || hit.dataset.dir !== want) return null;
  const port = hit.classList.contains("brk") ? hit.dataset.pair.split("|")[0] : hit.dataset.port;
  const j = $(`#pp .jk[data-dir="${want}"][data-port="${CSS.escape(port)}"]`);
  return j && j.dataset.kind === d.kind && j.dataset.coming !== "1" ? j : null;
}
function connectFrom(d, target, group) {
  let tgts = [target];
  if (d.pair) {
    const b = group && Array.from(group.querySelectorAll(".brk")).find((x) => x.dataset.pair.split("|").includes(target));
    tgts = b ? b.dataset.pair.split("|") : [target];
    if (tgts.length < 2) { // mono target: both sides of the pair go to it
      tgts = [target, target];
    }
  }
  const pairs = d.ports.map((p, i) => d.dir === "out" ? [p, tgts[Math.min(i, tgts.length - 1)]] : [tgts[Math.min(i, tgts.length - 1)], p]);
  const fresh = pairs.filter(([a, b]) => !SP.model.allLinks.some((l) => l.a === a && l.b === b));
  if (!fresh.length) return toast("Already connected");
  patch("connect", fresh);
}
function clickPort(port, dir, kind) {
  if (!SP.pick || SP.pick === port) { SP.pick = SP.pick === port ? null : port; SP.pickDir = dir; SP.pickKind = kind; hotJacks([port], !!SP.pick); return; }
  if (SP.pickDir === dir || SP.pickKind !== kind) { hotJacks([SP.pick], false); SP.pick = port; SP.pickDir = dir; SP.pickKind = kind; hotJacks([port], true); return; }
  const [a, b] = dir === "in" ? [SP.pick, port] : [port, SP.pick];
  SP.pick = null;
  const exists = SP.model.allLinks.some((l) => l.a === a && l.b === b);
  patch(exists ? "disconnect" : "connect", [[a, b]]);
}
document.addEventListener("keydown", (e) => {
  if (S.view !== "signals" || /INPUT|TEXTAREA|SELECT/.test(document.activeElement.tagName)) return;
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "z") { e.preventDefault(); undoPatch(); }
  else if ((e.key === "Delete" || e.key === "Backspace") && SP.sel) { e.preventDefault(); const [a, b] = SP.sel.split("|"); patch("disconnect", [[a, b]]); }
  else if (e.key === "Escape") { SP.sel = null; SP.pick = null; renderSignalsNoFetch(); }
});
window.addEventListener("resize", () => { if (S.view === "signals" && SP.model) drawCables(); });

// ------------------------------------------------------------------ settings
// ------------------------------------------------------------------ devices
// USB and Bluetooth devices, the audio input strip, and Trillium Zero profiles.
// Re-applying a stored profile always needs an explicit click and a confirm.
async function renderDevicesBase() {
  let d, inp, fw = null;
  try { [d, inp] = await Promise.all([get("/devices"), get("/input"), zeroSchema()]); } catch (e) { fail(e); return; }
  SP.input = inp;
  try { fw = await get("/firmware"); } catch (e) {}
  if (S.view !== "devices") return;
  const usb = (d.usb || []).map((u) => {
    const canIn = u.audio && !/trill/i.test(u.product || "");
    const glob = inputGlobFor(u);
    const on = glob && inp.source && glob === inp.source;
    const btn = canIn ? `<button class="btn small ghost" data-as-input="${esc(glob)}">${on ? "Current input" : "Use as input"}</button>` : "";
    return `<tr><td class="mono">${esc(u.id)}</td><td>${esc(u.product)}</td><td class="muted">${esc(u.vendor)}</td><td>${u.midi ? '<span class="badge ok">MIDI</span> ' : ""}${u.audio ? '<span class="badge ok">audio</span>' : ""}</td><td>${btn}</td></tr>`;
  }).join("");
  const ble = (d.ble_connected || []).map((b) => `<span class="badge ok">${esc(b)}</span>`).join(" ") || '<span class="muted">none connected</span>';
  const zeros = (d.zeros || []).map(zeroCard).join("") || `<div class="card"><div class="card-head"><h3>Trillium Zero</h3><span class="spacer"></span><span class="badge off">not connected</span></div></div>`;
  const src = inp.connected.length ? inp.connected.map(esc).join(", ") : "not connected";
  $("#main").innerHTML = head("Devices", "What is plugged in, the audio input strip, and per-device Trillium Zero profiles") + `
    <div class="card">
      <div class="card-head"><h3>Audio input strip</h3><span class="spacer"></span><span class="badge ${inp.connected.length ? "ok" : "off"}">${inp.connected.length ? "connected" : "idle"}</span></div>
      <div class="row">
        <div class="field" style="flex:1"><label>Source (port name, * wildcards)</label><input class="input mono" id="in-src" value="${esc(inp.source)}" list="in-cands"><datalist id="in-cands">${(inp.candidates || []).map((c) => `<option value="${esc(c)}">`).join("")}</datalist></div>
        <div class="field"><label>Gain (dB)</label><input class="input mono" id="in-gain" type="number" min="-60" max="24" step="0.5" value="${inp.gain_db}" style="width:90px"></div>
        <div class="field"><label>Record</label><label class="switch"><input type="checkbox" id="in-rec" ${inp.record ? "checked" : ""}><span></span></label></div>
        <div class="field"><label>Monitor to DAC</label><label class="switch"><input type="checkbox" id="in-mon" ${inp.monitor ? "checked" : ""}><span></span></label></div>
        <div class="meters" style="align-self:center"><div class="meter"><div class="fill" id="in-l"></div></div><div class="meter"><div class="fill" id="in-r"></div></div></div>
      </div>
      <div class="muted" style="margin-top:6px">Linked: <span class="mono">${src}</span> → <span class="mono">${esc((inp.ports || []).join(", "))}</span></div>
      <div class="muted small" id="in-armed-note" style="margin-top:6px">${((inp.sources || []).filter((s) => s.enabled && s.record).length) > 1 ? (inp.sources.filter((s) => s.enabled && s.record).length + " sources armed for record — details on Signals.") : "This is the simple picker. Full meters, multi-source arming and routing are on the Signals patch panel."} <a href="#signals">Open Signals</a></div>
      <div class="risk ${inp.monitor ? "caution" : ""}" style="margin-top:8px">${inp.monitor ? "<b>!</b> Monitoring is on: the input plays through the DAC. A microphone near the speakers can feed back." : "Monitoring is off: the input goes to recordings only, never to the DAC."} There is no synth effect input yet; effects come later.</div>
      <div style="margin-top:10px"><button class="btn small" id="in-save">Save input</button></div>
    </div>
    ${zeros}
    ${firmwareCard(fw)}
    <div class="card">
      <div class="card-head"><h3>USB devices</h3></div>
      <table><tbody>${usb || '<tr><td class="empty" colspan="4">No USB devices connected.</td></tr>'}</tbody></table>
      <div class="lbl" style="margin:14px 0 4px">Bluetooth</div><div>${ble}</div>
    </div>`;
  $("#in-save").onclick = async () => {
    const mon = $("#in-mon").checked;
    const body = { source: $("#in-src").value, gain_db: parseFloat($("#in-gain").value), record: $("#in-rec").checked, monitor: mon };
    if (mon && !inp.monitor) {
      if (!(await ask("Send the input to the DAC?", "A microphone near the speakers can feed back. Keep the master level low the first time.", "Monitor to DAC"))) return;
      body.confirm = true;
    }
    try { await post("/input", body); toast("Input saved"); renderDevices(); } catch (e) { fail(e); }
  };
  $$("[data-snap]").forEach((b) => b.onclick = async () => {
    try { b.disabled = true; await post(`/devices/${encodeURIComponent(b.dataset.snap)}/snapshot`); toast("Profile stored from the device"); renderDevices(); } catch (e) { fail(e); b.disabled = false; }
  });
  $$("[data-reapply]").forEach((b) => b.onclick = async () => {
    const n = b.dataset.n;
    if (!(await ask("Send stored settings?", `Send ${esc(n)} stored setting(s) to this Trillium Zero. Settings live in its RAM until it restarts.`, "Send settings"))) return;
    try { b.disabled = true; const r = await post(`/devices/${encodeURIComponent(b.dataset.reapply)}/reapply`, { confirm: true }); toast(`Re-applied ${r.changed.length} setting(s)`); renderDevices(); } catch (e) { fail(e); b.disabled = false; }
  });
  $$("[data-tele]").forEach((b) => b.onclick = async () => {
    try {
      b.disabled = true;
      const r = await get(`/devices/${encodeURIComponent(b.dataset.tele)}/telemetry?hz=20&ms=1000`);
      const f = r.frames[r.frames.length - 1];
      $(`#tele-${CSS.escape(b.dataset.tele)}`).textContent = f ? `${r.frames.length} frames · pitch ${f.pitch.toFixed(1)}° · roll ${f.roll.toFixed(1)}° · accel ${f.accel.join(", ")} mg · touch ${f.touching ? (f.touch_pos * 100).toFixed(0) + "%" : "off"} · taps ${f.taps}` : "no frames";
    } catch (e) { fail(e); } finally { b.disabled = false; }
  });
  $$("[data-as-input]").forEach((b) => b.onclick = async () => {
    try { await post("/input", { source: b.dataset.asInput }); toast("Input source saved"); renderDevices(); } catch (e) { fail(e); }
  });
  $$("[data-mic]").forEach((b) => b.onchange = async () => {
    const on = b.checked;
    if (on && !(await ask("Start the microphone test stream?", "This writes ACTION 7 to the device. The stream appears as <span class=\"mono\">Trillium Zero Mic</span> and is not sent to the DAC unless you turn monitoring on.", "Start stream"))) {
      b.checked = false;
      return;
    }
    b.disabled = true;
    try {
      await post(`/devices/${encodeURIComponent(b.dataset.mic)}/mic`, { on, confirm: on });
      toast(on ? "Microphone test stream on" : "Microphone test stream off");
      renderDevices();
    } catch (e) { fail(e); b.checked = !on; b.disabled = false; }
  });
  bindZeroEditor();
  bindFirmware(fw || {});
  (d.zeros || []).forEach((z) => drawZeroPlot($("#plot-" + z.key), z.frames || []));
  if (!S.devTimer) S.devTimer = setInterval(tickDevices, 400);
}

function inputGlobFor(u) {
  const p = u.product || "";
  if (/yeti/i.test(p)) return "Yeti Nano*:capture_*";
  if (u.id === "1915:1025" || /composite/i.test(p)) return "USB Composite Device*:capture_*";
  return p ? `${p}*:capture_*` : "";
}

function tickDevices() {
  if (S.view !== "devices") { clearInterval(S.devTimer); S.devTimer = null; return; }
  get("/devices").then((d) => {
    for (const z of d.zeros || []) {
      const c = $("#plot-" + z.key);
      if (c) drawZeroPlot(c, z.frames || []);
      const live = $("#tele-live-" + z.key);
      const f = (z.frames || [])[(z.frames || []).length - 1];
      const strip = (z.sensors || []).some((s) => s.id === "trill" && s.state === "running");
      if (live && f) live.textContent = `pitch ${f.pitch.toFixed(1)}° · roll ${f.roll.toFixed(1)}°${strip ? " · " + (f.touching ? "touch " + (f.touch_pos * 100).toFixed(0) + "%" : "no touch") : ""} · taps ${f.taps}`;
      const sh = $("#sensors-" + z.key);
      if (sh) { const h = sensorsHtml(z); if (sh.dataset.h !== h) { sh.innerHTML = h; sh.dataset.h = h; } }
      const nh = $("#notepath-" + z.key);
      if (nh) { const h = notePathHtml(z); if (nh.dataset.h !== h) { nh.innerHTML = h; nh.dataset.h = h; } }
    }
  }).catch(() => {});
}

function drawZeroPlot(canvas, frames) {
  if (!canvas || !canvas.getContext) return;
  const ctx = canvas.getContext("2d");
  const w = canvas.width = Math.max(200, canvas.clientWidth || 600);
  const h = canvas.height = 140;
  const cs = getComputedStyle(document.body);
  const ink = cs.getPropertyValue("--text") || "#ddd";
  const dim = cs.getPropertyValue("--muted") || "#888";
  const acc = cs.getPropertyValue("--accent") || "#6cf";
  const met = cs.getPropertyValue("--meter") || "#e8a54b";
  ctx.clearRect(0, 0, w, h);
  ctx.strokeStyle = dim;
  ctx.globalAlpha = 0.35;
  ctx.beginPath();
  ctx.moveTo(0, h / 2); ctx.lineTo(w, h / 2);
  ctx.stroke();
  ctx.globalAlpha = 1;
  if (!frames.length) {
    ctx.fillStyle = dim;
    ctx.font = "12px ui-monospace, monospace";
    ctx.fillText("Waiting for sensor frames…", 8, 20);
    return;
  }
  const n = frames.length;
  const line = (key, color, scale) => {
    ctx.beginPath();
    ctx.strokeStyle = color;
    frames.forEach((f, i) => {
      const x = n === 1 ? w / 2 : i / (n - 1) * (w - 2) + 1;
      const y = h / 2 - (scale(f) / 90) * (h / 2 - 4);
      if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
    });
    ctx.stroke();
  };
  line("pitch", acc.trim() || "#6cf", (f) => f.pitch);
  line("roll", met.trim() || "#e8a54b", (f) => f.roll);
  ctx.fillStyle = dim;
  ctx.font = "11px ui-monospace, monospace";
  ctx.fillText("pitch", 8, 14);
  ctx.fillStyle = (met.trim() || "#e8a54b");
  ctx.fillText("roll", 52, 14);
}

const SENSOR_BADGE = {
  running: ["ok", "running"], on: ["ok", "on"], present: ["ok", "present"],
  off: ["off", "off"], not_fitted: ["off", "not fitted"], absent: ["off", "absent"], unavailable: ["off", "unavailable"], checking: ["off", "checking"],
  lost: ["caution", "lost"], disabled: ["caution", "disabled"],
};

// Sensor inventory table: state is always written as text, never colour alone.
function sensorsHtml(z) {
  const rows = (z.sensors || []).map((s) => {
    const b = SENSOR_BADGE[s.state] || ["off", s.state];
    return `<tr><th scope="row" style="font-weight:500;text-align:left">${esc(s.label)}</th><td><span class="badge ${b[0]}">${esc(b[1])}</span></td><td class="muted">${esc(s.detail)}</td></tr>`;
  }).join("") || `<tr><td class="empty" colspan="3">Waiting for the device.</td></tr>`;
  return `<table class="sensors"><caption class="sr">Sensors on this Trillium Zero</caption><thead><tr><th scope="col" style="text-align:left">Sensor</th><th scope="col" style="text-align:left">State</th><th scope="col" style="text-align:left">Detail</th></tr></thead><tbody>${rows}</tbody></table>`;
}

function notePathHtml(z) {
  const np = z.note_path || {};
  if (!np.summary) return "";
  return `<div class="muted" style="margin-top:8px">Notes come from: <span class="mono">${esc(np.summary)}</span> <span class="badge ${np.strike_ready ? "ok" : "caution"}">${np.strike_ready ? "strike ready" : "strikes play nothing"}</span></div>${np.hint ? `<div class="risk caution" style="margin-top:6px"><b>!</b> ${esc(np.hint)}</div>` : ""}`;
}

function zeroCard(z) {
  const h = z.hello || {}, st = z.status || {};
  const batt = st.battery === "present" ? `${st.charge_pct ?? "?"}% · ${st.battery_mv} mV${st.charging ? " · charging" : ""}` : (st.battery === "absent" ? "absent (switch off or unplugged)" : (st.battery || "—"));
  const rows = (z.params || []).map((p) => {
    const diff = p.stored != null && p.stored !== p.value;
    return `<tr><td class="mono muted">${p.id}</td><td>${esc(p.name)}</td><td class="mono">${p.value}</td><td class="mono ${diff ? "" : "muted"}">${p.stored ?? "—"}</td><td>${diff ? '<span class="badge caution">differs</span>' : ""}</td></tr>`;
  }).join("");
  const nd = (z.differs || []).length;
  const state = { stored: ["ok", "profile stored"], matches: ["ok", "matches profile"], differs: ["caution", "differs from profile"], none: ["off", "no profile"] }[z.profile_state] || ["off", z.profile_state || "—"];
  return `<div class="card">
    <div class="card-head"><h3>Trillium Zero</h3><span class="muted mono" style="margin-left:8px">${esc(z.key)}</span><span class="spacer"></span>
      ${z.found ? "" : '<span class="badge off">disconnected</span> '}<span class="badge ${state[0]}">${esc(state[1])}</span></div>
    ${z.error ? `<div class="risk caution"><b>!</b> ${esc(z.error)}</div>` : ""}
    <div class="row">
      <div class="field"><label>Firmware</label><div class="mono">${esc(h.firmware || "—")}</div></div>
      <div class="field"><label>Battery</label><div class="mono">${esc(batt)}</div></div>
      <div class="field"><label>Link</label><div class="mono">${esc(st.link || "—")}</div></div>
      <div class="field"><label>Read</label><div class="mono">${esc(z.read_at_text || "—")}</div></div>
      <div class="field"><label>Profile</label><div class="mono">${z.profile ? esc(z.profile.captured_text) + " · " + z.profile.count + " settings" : "—"}</div></div>
    </div>
    ${z.reconnected && nd && z.manual ? `<div class="risk caution" style="margin-top:8px"><b>!</b> Reconnected with ${nd} setting(s) different from its stored profile. Restore on connect is off, so nothing is sent until you re-apply.</div>` : ""}
    <section aria-labelledby="sens-h-${esc(z.key)}" style="margin-top:12px">
      <div class="lbl" id="sens-h-${esc(z.key)}" style="margin-bottom:4px">Sensors</div>
      <div id="sensors-${esc(z.key)}" aria-live="polite">${sensorsHtml(z)}</div>
      <div id="notepath-${esc(z.key)}" aria-live="polite">${notePathHtml(z)}</div>
    </section>
    <canvas id="plot-${esc(z.key)}" width="600" height="140" style="width:100%;height:140px;margin-top:10px;border-radius:6px;background:rgba(0,0,0,0.2)"></canvas>
    <div class="muted" style="margin-top:4px">Live sensors at 20 Hz · <span class="mono" id="tele-live-${esc(z.key)}"></span>. Pitch and roll also leave the patch panel as <span class="mono">Trillium Synth:zero_motion</span> (MIDI CC 16 / 17 / 18), not connected automatically.</div>
    <div class="row" style="margin-top:10px;align-items:center">
      <div class="field"><label>Microphone test stream</label><label class="switch"><input type="checkbox" data-mic="${esc(z.key)}" ${z.mic ? "checked" : ""} ${z.found ? "" : "disabled"}><span></span></label></div>
      <div class="muted" style="flex:1">${z.mic ? "On: 16 kHz PDM capture, resampled to 48 kHz as <span class=\"mono\">Trillium Zero Mic</span> (selectable as the input strip; DAC monitor stays off unless confirmed). Stored in this device's profile and restored on reconnect." : "Off at firmware boot. Turning it on writes ACTION 7 to the device and opens the PCM port. Not part of the instrument mapping."}</div>
    </div>
    <div style="margin:10px 0;display:flex;gap:8px;align-items:center">
      <button class="btn small ghost" data-snap="${esc(z.key)}" ${z.found ? "" : "disabled"}>Store current settings as profile</button>
      ${nd && z.found ? `<button class="btn small" data-reapply="${esc(z.key)}" data-n="${nd}">Re-apply ${nd} stored setting(s)…</button>` : ""}
      <button class="btn small ghost" data-tele="${esc(z.key)}" ${z.found ? "" : "disabled"}>Sample sensors</button>
      <span class="muted mono" id="tele-${esc(z.key)}"></span>
    </div>
    ${zeroEditor(z)}
    <details class="zraw"><summary class="muted small">All ${(z.params || []).length} settings by number (device and stored values)</summary><div class="tbl-scroll"><table><thead><tr><th>#</th><th>Setting</th><th>Device</th><th>Stored</th><th></th></tr></thead><tbody>${rows}</tbody></table></div></details>
  </div>`;
}

// Optional links to websites follow Settings, Internet use (on unless switched off).
function webLinksOn() { const n = (S.sys && S.sys.network) || (S.settings && S.settings.network); return !n || n.web_links !== false; }

async function renderSettingsBase() {
  let r, recs, ver = {}, eps = [], aud = { sinks: [] };
  try { r = await get("/settings"); recs = await get("/recordings"); } catch (e) { fail(e); return; }
  // About, API reference and the DAC list are extras: the page works without them.
  let smp;
  [ver, eps, aud, smp] = await Promise.all([get("/versions").catch(() => ({})), get("/endpoints").catch(() => []), get("/audio/devices").catch(() => ({ sinks: [] })), S.samples ? Promise.resolve(S.samples) : get("/library/samples").catch(() => null)]);
  if (smp && !S.samples) S.samples = smp;
  if (S.view !== "settings") return;
  const st = r.settings; S.settings = st;
  const net = st.network || {};
  const sys = S.sys || {};
  const recRows = recs.recordings.slice(0, 12).map((c) => `<tr><td class="mono small">${esc(c.id)}</td><td class="muted small">${esc(c.created.replace("T", " ").slice(0, 19))}</td><td class="num">${c.duration_s.toFixed(1)} s</td><td>${c.filed ? `<span class="badge ok">filed</span>` : `<span class="badge caution">only on this device</span>`}</td></tr>`).join("") || `<tr><td class="empty" colspan="4">No recordings yet. Press Rec in the header to make one.</td></tr>`;
  const locs = ["~/.local/share/trillium-base/recordings", "/srv/library/pilab-library/recordings"];
  if (!locs.includes(st.recording.location)) locs.push(st.recording.location);
  const urls = [`http://${(sys.hostname || "pilab")}.local:${sys.port || 8410}/`].concat((sys.addresses || []).filter((a) => !a.includes(":")).map((a) => `http://${a}:${sys.port || 8410}/`));
  $("#main").innerHTML = head("Settings", "Recording, archival, audio, MIDI and network. Each switch shows what it changes.", `<button class="btn primary" id="set-save">Save settings</button>`) + `
  <div class="grid g2">
    <div class="card">
      <div class="card-head"><h3>Local recording</h3><span class="spacer"></span><label class="switch"><input type="checkbox" id="rec-en" ${st.recording.enabled ? "checked" : ""}><span></span></label></div>
      <div class="risk">Records the synth output (post limiter) as 32-bit float WAV with a record card, and the audio input strip when recording of the input is on. Local may be enough; recordings are masters until filed to the NAS Archive.</div>
      <div class="row" style="margin-top:10px">
        <div class="field" style="flex:1"><label>Location</label><select id="rec-loc">${locs.map((l) => `<option ${l === st.recording.location ? "selected" : ""}>${esc(l)}</option>`).join("")}</select></div>
        <div class="field"><label>Stop below (MB free)</label><input class="input mono" id="rec-min" type="number" min="256" value="${st.recording.min_free_mb}" style="width:110px"></div>
        <div class="field"><label>Warn unfiled after (h)</label><input class="input mono" id="rec-warn" type="number" min="1" value="${st.recording.unfiled_warn_hours}" style="width:110px"></div>
      </div>
      <div class="lbl" style="margin:14px 0 4px">Recent recordings · <span class="mono" style="text-transform:none;letter-spacing:0">${esc(recs.location)}</span></div>
      <table><tbody>${recRows}</tbody></table>
    </div>
    <div class="card">
      <div class="card-head"><h3>Archive to NAS</h3><span class="spacer"></span><span class="badge ${r.archive_state === "ready" ? "ok" : r.archive_state === "off" ? "off" : "caution"}">${esc(r.archive_state)}</span><label class="switch"><input type="checkbox" id="arc-en" ${st.archive.enabled ? "checked" : ""}><span></span></label></div>
      <div class="risk ${st.archive.enabled ? "caution" : ""}">${st.archive.enabled ? "<b>!</b> " : ""}${esc(r.archive_text)}</div>
      <div class="row" style="margin-top:10px">
        <div class="field"><label>Mode</label><select id="arc-mode"><option value="manual" ${st.archive.mode === "manual" ? "selected" : ""}>Manual (file from the console)</option><option value="after-each" ${st.archive.mode === "after-each" ? "selected" : ""}>After each recording</option></select></div>
        <div class="field" style="flex:1"><label>Target share</label><input class="input mono" id="arc-target" value="${esc(st.archive.target)}" placeholder="//nas-host/Recordings"></div>
      </div>
      <div class="kv" style="margin-top:10px">
        <span class="k">Account</span><span class="v">${esc(st.archive.account)} (write-only to that share)</span>
        <span class="k">Credentials</span><span class="v">${esc(st.archive.credentials_file)} (root-only, never shown)</span>
        <span class="k">Files land in</span><span class="v">the target share, one folder per recording</span>
      </div>
      <div class="muted small" style="margin-top:8px">Nothing is mounted or copied until the NAS account exists and a test login passes. Archive copies never delete the local master automatically.</div>
    </div>
    <div class="card">
      <div class="card-head"><h3>Internet use</h3><span class="spacer"></span><span class="badge ${net.offline ? "off" : "ok"}">${net.offline ? "offline" : "online"}</span></div>
      <div class="risk">This unit works without the internet. Music, Spoken, Listen, Synth, scenes, recordings, NAS and SMB libraries and other units on this network never need it. Album art and names come from the files, their folders (cover.jpg, folder.jpg) and the copy kept on this unit.</div>
      <div class="row" style="margin-top:10px"><label class="switch"><input type="checkbox" id="net-offline" ${net.offline ? "checked" : ""}><span></span></label><span>Offline mode: this unit makes no internet requests. Only a radio station you press Play on is opened.</span></div>
      <div class="lbl" style="margin:14px 0 6px">When online</div>
      <div class="row"><label class="switch"><input type="checkbox" id="net-logos" ${net.radio_art !== false ? "checked" : ""}><span></span></label><span>Radio cover art: station logos and the cover a station sends for what is playing</span></div>
      <div class="muted small" style="margin:2px 0 8px">Fetched once with a short timeout and kept on this unit, so it also shows offline. Off, or when a fetch fails: art already on this unit still shows; otherwise the station logo or its initials.</div>
      <div class="row"><label class="switch"><input type="checkbox" id="net-dir" ${net.radio_directory !== false ? "checked" : ""}><span></span></label><span>Search directory on the Radio page (radio-browser.info)</span></div>
      <div class="row" style="margin-top:8px"><label class="switch"><input type="checkbox" id="net-fw" ${net.firmware_release !== false ? "checked" : ""}><span></span></label><span>Check for firmware reads the latest release from GitHub</span></div>
      <div class="row" style="margin-top:8px"><label class="switch"><input type="checkbox" id="net-links" ${net.web_links !== false ? "checked" : ""}><span></span></label><span>Show links to websites (MusicBrainz, station sites). A link opens only when you click it.</span></div>
      <div class="muted small" style="margin-top:10px" id="net-more">Online album art lookup: not used. Background station re-checks are set in the Radio card and updates in the Updates card; offline mode stops both. Full list: docs/NETWORK.md.</div>
    </div>
    <div class="card">
      <div class="card-head"><h3>Audio</h3></div>
      <div class="field"><label>Synth outputs connect to</label><input class="input mono" id="aud-out" value="${esc(st.audio.output_ports.join(", "))}"></div>
      <div class="field" style="margin-top:8px"><label>DAC sink (watchdog)</label><input class="input mono" id="aud-sink" list="aud-sinks" value="${esc(st.audio.dac_sink)}"><datalist id="aud-sinks">${(aud.sinks || []).filter((k) => !k.airplay).map((k) => `<option value="${esc(k.name)}">${esc(k.description || k.kind || "")}</option>`).join("")}</datalist></div>
      <div class="row" style="margin-top:10px"><label class="switch"><input type="checkbox" id="aud-start" ${st.audio.start_engine ? "checked" : ""}><span></span></label><span>Start the synth when the service starts (fade-in, −18 dBFS max)</span></div>
      <div class="row" style="margin-top:10px"><label class="switch"><input type="checkbox" id="aud-bp" ${st.audio.music_bit_perfect ? "checked" : ""}><span></span></label><span>Bit-perfect music</span><span class="muted small" id="aud-bp-st"></span></div>
      <div class="muted small" style="margin-top:4px">When the synth is idle and player volume is 100%, music plays at the file's own rate and bit depth; otherwise everything runs at 48 kHz.</div>
      <div class="lbl" style="margin:14px 0 6px">Dropout watchdog</div>
      <div class="row"><label class="switch"><input type="checkbox" id="wd-en" ${st.watchdog.enabled ? "checked" : ""}><span></span></label><span>Suspend and resume the DAC sink after</span>
        <input class="input mono" id="wd-rate" aria-label="Dropouts per second" type="number" min="1" step="1" value="${st.watchdog.xruns_per_s}" style="width:70px"><span>dropouts/s for</span>
        <input class="input mono" id="wd-hold" aria-label="Seconds over the limit" type="number" min="2" step="1" value="${st.watchdog.hold_s}" style="width:70px"><span>s</span></div>
      <div class="muted small" style="margin-top:6px">Causes about one second of silence on the DAC when it fires. Cooldown ${st.watchdog.cooldown_s} s.</div>
      <div class="lbl" style="margin:14px 0 6px">Audio devices</div>
      <div class="row"><button class="btn ghost" id="aud-restart" data-restart-audio>Restart audio devices</button><span class="muted small" id="aud-restart-st"></span></div>
      <div class="muted small" style="margin-top:6px">Restarts WirePlumber so a USB microphone or sound card that is plugged in but not set up by PipeWire is taken up (a few seconds; playback may pause). Volumes are kept. When a USB card stays unclaimed for more than 10 s, this runs once by itself, at most every 10 minutes and never during a take.</div>
    </div>
    <div class="card">
      <div class="card-head"><h3>MIDI</h3></div>
      <div class="row"><label class="switch"><input type="checkbox" id="midi-auto" ${st.midi.autoconnect ? "checked" : ""}><span></span></label><span>Connect new MIDI sources automatically (Trillium and other USB MIDI devices, ALSA apps)</span></div>
      <div class="field" style="margin-top:8px"><label>Never connect (globs, comma separated)</label><input class="input mono" id="midi-ignore" value="${esc(st.midi.ignore.join(", "))}" placeholder="*Midi Through*"></div>
      <div class="lbl" style="margin:14px 0 6px">Known devices (matched in order)</div>
      ${st.midi.devices.map((d) => `<div class="kv" style="margin-bottom:8px">
        <span class="k">${esc(d.label)}</span><span class="v">device:${esc(d.id)}</span>
        <span class="k">USB ids</span><span class="v">${esc(d.usb_ids.join(", ") || "—")}</span>
        <span class="k">Name starts with</span><span class="v">${esc(d.name_prefixes.join(", ") || "—")}</span>
        <span class="k">BLE alias</span><span class="v">${esc(d.ble_aliases.join(", ") || "—")}</span>
        <span class="k">Routed cables</span><span class="v">${d.route_cables.length ? d.route_cables.join(", ") : "all"}</span>
      </div>${d.note ? `<div class="muted small" style="margin-bottom:8px">${esc(d.note)}</div>` : ""}`).join("")}
      <div class="muted small">Edit <code>[[midi.devices]]</code> in <code>~/.config/trillium-base/settings.toml</code> on the device, then restart <code>tbased</code>.</div>
      <div class="lbl" style="margin:14px 0 6px">Network and pairing</div>
      <div class="kv">
        <span class="k">Console</span><span class="v">${urls.map(esc).join("<br>")}</span>
        <span class="k">mDNS</span><span class="v">_trillium-base._tcp · _pilab._tcp · _http._tcp</span>
        <span class="k">Device id</span><span class="v">${esc(sys.device_id || "")}</span>
      </div>
      <div class="risk caution" style="margin-top:10px"><b>!</b> The console is plain HTTP on the LAN. Anyone on this network with the pairing token can change the sound. On venue networks, prefer a direct cable.</div>
      <div class="row" style="margin-top:10px"><button class="btn ghost small" id="forget">Forget token in this browser</button><span class="muted small">New token on the device: <code>trillium-base pair --rotate</code></span></div>
    </div>
    <div class="card">
      <div class="card-head"><h3>Radio</h3></div>
      <div class="row"><label for="radio-bg" style="margin-right:8px">Background re-check of stations</label>
        <select class="input" id="radio-bg">${["off", "daily", "weekly"].map((v) => `<option value="${v}" ${((st.radio || {}).background_check || "off") === v ? "selected" : ""}>${v[0].toUpperCase() + v.slice(1)}</option>`).join("")}</select></div>
      <div class="muted small" style="margin-top:6px">Every station is checked when it is first added and again just before you press Play. This adds a background pass: Off never re-checks in the background; Daily and Weekly (opt-in) re-check each station about once a day or once a week, one station at a time, spread evenly over the period. A check opens the stream for a few seconds and never touches playback.</div>
    </div>
    <div class="card">
      <div class="card-head"><h3>About</h3></div>
      <div class="about-brand"><img src="/brand/lockup-primary.svg" alt="Trillium"><span class="muted">Base · Console</span></div>
      <div class="kv">
        <span class="k">Console</span><span class="v">${esc((ver.console && ver.console.version) || (S.info && S.info.version) || "—")} · <span class="mono">${esc((ver.console && ver.console.commit) || (S.info && S.info.commit) || "")}</span></span>
        <span class="k">Device</span><span class="v">${esc(sys.hostname || (S.info && S.info.hostname) || "—")} · ${esc(sys.device_id || "")}</span>
        <span class="k">Hardware</span><span class="v small">${esc(ver.model || "—")}</span>
        <span class="k">OS · kernel</span><span class="v small">${esc(ver.os || "—")} · ${esc(ver.kernel || "—")}</span>
        <span class="k">Audio</span><span class="v small">PipeWire ${esc(ver.pipewire || "—")}</span>
        <span class="k">Licence</span><span class="v small">GPL-3.0-or-later OR commercial</span>
      </div>
      <div class="credits"><div class="lbl">Sound credits</div>
        ${((smp && smp.banks) || []).filter((b) => b.credit).map((b) => `<div class="small">${esc(b.title)}: ${esc(b.credit)}</div>`).join("")}
        <div class="small">FreePats and VCSL sample banks: CC0 1.0. FluidR3 GM SoundFont (FluidSynth): MIT. ZynAddSubFX and its banks: GPL-2.0-or-later.</div>
      </div>
      <div class="about-links">
        <a href="https://m-of-n.com/ambient-lab/trillium/base/" target="_blank" rel="noopener noreferrer">Trillium Base</a>
        <a href="https://github.com/nymble/trillium-base" target="_blank" rel="noopener noreferrer">Source</a>
        <a href="https://github.com/nymble/trillium-base/releases" target="_blank" rel="noopener noreferrer">Releases</a>
        <a href="mailto:support@m-of-n.com">Support</a>
      </div>
      <div class="muted small" style="margin-top:12px">Copyright (C) 2026 Paul Lambert. Trillium, Trillium Base, Trillium Console, Trillium Synth, Ambient Lab and the Rhodonea mark are trademarks of the copyright holder (see NOTICE.md). The licences cover the code, not the names and marks.</div>
    </div>
    <div class="card">
      <div class="card-head"><h3>Network audio</h3><span class="spacer"></span><span class="badge off" id="na-state">…</span></div>
      <div class="risk">AES67 streams (48 kHz, 24-bit, 1 ms packets) and hub mix buses, on this network segment only. Everything here is off until you switch it on; it runs in its own audio client, so the main audio keeps playing when streams change.</div>
      <p class="muted small" style="margin-top:8px">Choose one mode. AirPlay 2 receive and the shared clock cannot run together: they both need UDP ports 319 and 320.</p>
      <div class="field" style="margin-top:10px"><label>Mode</label><select id="sys-profile"><option value="airplay" ${(st.system.profile !== "multi-device" && st.system.profile !== "multi-unit") ? "selected" : ""}>AirPlay</option><option value="multi-device" ${(st.system.profile === "multi-device" || st.system.profile === "multi-unit") ? "selected" : ""}>Multi-device</option></select></div>
      <div class="muted small" id="sys-profile-help" style="margin-top:6px"></div>
      <details class="zraw"><summary class="muted small">How to use</summary>
        <div class="muted small">
          <p><b>Receive a stream.</b> Click Look for streams, wait a few seconds, then Receive on a row and switch that receive on. Or add a receive with the multicast group and port you were given.</p>
          <p><b>Send a stream.</b> Add a send (a short id, a multicast group such as 239.69.83.1, port 5004). Point a bus at it, or set a source. Tick “loop to this unit” only to hear it back here. Switch the send on; other units will see the announcement.</p>
          <p><b>Build a hub bus.</b> Add a bus, add inputs (recv:id, a capture, or monitor:dac), set gain, mute and delay in whole samples, and choose an output: the DAC, an AirPlay speaker, a send, or none. A bus cannot feed itself.</p>
          <p>Saved with Save settings. Streams stay as you left them. CLI: <code>trillium-base net status | show | set FILE | mode | ptp | discover | off</code></p>
        </div>
      </details>
      <div id="na-body" style="margin-top:12px"><div class="muted small">Loading…</div></div>
    </div>
    <div class="card">
      <div class="card-head"><h3>API reference</h3><span class="spacer"></span><span class="muted small mono">GET /api/v1/endpoints</span></div>
      <div class="muted small" style="margin-bottom:8px">Everything this console does goes through this API. Send the pairing token as a Bearer token.</div>
      <div class="api-list">${eps.length ? eps.map((e) => `<div><span class="m">${esc(e.method)}</span><span class="p">${esc(e.path.replace("/api/v1", ""))}</span><span class="d">${esc(e.what)}</span></div>`).join("") : `<div class="empty-state">The endpoint list is not available.</div>`}</div>
    </div>
    <div class="card" id="upd-card">
      <div class="card-head"><h3>Updates</h3><span class="spacer"></span><span class="badge off" id="upd-state">…</span></div>
      <div class="muted small">New versions of the console and its tools, signed by the Trillium Base release key and checked before anything is installed. The previous build is kept; if the console does not come back within 10 seconds the update is undone automatically.</div>
      <div id="upd-body" style="margin-top:12px"><div class="muted small">Loading…</div></div>
      <details class="zraw"><summary class="muted small">How to use</summary>
        <div class="muted small">
          <p><b>Mode.</b> Off: nothing is checked. Notify: checks in the window and shows what is available here; you choose when to install. Automatic: installs inside the window.</p>
          <p><b>Channel.</b> Stable takes full releases only. Beta also takes pre-releases (test builds for beta testers).</p>
          <p><b>Window.</b> Local time for timed checks and installs, such as 03:00-05:00, so a restart never interrupts playing. Check now and Install ignore it. Installing restarts the console (a few seconds); playback in the music player continues.</p>
          <p>CLI: <code>trillium-base update status | check | apply | rollback</code>. Log: <code>~/.local/share/trillium-base/updates/update.log</code></p>
        </div>
      </details>
    </div>
    <div class="card" id="sysd-card">
      <div class="card-head"><h3>System drive</h3><span class="spacer"></span><button class="btn small ghost" id="sysd-refresh">Check again</button></div>
      <div class="muted small">Where this unit started from, how its bootloader is set up, and whether an attached NVMe drive is fit to hold the system. Read-only: nothing here changes a drive.</div>
      <div id="sysd-body" style="margin-top:12px"><div class="muted small">Loading…</div></div>
      <details class="zraw"><summary class="muted small">What the verdicts mean</summary>
        <div class="muted small">
          <p><b>Ready to install</b>: big enough for two system slots and /data, healthy, PCIe link at full speed. <b>Works, slow link</b>: usable, but the link runs below 5 GT/s; check the ribbon cable. <b>Health warning</b>: SMART reports wear, errors or heat, or gave no answer. <b>Not usable</b>: failing, read-only, too small, link down, or in use.</p>
          <p><b>Install the system here…</b> appears under a drive that can take the system. It shows the plan, asks you to type ERASE, then to press the power button once. Command line: <code>trillium-base system drives [--json]</code> and <code>trillium-base system install DRIVE_ID</code>. Help: docs/system-drive.md.</p>
        </div>
      </details>
    </div>
    <div class="card" id="drv-card">
      <div class="card-head"><h3>Drives</h3><span class="spacer"></span><label class="row tight muted small" title="After Eject, power the drive's USB port off so it spins down"><input type="checkbox" id="drv-poweroff" checked> power off after Eject</label></div>
      <div class="muted small">USB drives for the library, staging, archives and recordings. A registered drive is checked and mounted when you plug it in. Use <b>Eject</b> before unplugging; its library items stay listed (marked offline) until it is back.</div>
      <div id="drv-body" style="margin-top:12px"><div class="muted small">Loading…</div></div>
      <details class="zraw"><summary class="muted small">How to use</summary>
        <div class="muted small">
          <p><b>New drive.</b> Plug it in: it appears under New drives. Add gives it a name, a role and an access mode (read-only unless you choose writable). Ignore hides it; the system leaves it alone.</p>
          <p><b>Unplugging.</b> Press Eject and wait for “safe to unplug”. Eject stops anything playing from the drive and waits for open files first. A drive pulled out without Eject is shown as removed, and is checked before it is used again.</p>
          <p><b>Checks.</b> Every writable drive is checked before it is mounted. If the check finds problems it is mounted read-only; Repair fixes the filesystem (the drive is unmounted while it runs). Check runs a read-only check at any time.</p>
          <p>Command line: <code>trillium-base storage list | eject NAME | attach NAME | check NAME | repair NAME --yes</code>. Help: docs/storage.md.</p>
        </div>
      </details>
    </div>
    <div class="card" id="dt-card">
      <div class="card-head"><h3>Drive tests</h3><span class="spacer"></span><span class="badge off" id="dt-state">idle</span></div>
      <div class="muted small">Step-by-step tests of the drive manager for a person standing at the unit: unplug without Eject, a drive that fails its check, repair, and exFAT, ext4 and NTFS drives. It tells you what to do ("Unplug the drive now"), detects each event, checks the result and keeps a report. It never formats a drive and never writes a file to one; the drive 5TB_01 is never used. Use a spare drive.</div>
      <div id="dt-body" style="margin-top:12px"><div class="muted small">Loading…</div></div>
      <details class="zraw"><summary class="muted small">How to use</summary>
        <div class="muted small">
          <p>Pick a case and a registered drive (the NTFS case takes a plugged-in drive that is not registered). Type the drive's name to confirm, then press Start. Follow the prompts; each one waits until the unit sees what you did.</p>
          <p>Command line: <code>trillium-base drivetest list | run CASE DRIVE | status | abort | report</code>. Reports are kept on the unit in <code>~/.local/share/trillium-base/drivetests/</code>. Help: docs/drivetest.md.</p>
        </div>
      </details>
    </div>
  </div>`;
  $("#arc-en").addEventListener("change", (e) => toast(e.target.checked ? "Archival on: copies recordings to the NAS share once it is configured. It is not configured yet, so nothing will be copied." : "Archival off: recordings stay on this device."));
  $("#rec-en").addEventListener("change", (e) => toast(e.target.checked ? "Local recording allowed. Uses space on the selected drive." : "Local recording off."));
  renderNetAudio();
  renderUpdates();
  renderSystemDrive();
  $("#sysd-refresh").addEventListener("click", renderSystemDrive);
  renderDrives();
  renderDriveTest();
  const modeHelp = () => { const el = $("#sys-profile-help"); if (el) el.textContent = $("#sys-profile").value === "multi-device" ? "Multi-device: units share a clock over PTP, AirPlay 2 receive stops, and Energy-Efficient Ethernet is switched off on eth0. That can drop the network link for a few seconds." : "AirPlay (default): phones and Macs can play to this unit; the shared clock is off; Energy-Efficient Ethernet is left as negotiated (or turned back on if this unit switched it off)."; };
  modeHelp();
  $("#sys-profile").addEventListener("change", modeHelp);
  $("#forget").addEventListener("click", () => { localStorage.removeItem("tbase.token"); S.token = ""; syncArtCookie(); showPair("Token forgotten."); });
  if (st.audio.music_bit_perfect) get("/music/status").then((m) => {
    const bp = m && m.player && m.player.bit_perfect; const el = $("#aud-bp-st");
    if (el && bp) el.textContent = bp.active ? `· now playing at ${bp.rate / 1000} kHz` : `· waiting: ${bp.reason}`;
  }).catch(() => {});
  $("#set-save").addEventListener("click", async () => {
    const n = JSON.parse(JSON.stringify(st));
    n.recording.enabled = $("#rec-en").checked; n.recording.location = $("#rec-loc").value; n.recording.min_free_mb = +$("#rec-min").value; n.recording.unfiled_warn_hours = +$("#rec-warn").value;
    n.archive.enabled = $("#arc-en").checked; n.archive.mode = $("#arc-mode").value; n.archive.target = $("#arc-target").value.trim();
    n.audio.output_ports = $("#aud-out").value.split(",").map((s) => s.trim()).filter(Boolean); n.audio.dac_sink = $("#aud-sink").value.trim(); n.audio.start_engine = $("#aud-start").checked; n.audio.music_bit_perfect = $("#aud-bp").checked;
    n.watchdog.enabled = $("#wd-en").checked; n.watchdog.xruns_per_s = +$("#wd-rate").value; n.watchdog.hold_s = +$("#wd-hold").value;
    n.system = n.system || {};
    const prev = (st.system.profile === "multi-device" || st.system.profile === "multi-unit") ? "multi-device" : "airplay";
    n.system.profile = $("#sys-profile").value;
    if (prev !== n.system.profile) {
      const msg = n.system.profile === "multi-device"
        ? "Multi-device mode starts the shared clock, stops AirPlay 2 receive (phones and Macs will not be able to play to this unit), and switches Energy-Efficient Ethernet off on eth0. That can drop the network link for a few seconds. Continue?"
        : "AirPlay mode stops the shared clock, starts AirPlay 2 receive, and turns Energy-Efficient Ethernet back on if this unit switched it off. Turning EEE on can also drop the link for a few seconds. Continue?";
      if (!confirm(msg)) return;
    }
    n.network = Object.assign({}, n.network || {}, { offline: $("#net-offline").checked, radio_art: $("#net-logos").checked, radio_directory: $("#net-dir").checked, firmware_release: $("#net-fw").checked, web_links: $("#net-links").checked });
    n.radio = n.radio || {};
    n.radio.background_check = $("#radio-bg").value;
    n.midi.autoconnect = $("#midi-auto").checked; n.midi.ignore = $("#midi-ignore").value.split(",").map((s) => s.trim()).filter(Boolean);
    try { await put("/settings", n); toast("Settings saved"); renderSettings(); } catch (e) { fail(e); }
  });
}

// ------------------------------------------------------------------ drives (Settings card)
const SYSD_MEDIUM = { sd: "SD card", nvme: "NVMe drive", usb: "USB drive", other: "Disk" };
const SYSD_VERDICT = { ready: ["ok", "ready to install"], slow_link: ["caution", "works, slow link"], health_warning: ["caution", "health warning"], not_usable: ["clip", "not usable"], system: ["ok", "running system"] };
const sysdGiB = (b) => b == null ? "—" : (b >= 1024 ** 4 ? (b / 1024 ** 4).toFixed(1) + " TiB" : (b / 1024 ** 3).toFixed(b >= 10 * 1024 ** 3 ? 0 : 1) + " GiB");
async function renderSystemDrive() {
  const box = $("#sysd-body"); if (!box) return;
  const btn = $("#sysd-refresh"); if (btn) btn.disabled = true;
  let r;
  try { r = await get("/system/drives"); } catch (e) { box.innerHTML = `<div class="muted small">${esc(e.message || e)}</div>`; if (btn) btn.disabled = false; return; }
  if (btn) btn.disabled = false;
  if (!$("#sysd-body")) return;
  const b = r.boot || {}, bl = r.bootloader || {};
  const started = b.disk ? `${SYSD_MEDIUM[b.medium] || "Disk"} (${b.disk})${b.partition ? `, boot partition ${b.partition}` : ""}${b.tryboot ? ", trial boot" : ""}` : "unknown";
  const order = bl.boot_order ? `${bl.boot_order} (${(bl.boot_order_sources || []).map((x) => SYSD_MEDIUM[x] || x).join(", ")})` : "unknown";
  const drive = (d) => {
    const v = SYSD_VERDICT[(d.verdict || {}).state];
    const h = d.health;
    const health = h ? [h.passed === false ? "FAILING" : h.passed ? "passed" : null, h.temperature_c != null ? `${h.temperature_c} °C` : null, h.percentage_used != null ? `${h.percentage_used}% of rated life used` : null, `${h.media_errors} media errors`].filter(Boolean).join(" · ") : (d.medium === "nvme" ? "no report" : "");
    const parts = (d.partitions || []).map((p) => `${esc(p.name)} ${sysdGiB(p.size_bytes)} ${esc(p.fstype || "")} ${esc(p.label || "")}${(p.mounts || []).length ? ` on <span class="mono">${esc(p.mounts.join(", "))}</span>` : ""}`).join("<br>");
    return `<div class="sysd-drive" style="border-top:1px solid var(--line,#333);padding:10px 0">
      <div class="row" style="gap:8px;align-items:center;flex-wrap:wrap"><b>${esc(SYSD_MEDIUM[d.medium] || "Disk")}</b><span class="muted small">${esc(d.model || d.name)} · ${sysdGiB(d.size_bytes)}</span>${v ? `<span class="badge ${v[0]}">${v[1]}</span>` : ""}<span class="spacer"></span><span class="muted small mono">${esc(d.name)}</span></div>
      ${(d.verdict && d.verdict.reasons || []).length ? `<ul class="small" style="margin:6px 0 0 18px;padding:0">${d.verdict.reasons.map((x) => `<li>${esc(x)}</li>`).join("")}</ul>` : ""}
      <div class="kv" style="margin-top:6px">
        ${d.link ? `<span class="k">PCIe link</span><span class="v small">${d.link.speed_gts} GT/s x${d.link.width}${d.link.max_speed_gts ? ` (up to ${d.link.max_speed_gts} GT/s x${d.link.max_width || "?"})` : ""}</span>` : ""}
        ${health ? `<span class="k">Health</span><span class="v small">${esc(health)}</span>` : ""}
        ${h && h.written_bytes != null ? `<span class="k">Written</span><span class="v small">${sysdGiB(h.written_bytes)}${h.power_on_hours != null ? ` · ${h.power_on_hours} hours on` : ""}</span>` : ""}
        <span class="k">Partitions</span><span class="v small">${parts || "none"}</span>
      </div>
      ${d.medium === "nvme" && SYSD_INSTALLABLE.includes((d.verdict || {}).state) ? `<div class="row" style="margin-top:8px"><button class="btn small primary" data-sysd-install="${esc(d.id)}">Install the system here…</button></div>` : ""}
      </div>`;
  };
  box.innerHTML = `<div class="kv">
      <span class="k">Started from</span><span class="v small">${esc(started)}</span>
      <span class="k">Bootloader</span><span class="v small">${esc(bl.version || "version unknown")}</span>
      <span class="k">Start-up order</span><span class="v small">${esc(order)}</span>
      <span class="k">PCIE_PROBE</span><span class="v small">${bl.pcie_probe === true ? "on" : bl.pcie_probe === false ? "off" : "not set"}</span>
    </div>
    ${(r.drives || []).map(drive).join("") || `<div class="muted small">No drives found.</div>`}
    ${(r.setup_needs || []).length ? `<div class="lbl" style="margin-top:12px">Installing on NVMe would also</div><ul class="small" style="margin:4px 0 0 18px;padding:0">${r.setup_needs.map((x) => `<li>${esc(x)}</li>`).join("")}</ul>` : ""}
    <div id="sysd-install" style="margin-top:12px"></div>
    <div id="sysu" style="margin-top:12px"></div>`;
  box.querySelectorAll("[data-sysd-install]").forEach((b) => b.addEventListener("click", () => sysdPlan(b.dataset.sysdInstall)));
  sysdPoll();
  sysuRender();
}

// ---- A/B system updates (docs/system-updates.md): check, write the idle slot, try, commit
const SYSU_TEXT = {
  checked: "Checked; not written yet.",
  writing: "Writing into the idle slot. The unit keeps playing.",
  written: "Written. Restart once to try it; if it does not come up, the unit returns to this version by itself.",
  trying: "Restarting into the new version…",
  committed: "Now running the new version; it is the normal start.",
  trial_failed: "The new version did not come up, so the unit went back.",
  failed: "The update stopped.",
};
let sysuTimer;
async function sysuRender() {
  clearTimeout(sysuTimer);
  const box = $("#sysu"); if (!box) return;
  let v;
  try { v = await get("/system/update/status"); } catch (e) {
    // While an update is being written the console may restart; keep asking.
    if (S.sysuWriting) { box.insertAdjacentHTML("afterbegin", box.querySelector(".sysu-wait") ? "" : `<div class="small muted sysu-wait">The console is not answering; the update continues on the unit. Trying again…</div>`); sysuTimer = setTimeout(sysuRender, 3000); }
    else box.innerHTML = "";
    return;
  }
  if (!$("#sysu")) return;
  const st = v.status;
  const head = `<div class="lbl">System version</div><div class="small">${esc(v.running_version || "unknown")}${v.ab ? ` · slot ${esc(v.running_slot)}` : ""}</div>`;
  if (!v.ab) {
    box.innerHTML = `${head}<div class="small muted" style="margin-top:4px">System updates need the A/B layout: install the system on an NVMe drive first.</div>`;
    return;
  }
  const steps = st && ["writing", "written", "failed"].includes(st.state) ? `<ol class="small" style="margin:6px 0 0 18px;padding:0">${st.steps.map((x) => `<li>${x.state === "done" ? "✓" : x.state === "running" ? "…" : x.state === "failed" ? "✗" : "·"} ${esc(x.name)}${x.detail ? ` <span class="muted">${esc(x.detail)}</span>` : ""}</li>`).join("")}</ol>` : "";
  box.innerHTML = `${head}
    ${st ? `<div class="small" style="margin-top:6px">${esc(st.version)} → slot ${esc(st.to_slot)}: ${esc(SYSU_TEXT[st.state] || st.state)}${st.error ? ` <span class="muted">${esc(st.error)}</span>` : ""}</div>${steps}` : ""}
    <div class="row" style="gap:6px;margin-top:8px;flex-wrap:wrap">
      ${!st || !["writing", "trying"].includes(st.state) ? `<button class="btn small ghost" id="sysu-check">Check the update inbox</button>` : ""}
      ${st && st.state === "checked" ? `<button class="btn small primary" id="sysu-apply">Write ${esc(st.version)} into slot ${esc(st.to_slot)}</button>` : ""}
      ${st && st.state === "written" ? `<button class="btn small primary" id="sysu-try">Restart to try ${esc(st.version)}</button>` : ""}
    </div>
    <div class="small muted" style="margin-top:4px">A release is a signed system-manifest.json, its .minisig and the image. Put them on the unit with <span class="mono">sudo tbase-privd system-update-stage DIR</span>.</div>`;
  const c = $("#sysu-check"); if (c) c.addEventListener("click", async () => {
    c.disabled = true;
    try { const r = await post("/system/update/check", {}); toast(`Release ${r.manifest.version} verified`); } catch (e) { toast(e.message || String(e), true); }
    sysuRender();
  });
  const a = $("#sysu-apply"); if (a) a.addEventListener("click", async () => {
    a.disabled = true;
    try { await post("/system/update/apply", { version: st.version, sha256: st.image_sha256 }); } catch (e) { toast(e.message || String(e), true); }
    sysuRender();
  });
  const t = $("#sysu-try"); if (t) t.addEventListener("click", async () => {
    if (!(await ask("Restart to try?", `The unit restarts into ${esc(st.version)}. Playback stops for about a minute. If the console does not come up within 3 minutes, it restarts into ${esc(st.running_version)} again.`, "Restart"))) return;
    try { await post("/system/update/try"); toast("Restarting…"); } catch (e) { toast(e.message || String(e), true); }
  });
  S.sysuWriting = !!(st && st.state === "writing");
  if (S.sysuWriting) sysuTimer = setTimeout(sysuRender, 2000);
}

// ---- NVMe install (docs/system-drive.md): plan, confirm, power button, progress, restart
const SYSD_INSTALLABLE = ["ready", "slow_link", "health_warning"];
// What each partition of the system layout is for (labels from tbase-system's plan).
const SYSD_PART_ROLE = { TBCONFIG: "picks which system copy starts", TBBOOTA: "start-up files, system A", TBBOOTB: "start-up files, system B", "tbase-rootA": "system copy A", "tbase-rootB": "system copy B", "tbase-data": "your data (/data)" };
// Open Settings and bring the System drive card into view once it has rendered.
function gotoSystemDrive() {
  let n = 0;
  const go = () => { const c = $("#sysd-card"); if (c) c.scrollIntoView({ behavior: "smooth", block: "start" }); else if (n++ < 30) setTimeout(go, 100); };
  setTimeout(go, 50);
}
let sysdTimer;
async function sysdPlan(id) {
  const box = $("#sysd-install"); if (!box) return;
  clearTimeout(sysdTimer);
  box.innerHTML = `<div class="muted small">Working out the plan…</div>`;
  let r;
  try { r = await post("/system/install/plan", { drive_id: id }); } catch (e) { box.innerHTML = `<div class="small">${esc(e.message || e)}</div>`; return; }
  const p = r.plan, erase = (p.erases || []).length > 0;
  box.innerHTML = `<div class="card" style="padding:12px">
    <div class="lbl">Install the system on ${esc(p.model || p.drive_name)} (${sysdGiB(p.size_bytes)})</div>
    <div class="small" style="margin:6px 0">The running system is copied to slot A. Slot B stays empty for updates, and <span class="mono">/data</span> holds what the unit writes. The SD card is only read and stays as the rescue system.</div>
    <table class="small" style="width:100%;border-collapse:collapse;margin:6px 0">
      ${p.partitions.map((x) => `<tr><td class="mono">p${x.number}</td><td class="mono">${esc(x.label)}</td><td>${esc(x.fs)}</td><td style="text-align:right">${sysdGiB(x.size_sectors * 512)}</td><td class="muted">${esc(x.purpose)}</td></tr>`).join("")}
    </table>
    ${erase ? `<div class="lbl" style="margin-top:8px">Erased (everything on the drive)</div><ul class="small" style="margin:4px 0 0 18px;padding:0">${p.erases.map((x) => `<li>${esc(x)}</li>`).join("")}</ul>` : `<div class="small muted">The drive is blank; nothing is erased.</div>`}
    ${(p.boot_changes || []).length ? `<div class="lbl" style="margin-top:8px">Start-up changes</div><ul class="small" style="margin:4px 0 0 18px;padding:0">${p.boot_changes.map((x) => `<li>${esc(x)}</li>`).join("")}</ul>` : ""}
    <div class="small" style="margin-top:8px">After you confirm, press the unit's <b>power button</b> once within ${r.presence_secs || 60} seconds. The install starts only then, and takes several minutes. Music stops briefly near the end.</div>
    ${erase ? `<div class="row" style="gap:6px;margin-top:8px;align-items:center"><span class="small">Type ERASE to confirm</span><input class="mono small" id="sysd-erase" style="width:8em" autocomplete="off"></div>` : ""}
    <div class="row" style="gap:6px;margin-top:10px"><button class="btn small primary" id="sysd-arm" ${erase ? "disabled" : ""}>Confirm, then press the power button</button><button class="btn small ghost" id="sysd-back">Cancel</button></div>
  </div>`;
  const arm = $("#sysd-arm");
  if (erase) $("#sysd-erase").addEventListener("input", (e) => { arm.disabled = e.target.value !== "ERASE"; });
  $("#sysd-back").addEventListener("click", () => { box.innerHTML = ""; });
  arm.addEventListener("click", async () => {
    arm.disabled = true;
    try { await post("/system/install/arm", { drive_id: p.drive_id, plan_hash: p.hash, erase_confirmed: erase }); }
    catch (e) { toast(e.message || String(e)); arm.disabled = false; return; }
    sysdPoll();
  });
}
async function sysdPoll() {
  clearTimeout(sysdTimer);
  const box = $("#sysd-install"); if (!box) return;
  let st;
  try { st = (await get("/system/install/status")).status; } catch (e) {
    // The final copy stops the console for a few seconds: say so and keep asking, so the
    // page still ends at "Restart now".
    if (S.sysdActive) {
      if (!box.querySelector(".sysd-wait")) box.insertAdjacentHTML("afterbegin", `<div class="small muted sysd-wait">The console is restarting for the final copy; the install continues on the unit. Trying again…</div>`);
      sysdTimer = setTimeout(sysdPoll, 2000);
    }
    return;
  }
  if (!st || !$("#sysd-install")) return;
  if (["expired", "cancelled"].includes(st.state) && !box.dataset.sysdSeen) return; // old result: stay quiet
  box.dataset.sysdSeen = "1";
  const steps = `<ol class="small" style="margin:6px 0 0 18px;padding:0">${st.steps.map((x) => `<li>${x.state === "done" ? "✓" : x.state === "running" ? "…" : x.state === "failed" ? "✗" : "·"} ${esc(x.name)}${x.detail ? ` <span class="muted">${esc(x.detail)}</span>` : ""}${x.state === "running" && x.percent != null ? `<div class="meter-bar" style="max-width:240px;margin-top:4px"><i style="width:${+x.percent}%"></i></div>` : ""}</li>`).join("")}</ol>`;
  const nDone = st.steps.filter((x) => x.state === "done").length, nAll = st.steps.length;
  if (st.state === "running" && !S.sysdStart) S.sysdStart = Date.now();
  const mins = S.sysdStart ? Math.floor((Date.now() - S.sysdStart) / 60000) : 0;
  const left = st.button_deadline ? Math.max(0, st.button_deadline - Math.floor(Date.now() / 1000)) : 0;
  const head = {
    waiting_for_button: `<b>Press the power button on the unit once</b> <span class="muted">(${left} s left)</span>. The unit will not shut down.`,
    running: `Installing on ${esc(st.model || st.drive_name)}: step ${Math.min(nDone + 1, nAll)} of ${nAll}${mins ? `, ${mins} min so far` : ""}. Keep the unit powered; the copy can take several minutes.<div class="meter-bar" style="max-width:320px;margin-top:6px"><i style="width:${Math.round(100 * nDone / nAll)}%"></i></div>`,
    done: `Installed on ${esc(st.model || st.drive_name)}. Restart to start from it; the SD card stays as the rescue system.`,
    failed: `The install stopped: ${esc(st.error)}. The unit still starts from the SD card.`,
    expired: "No button press in time. Nothing was changed.",
    cancelled: "Cancelled. Nothing was changed.",
  }[st.state] || esc(st.state);
  box.innerHTML = `<div class="card" style="padding:12px"><div class="small">${head}</div>${["running", "done", "failed"].includes(st.state) ? steps : ""}
    <div class="row" style="gap:6px;margin-top:10px">
      ${st.state === "waiting_for_button" ? `<button class="btn small ghost" id="sysd-cancel">Cancel</button>` : ""}
      ${st.state === "done" ? `<button class="btn small primary" id="sysd-restart">Restart now</button>` : ""}
    </div></div>`;
  const c = $("#sysd-cancel"); if (c) c.addEventListener("click", async () => { try { await post("/system/install/cancel"); } catch (e) { toast(e.message || String(e)); } sysdPoll(); });
  const rb = $("#sysd-restart"); if (rb) rb.addEventListener("click", async () => {
    if (!(await ask("Restart now?", "The unit starts from the NVMe drive. Playback stops for about a minute.", "Restart"))) return;
    try { await post("/system/install/restart"); toast("Restarting…"); } catch (e) { toast(e.message || String(e)); }
  });
  S.sysdActive = ["waiting_for_button", "running"].includes(st.state);
  if (S.sysdActive) sysdTimer = setTimeout(sysdPoll, 1500);
}
const drvGB = (b) => b == null ? "—" : (b >= 1e12 ? (b / 1e12).toFixed(2) + " TB" : (b / 1e9).toFixed(1) + " GB");
const drvCls = (st) => ({ online: "ok", "read-only-fallback": "caution", checking: "caution", ejecting: "caution", ejected: "off", offline: "off", removed: "err", error: "err", foreign: "caution", idle: "off" }[st] || "off");
let drvTimer;
async function renderDrives() {
  const box = $("#drv-body"); if (!box) return;
  clearTimeout(drvTimer);
  let v;
  try { v = await get("/storage/drives"); } catch (e) { box.innerHTML = `<div class="muted small">${esc(e.message || e)}</div>`; return; }
  if (!$("#drv-body")) return;
  const roles = v.roles || ["library", "staging", "archive", "capture"];
  const row = (d) => {
    const used = d.fssize && d.avail != null ? Math.round(100 * (1 - d.avail / d.fssize)) : null;
    const mounted = d.mounted_at && d.mounted_at === d.mount;
    const busy = !!d.busy;
    const chk = d.check ? `${d.check.clean ? "clean" : "problems found"} · ${esc(new Date(d.check.at * 1000).toLocaleString())}` : "not yet";
    return `<div class="drv" data-drv="${esc(d.uuid)}" style="border-top:1px solid var(--line,#333);padding:10px 0">
      <div class="row" style="gap:8px;align-items:center;flex-wrap:wrap"><b>${esc(d.name)}</b><span class="badge ${drvCls(d.state)}">${esc(busy ? d.busy + "…" : d.label)}</span>
        <span class="muted small">${esc(d.role)} · ${d.access === "rw" ? "writable" : "read-only"}${d.auto ? "" : " · manual attach"}</span><span class="spacer"></span><span class="muted small mono">${esc(d.mount)}</span></div>
      ${d.message ? `<div class="small" style="margin-top:4px">${esc(d.message)}</div>` : ""}
      <div class="kv" style="margin-top:6px">
        <span class="k">Space</span><span class="v small">${mounted ? `${drvGB(d.avail)} free of ${drvGB(d.fssize)}${used != null ? ` (${used}% used)` : ""}` : d.connected ? "not mounted" : "not connected"}</span>
        <span class="k">Health</span><span class="v small">SMART ${esc(d.health || "unknown")}${d.read_only && d.access === "rw" ? " · mounted read-only" : ""}</span>
        <span class="k">Last check</span><span class="v small">${chk}</span>
        <span class="k">Drive</span><span class="v small">${esc([d.model, d.fstype, d.label_fs, d.uuid].filter(Boolean).join(" · "))}</span>
      </div>
      <div class="row" style="gap:6px;flex-wrap:wrap;margin-top:8px">
        <button class="btn small primary" data-act="eject" ${busy || !d.connected || !d.mounted_at ? "disabled" : ""}>Eject</button>
        <button class="btn small ghost" data-act="attach" ${busy || !d.connected || mounted ? "disabled" : ""}>Attach</button>
        <button class="btn small ghost" data-act="check" ${busy || !d.connected ? "disabled" : ""}>Check</button>
        <button class="btn small ghost" data-act="repair" ${busy || !d.connected ? "disabled" : ""}>Repair…</button>
        <button class="btn small ghost" data-act="rename" ${busy ? "disabled" : ""}>Rename</button>
        <select class="small" data-act="role" ${busy ? "disabled" : ""}>${roles.map((r) => `<option ${r === d.role ? "selected" : ""}>${r}</option>`).join("")}</select>
        <select class="small" data-act="access" title="Read-only drives are never written to" ${busy ? "disabled" : ""}><option value="ro" ${d.access === "ro" ? "selected" : ""}>read-only</option><option value="rw" ${d.access === "rw" ? "selected" : ""}>writable</option></select>
        <button class="btn small ghost" data-act="forget" ${busy ? "disabled" : ""}>Forget…</button>
      </div></div>`;
  };
  const nrow = (n) => `<div class="drv-new" data-new="${esc(n.uuid)}" style="border-top:1px solid var(--line,#333);padding:10px 0">
      <div class="row" style="gap:8px;align-items:center;flex-wrap:wrap"><b>New drive</b><span class="muted small">${esc([n.label, n.model, n.fstype, drvGB(n.size)].filter(Boolean).join(" · "))}</span>${n.mounted_at ? `<span class="muted small">mounted by the system at <span class="mono">${esc(n.mounted_at)}</span>${n.read_only ? " (read-only)" : ""}</span>` : ""}</div>
      <div class="row" style="gap:6px;flex-wrap:wrap;margin-top:8px;align-items:center">
        <input class="mono small" data-f="name" style="width:10em" value="${esc((n.label || "drive").replace(/[^A-Za-z0-9._-]/g, "_").replace(/^[^A-Za-z0-9]+/, ""))}">
        <select class="small" data-f="role">${roles.map((r) => `<option>${r}</option>`).join("")}</select>
        <select class="small" data-f="access"><option value="ro" selected>read-only</option><option value="rw">writable</option></select>
        <button class="btn small primary" data-nact="add">Add</button><button class="btn small ghost" data-nact="ignore">Ignore</button>
      </div></div>`;
  box.innerHTML = `${v.helper ? "" : `<div class="risk caution"><b>!</b> The drive helper is missing on this unit, so drives cannot be mounted or ejected here. Update the unit's software.</div>`}
    ${v.system_data ? `<div class="drv-sys" style="padding:0 0 10px"><div class="row" style="gap:8px;align-items:center;flex-wrap:wrap"><b>System drive storage</b><span class="badge ok">built in</span><span class="spacer"></span><span class="muted small mono">${esc(v.system_data.mount)}</span></div><div class="small muted" style="margin-top:4px">${drvGB(v.system_data.avail)} free of ${drvGB(v.system_data.size)}${v.system_data.read_only ? " · mounted read-only" : ""}. Part of the system drive, so it needs no adding. The system drive's other partitions (start-up and the two system copies) are not shown here.</div></div>` : ""}
    ${(v.drives || []).length ? v.drives.map(row).join("") : `<div class="muted small">No registered drives yet.</div>`}
    ${(v.new || []).length ? `<div class="lbl" style="margin-top:12px">New drives</div>${v.new.map(nrow).join("")}` : ""}
    ${(v.ignored || []).length ? `<div class="muted small" style="margin-top:10px">Ignored: ${v.ignored.map((i) => `${esc(i.label || i.uuid)} <a href="#" data-unignore="${esc(i.uuid)}">show again</a>`).join(" · ")}</div>` : ""}`;
  const act = async (uuid, a, body = {}) => { try { await post(`/storage/drives/${encodeURIComponent(uuid)}/${a}`, body); renderDrives(); } catch (e) { fail(e); renderDrives(); } };
  box.querySelectorAll("[data-drv]").forEach((el) => {
    const uuid = el.dataset.drv, d = v.drives.find((x) => x.uuid === uuid);
    el.querySelectorAll("button[data-act]").forEach((b) => b.addEventListener("click", async () => {
      const a = b.dataset.act;
      if (a === "eject") return act(uuid, "eject", { power_off: $("#drv-poweroff").checked });
      if (a === "repair") { if (!confirm(`Repair ${d.name}? The drive is unmounted, its filesystem is repaired (this changes it), checked, and mounted again. Anything playing from it stops.`)) return; return act(uuid, "repair", { confirm: true }); }
      if (a === "forget") { if (!confirm(`Forget ${d.name}? It is ejected if mounted and no longer mounted automatically. Its files are not touched; plug it in again and Add it to use it.`)) return; return act(uuid, "forget", { confirm: true }); }
      if (a === "rename") { const n = prompt("New name (letters, digits, dot, dash, underscore). The mount folder stays the same.", d.name); if (!n || n === d.name) return; return act(uuid, "edit", { name: n.trim() }); }
      return act(uuid, a);
    }));
    const rs = el.querySelector("select[data-act=role]"); if (rs) rs.addEventListener("change", () => act(uuid, "edit", { role: rs.value }));
    const as = el.querySelector("select[data-act=access]"); if (as) as.addEventListener("change", () => {
      if (as.value === "rw" && !confirm("Writable: the console can write to this drive. It is checked before every writable mount. The change applies the next time the drive is attached. Continue?")) { as.value = d.access; return; }
      act(uuid, "edit", { access: as.value });
    });
  });
  box.querySelectorAll("[data-new]").forEach((el) => {
    const uuid = el.dataset.new, f = (k) => el.querySelector(`[data-f=${k}]`).value;
    el.querySelector("[data-nact=add]").addEventListener("click", async () => {
      if (f("access") === "rw" && !confirm("Writable: the console can write to this drive (copies, staging, recordings). It is checked before every writable mount. Continue?")) return;
      try { await post("/storage/drives", { uuid, name: f("name").trim(), role: f("role"), access: f("access") }); toast("Drive added"); renderDrives(); } catch (e) { fail(e); }
    });
    el.querySelector("[data-nact=ignore]").addEventListener("click", async () => { try { await post("/storage/ignore", { uuid }); renderDrives(); } catch (e) { fail(e); } });
  });
  box.querySelectorAll("[data-unignore]").forEach((a) => a.addEventListener("click", async (e) => { e.preventDefault(); try { await post("/storage/ignore", { uuid: a.dataset.unignore, undo: true }); renderDrives(); } catch (er) { fail(er); } }));
  if ((v.drives || []).some((d) => d.busy || ["checking", "ejecting"].includes(d.state))) drvTimer = setTimeout(renderDrives, 1500);
  else drvTimer = setTimeout(renderDrives, 8000);
}

// ------------------------------------------------------------------ drive tests (Settings card)
// Drive tests with human prompts (docs/drivetest.md). The script runs on the unit; this card
// shows the current instruction, the steps so far and the report, and asks for the drive name
// before a repair. The command line shows the same run (trillium-base drivetest).
let dtTimer;
const dtMark = { pass: "ok", fail: "FAIL", note: "note", skipped: "skip", active: "now", pending: "" };
async function renderDriveTest() {
  const box = $("#dt-body"); if (!box) return;
  clearTimeout(dtTimer);
  let v, dv;
  try { [v, dv] = await Promise.all([get("/storage/drivetest"), get("/storage/drives")]); } catch (e) { box.innerHTML = `<div class="muted small">${esc(e.message || e)}</div>`; return; }
  if (!$("#dt-body")) return;
  const run = v.run, active = !!(run && !run.outcome);
  const badge = $("#dt-state");
  if (badge) { badge.className = "badge " + (active ? "caution" : run && run.outcome === "pass" ? "ok" : run && run.outcome ? "err" : "off"); badge.textContent = active ? "running" : run && run.outcome ? run.outcome : "idle"; }
  const steps = (run ? run.steps : []).map((st) => `<div class="row" style="gap:8px;align-items:baseline"><span class="mono small muted" style="min-width:3.2em;${st.status === "fail" ? "color:var(--rec)" : ""}">${dtMark[st.status] || ""}</span><span class="small" style="${st.status === "active" ? "color:var(--text)" : ""}">${esc(st.text)}${st.note ? `<div class="muted small">${esc(st.note)}</div>` : ""}</span></div>`).join("");
  if (active) {
    box.innerHTML = `<div class="lbl">${esc(run.title)}: ${esc(run.drive)} (step ${run.step} of ${run.of})</div>
      ${run.prompt ? `<div class="risk caution" style="margin:8px 0"><b>Now:</b> ${esc(run.prompt)}${run.waiting_for && !run.needs_confirm ? `<div class="muted small" style="margin-top:4px">Waiting for ${esc(run.waiting_for)}…</div>` : ""}</div>` : `<div class="muted small" style="margin:8px 0">Working… nothing for you to do yet.</div>`}
      ${run.needs_confirm ? `<div class="row" style="gap:8px;margin:6px 0"><input class="input mono small" id="dt-confirm" placeholder="${esc(run.needs_confirm)}" style="width:14em" autocomplete="off"><button class="btn small primary" id="dt-go">Go ahead</button></div>` : ""}
      <div style="margin:8px 0">${steps}</div>
      <button class="btn small ghost" id="dt-abort">Abort the test</button>`;
    const go = $("#dt-go");
    if (go) go.addEventListener("click", async () => { try { await post("/storage/drivetest/confirm", { text: $("#dt-confirm").value }); } catch (e) { fail(e); } renderDriveTest(); });
    $("#dt-abort").addEventListener("click", async () => { try { await post("/storage/drivetest/abort"); } catch (e) { fail(e); } renderDriveTest(); });
    dtTimer = setTimeout(renderDriveTest, 1000);
    return;
  }
  const registered = (dv.drives || []);
  const fresh = (dv.new || []);
  const opts = (cs) => {
    const c = v.cases.find((x) => x.id === cs);
    if (c && c.unregistered) return fresh.length ? fresh.map((n) => `<option value="${esc(n.uuid)}" data-name="${esc(n.label || n.uuid)}">${esc((n.label || n.uuid) + " (" + (n.fstype || "?") + ", not registered)")}</option>`).join("") : `<option value="">no unregistered drive plugged in</option>`;
    return registered.length ? registered.map((d) => `<option value="${esc(d.name)}" data-name="${esc(d.name)}">${esc(d.name + " (" + (d.fstype || "not connected") + ", " + d.access + ")")}</option>`).join("") : `<option value="">no registered drives</option>`;
  };
  box.innerHTML = `${run ? `<div class="lbl">Last test: ${esc(run.title)}: ${esc(run.drive)}: ${esc(run.outcome)}</div><div style="margin:8px 0">${steps}</div>` : ""}
    <div class="row" style="gap:8px;flex-wrap:wrap;align-items:center;margin-top:6px">
      <select class="small" id="dt-case">${v.cases.map((c) => `<option value="${esc(c.id)}">${esc(c.title)}</option>`).join("")}</select>
      <select class="small" id="dt-drive">${opts(v.cases[0].id)}</select>
    </div>
    <div class="muted small" id="dt-needs" style="margin:6px 0">${esc(v.cases[0].needs)}</div>
    <div class="row" style="gap:8px;flex-wrap:wrap;align-items:center">
      <input class="input mono small" id="dt-name" placeholder="type the drive name to confirm" style="width:16em" autocomplete="off">
      <button class="btn small primary" id="dt-start">Start</button>
    </div>
    <div class="muted small" style="margin-top:6px">Starting ejects and unplugs the drive you pick and stops anything playing from it. Never pick 5TB_01 (it is refused) or the drive your library lives on while anyone is listening.</div>
    ${(v.reports || []).length ? `<div class="lbl" style="margin-top:12px">Reports</div>${v.reports.map((r) => `<div class="row" style="gap:8px"><a href="#" data-rep="${esc(r.id)}" class="mono small">${esc(r.id)}</a><span class="muted small">${esc(r.outcome || "")}</span></div>`).join("")}<pre class="mono small hidden" id="dt-rep" style="white-space:pre-wrap;margin-top:8px"></pre>` : ""}`;
  const sel = () => { const o = $("#dt-drive").selectedOptions[0]; return o ? { value: o.value, name: o.dataset.name || o.value } : { value: "", name: "" }; };
  $("#dt-case").addEventListener("change", () => { const c = v.cases.find((x) => x.id === $("#dt-case").value); $("#dt-drive").innerHTML = opts(c.id); $("#dt-needs").textContent = c.needs; });
  $("#dt-start").addEventListener("click", async () => {
    const d = sel();
    if (!d.value) return toast("Pick a drive first", true);
    try { await post("/storage/drivetest", { case: $("#dt-case").value, drive: d.value, confirm: $("#dt-name").value.trim() }); } catch (e) { return fail(e); }
    renderDriveTest();
  });
  box.querySelectorAll("[data-rep]").forEach((a) => a.addEventListener("click", async (e) => {
    e.preventDefault();
    try { const r = await get(`/storage/drivetest/reports/${encodeURIComponent(a.dataset.rep)}`); const pre = $("#dt-rep"); pre.textContent = r.text + "\nSaved on the unit: " + r.path; pre.classList.remove("hidden"); } catch (er) { fail(er); }
  }));
}

// ------------------------------------------------------------------ updates (Settings card)
async function renderUpdates() {
  const box = $("#upd-body"); if (!box) return;
  let u;
  try { u = await get("/updates"); } catch (e) { box.innerHTML = `<div class="muted small">${esc(e.message || e)}</div>`; return; }
  if (!$("#upd-body")) return;
  renderUpdateBanner(u);
  const c = u.settings || {}, st = u.state || {}, av = st.available, last = st.last_result;
  const badge = $("#upd-state");
  if (badge) {
    const [cls, txt] = u.running ? ["caution", "working…"] : av ? ["caution", av.version + " available"] : c.mode === "off" ? ["off", "off"] : ["ok", "up to date"];
    badge.className = "badge " + cls; badge.textContent = txt;
  }
  const opt = (v, cur, label) => `<option value="${v}" ${v === cur ? "selected" : ""}>${label}</option>`;
  box.innerHTML = `
    <div class="kv">
      <span class="k">Installed</span><span class="v mono small">${esc(u.version)}${u.commit && u.commit !== "dev" ? " · " + esc(u.commit) : ""}${u.image ? " · image " + esc(u.image) : ""}</span>
      <span class="k">Available</span><span class="v small">${av ? `<b>${esc(av.version)}</b> (${esc(av.channel)})${av.notes ? " · " + esc(av.notes) : ""}` : "—"}</span>
      <span class="k">Last check</span><span class="v small">${st.last_check ? esc(new Date(st.last_check).toLocaleString()) : "never"}</span>
      <span class="k">Last result</span><span class="v small">${last ? `${esc(last.action)}: ${last.ok ? "" : "<b>failed</b> · "}${esc(last.message)}` : "—"}</span>
      <span class="k">Timer</span><span class="v small">${esc(u.timer)}</span>
    </div>
    <div class="row" style="gap:10px;flex-wrap:wrap;margin-top:10px">
      <div class="field"><label>Mode</label><select id="upd-mode">${opt("off", c.mode, "Off")}${opt("notify", c.mode, "Notify")}${opt("automatic", c.mode, "Automatic")}</select></div>
      <div class="field"><label>Channel</label><select id="upd-channel">${opt("stable", c.channel, "Stable")}${opt("beta", c.channel, "Beta")}</select></div>
      <div class="field"><label>Window</label><input id="upd-window" class="mono" style="width:9em" value="${esc(c.window || "")}" placeholder="03:00-05:00"></div>
    </div>
    <div class="muted small" style="margin-top:4px">Source: <span class="mono">${esc(c.source || "")}</span></div>
    <div class="row" style="gap:8px;flex-wrap:wrap;margin-top:10px">
      <button class="btn small" id="upd-save">Save update settings</button>
      <button class="btn small ghost" id="upd-check" ${u.running ? "disabled" : ""}>Check now</button>
      <button class="btn small primary" id="upd-apply" ${u.running || !av ? "disabled" : ""}>Install ${av ? esc(av.version) : "update"}</button>
      <button class="btn small ghost" id="upd-rollback" ${u.running ? "disabled" : ""}>Roll back</button>
    </div>
    ${u.log && u.log.length ? `<details class="zraw"><summary class="muted small">Update log</summary><pre class="mono small" style="white-space:pre-wrap">${esc(u.log.join("\n"))}</pre></details>` : ""}`;
  const later = (ms) => setTimeout(renderUpdates, ms);
  $("#upd-save").addEventListener("click", async () => {
    try {
      const cur = (await get("/settings")).settings;
      const mode = $("#upd-mode").value;
      if (mode === "automatic" && c.mode !== "automatic" && !confirm("Automatic installs new versions inside the window and restarts the console. Continue?")) return;
      cur.updates = { ...(cur.updates || {}), mode, channel: $("#upd-channel").value, window: $("#upd-window").value.trim() };
      await put("/settings", cur); toast("Update settings saved"); later(300);
    } catch (e) { fail(e); }
  });
  $("#upd-check").addEventListener("click", async () => { try { await post("/updates/check"); toast("Checking for updates"); later(1500); later(5000); } catch (e) { fail(e); } });
  $("#upd-apply").addEventListener("click", async () => {
    if (!confirm(`Install ${av.version}? The console restarts for a few seconds; if it does not come back, the previous build is put back automatically.`)) return;
    try { await post("/updates/apply"); toast("Installing; the console will reconnect"); later(15000); } catch (e) { fail(e); }
  });
  $("#upd-rollback").addEventListener("click", async () => {
    if (!confirm("Go back to the previous build? The console restarts for a few seconds.")) return;
    try { await post("/updates/rollback"); toast("Rolling back; the console will reconnect"); later(15000); } catch (e) { fail(e); }
  });
}

// ------------------------------------------------------------------ network audio (Settings card)
const naMs = (n) => (n / 48).toFixed(n % 48 ? 2 : 0);
async function renderNetAudio() {
  const box = $("#na-body"); if (!box) return;
  let r, ptp, aud;
  try { [r, ptp, aud] = await Promise.all([get("/aoip"), get("/net/ptp").catch(() => ({})), get("/audio/devices").catch(() => ({ sinks: [] }))]); } catch (e) { box.innerHTML = `<div class="muted small">${esc(e.message || e)}</div>`; return; }
  if (!$("#na-body")) return;
  const c = r.config; S.aoip = c;
  const st = $("#na-state"); st.textContent = r.client.running ? "on" : "off"; st.className = "badge " + (r.client.running ? "ok" : "off");
  const srcOpts = ["monitor:dac"].concat(c.receives.map((x) => "recv:" + x.id), c.buses.map((x) => "bus:" + x.id));
  const outs = ["none", "dac"].concat(c.sends.map((x) => "send:" + x.id), (aud.sinks || []).filter((k) => k.airplay).map((k) => "sink:" + k.name));
  const sw = (k, on) => `<label class="switch"><input type="checkbox" data-na="${k}" ${on ? "checked" : ""}><span></span></label>`;
  const num = (k, v, w = 70, step = 1) => `<input class="input mono" data-na="${k}" type="number" step="${step}" value="${v}" style="width:${w}px">`;
  const stat = (id) => { const x = r.stats[id]; return x ? `${x.packets} pkts · loss ${x.loss_pct.toFixed(2)}% · jitter ${x.jitter_ms.toFixed(3)} ms${x.last_s_ago != null && x.last_s_ago > 2 ? " · silent " + x.last_s_ago + " s" : ""}` : "—"; };
  const sends = c.sends.map((x, i) => `<tr><td>${sw("s." + i + ".enabled", x.enabled)}</td><td>${esc(x.name || x.id)}</td><td class="mono small">${esc(x.group)}:${x.port}</td><td class="mono small">${esc(x.from || "buses only")}</td><td class="small">${x.announce ? "SAP" : ""}${x.loopback ? " · loop" : ""}</td><td><button class="btn ghost small" data-rm="sends.${i}">Remove</button></td></tr>`).join("") || `<tr><td class="empty" colspan="6">No sends.</td></tr>`;
  const recvs = c.receives.map((x, i) => `<tr><td>${sw("r." + i + ".enabled", x.enabled)}</td><td>${esc(x.name || x.id)}</td><td class="mono small">${esc(x.group)}:${x.port}</td><td class="small">${x.latency_ms} ms</td><td class="small">${stat(x.id)}</td><td><button class="btn ghost small" data-rm="receives.${i}">Remove</button></td></tr>`).join("") || `<tr><td class="empty" colspan="6">No receives.</td></tr>`;
  const buses = c.buses.map((b, i) => `<div class="card" style="margin:8px 0;padding:10px">
      <div class="row">${sw("b." + i + ".enabled", b.enabled)}<b>${esc(b.name || b.id)}</b><span class="spacer"></span>
        <span class="small">to</span><select class="input" data-na="b.${i}.out">${outs.concat(outs.includes(b.out) ? [] : [b.out]).map((o) => `<option ${o === b.out ? "selected" : ""}>${esc(o)}</option>`).join("")}</select>
        <button class="btn ghost small" data-rm="buses.${i}">Remove</button></div>
      <div class="row small" style="margin-top:6px"><span>Bus</span>${num("b." + i + ".gain_db", b.gain_db, 64, 0.5)}<span>dB</span>${sw("b." + i + ".mute", b.mute)}<span>mute</span>${num("b." + i + ".delay_samples", b.delay_samples, 80)}<span>samples (${naMs(b.delay_samples)} ms)</span></div>
      ${b.inputs.map((n, j) => `<div class="row small" style="margin-top:4px"><span class="mono" style="min-width:120px">${esc(n.from)}</span>${num("i." + i + "." + j + ".gain_db", n.gain_db, 64, 0.5)}<span>dB</span>${sw("i." + i + "." + j + ".mute", n.mute)}<span>mute</span>${num("i." + i + "." + j + ".delay_samples", n.delay_samples, 80)}<span>samples (${naMs(n.delay_samples)} ms)</span><button class="btn ghost small" data-rmi="${i}.${j}">×</button></div>`).join("")}
      <div class="row small" style="margin-top:6px"><input class="input mono" list="na-srcs" id="na-add-in-${i}" placeholder="recv:id, bus:id, node:name, monitor:dac" style="width:220px"><button class="btn ghost small" data-addin="${i}">Add input</button></div>
    </div>`).join("");
  const disc = (r.discovered || []).map((d) => `<tr><td>${esc(d.name)}${d.own ? ' <span class="badge info">this unit</span>' : ""}</td><td class="mono small">${esc(d.group)}:${d.port}</td><td class="small">${esc(d.encoding)}/${d.rate}/${d.channels}${d.ptime ? " · " + esc(d.ptime) + " ms" : ""}</td><td class="small">${esc(d.origin)}</td><td><button class="btn ghost small" data-sub="${esc(d.group)}|${d.port}|${esc(d.name)}|${d.channels}">Receive</button></td></tr>`).join("");
  const off = ptp.offset_ns != null ? `${ptp.port_state || ""} · offset ${ptp.offset_ns} ns · path ${ptp.path_delay_ns ?? "—"} ns` : (ptp.ptp4l ? "running" : ptp.wanted ? "not running" : "off (AirPlay mode)");
  box.innerHTML = `
    <div class="kv">
      <span class="k">PTP</span><span class="v small">${esc(off)}${ptp.nqptp_holds_udp_319_320 && ptp.wanted ? ' · <span class="badge caution">UDP 319/320 held by the AirPlay 2 receiver</span>' : ""}</span>
      <span class="k">AirPlay 2 receive</span><span class="v small">${ptp.airplay_rx ? "on" : "off"}${ptp.wanted ? " · stays off in multi-device mode" : ""}</span>
      <span class="k">Ethernet EEE</span><span class="v small">${ptp.eee ? (ptp.eee.enabled ? "on" : "off") + (ptp.eee.active ? " (active)" : " (inactive)") + (ptp.eee.off_by_profile ? " · off by this unit" : "") : "—"}</span>
      <span class="k">System clock</span><span class="v small">${esc(ptp.system_clock || "systemd-timesyncd")} · not changed by this mode</span>
      <span class="k">Dropouts</span><span class="v small">${r.xruns} since start</span>
      <span class="k">Client</span><span class="v small mono">${esc(r.client.unit)} · ${esc(r.client.state)}</span>
    </div>${r.error ? `<div class="risk caution" style="margin-top:8px"><b>!</b> ${esc(r.error)}</div>` : ""}
    <datalist id="na-srcs">${srcOpts.map((o) => `<option value="${esc(o)}">`).join("")}</datalist>
    <div class="lbl" style="margin:12px 0 4px">Sends</div><table><tbody>${sends}</tbody></table>
    <div class="row small" style="margin-top:6px"><input class="input mono" id="na-s-id" placeholder="id" style="width:70px"><input class="input mono" id="na-s-g" placeholder="239.69.83.1" style="width:120px"><input class="input mono" id="na-s-p" type="number" value="5004" style="width:80px"><input class="input mono" id="na-s-from" list="na-srcs" placeholder="source (optional)" style="width:150px"><label class="small"><input type="checkbox" id="na-s-loop"> loop to this unit</label><button class="btn ghost small" id="na-add-s">Add send</button></div>
    <div class="lbl" style="margin:12px 0 4px">Receives</div><table><tbody>${recvs}</tbody></table>
    <div class="row small" style="margin-top:6px"><input class="input mono" id="na-r-id" placeholder="id" style="width:70px"><input class="input mono" id="na-r-g" placeholder="239.69.83.1" style="width:120px"><input class="input mono" id="na-r-p" type="number" value="5004" style="width:80px"><input class="input mono" id="na-r-l" type="number" value="5" style="width:60px"><span>ms</span><button class="btn ghost small" id="na-add-r">Add receive</button></div>
    <div class="lbl" style="margin:12px 0 4px">Hub buses</div>${buses || '<div class="muted small">No buses.</div>'}
    <div class="row small" style="margin-top:6px"><input class="input mono" id="na-b-id" placeholder="id" style="width:70px"><button class="btn ghost small" id="na-add-b">Add bus</button></div>
    <div class="lbl" style="margin:12px 0 4px">Found on the network${r.discovering ? " · listening" : ""}</div><table><tbody>${disc || '<tr><td class="empty" colspan="5">Nothing announced yet.</td></tr>'}</tbody></table>
    <div class="row" style="margin-top:10px"><button class="btn ghost small" id="na-disc">Look for streams (60 s)</button><button class="btn ghost small" id="na-off">All off</button><button class="btn ghost small" id="na-ref">Refresh</button></div>
    <div class="muted small" style="margin-top:6px">CLI: <code>trillium-base net status | show | set FILE | mode | ptp | discover | off</code></div>`;
  const save = async (n) => { try { await put("/aoip", n); setTimeout(renderNetAudio, 900); } catch (e) { fail(e); renderNetAudio(); } };
  const n = () => JSON.parse(JSON.stringify(c));
  $$("[data-na]", box).forEach((el) => el.addEventListener("change", () => {
    const k = el.dataset.na.split("."), x = n(); const v = el.type === "checkbox" ? el.checked : el.type === "number" ? +el.value : el.value;
    if (k[0] === "s") x.sends[+k[1]][k[2]] = v; else if (k[0] === "r") x.receives[+k[1]][k[2]] = v; else if (k[0] === "b") x.buses[+k[1]][k[2]] = v; else x.buses[+k[1]].inputs[+k[2]][k[3]] = v;
    save(x);
  }));
  $$("[data-rm]", box).forEach((el) => el.addEventListener("click", () => { const [a, i] = el.dataset.rm.split("."), x = n(); x[a].splice(+i, 1); save(x); }));
  $$("[data-rmi]", box).forEach((el) => el.addEventListener("click", () => { const [i, j] = el.dataset.rmi.split("."), x = n(); x.buses[+i].inputs.splice(+j, 1); save(x); }));
  $$("[data-addin]", box).forEach((el) => el.addEventListener("click", () => { const i = +el.dataset.addin, v = $("#na-add-in-" + i).value.trim(); if (!v) return; const x = n(); x.buses[i].inputs.push({ from: v, gain_db: 0, mute: false, delay_samples: 0 }); save(x); }));
  $$("[data-sub]", box).forEach((el) => el.addEventListener("click", () => { const [g, p, nm, ch] = el.dataset.sub.split("|"), x = n(); let id = "rx" + (x.receives.length + 1); while (x.receives.some((q) => q.id === id)) id += "x"; x.receives.push({ id, name: nm, enabled: false, group: g, port: +p, latency_ms: 5, channels: Math.min(8, Math.max(1, +ch || 2)) }); save(x); }));
  $("#na-add-s").addEventListener("click", () => { const x = n(); x.sends.push({ id: $("#na-s-id").value.trim(), name: "", enabled: false, group: $("#na-s-g").value.trim() || "239.69.83.1", port: +$("#na-s-p").value, from: $("#na-s-from").value.trim(), announce: true, loopback: $("#na-s-loop").checked }); save(x); });
  $("#na-add-r").addEventListener("click", () => { const x = n(); x.receives.push({ id: $("#na-r-id").value.trim(), name: "", enabled: false, group: $("#na-r-g").value.trim() || "239.69.83.1", port: +$("#na-r-p").value, latency_ms: +$("#na-r-l").value, channels: 2 }); save(x); });
  $("#na-add-b").addEventListener("click", () => { const x = n(); x.buses.push({ id: $("#na-b-id").value.trim(), name: "", enabled: false, out: "none", gain_db: 0, mute: false, delay_samples: 0, inputs: [] }); save(x); });
  $("#na-disc").addEventListener("click", async () => { try { await post("/aoip/discover"); toast("Listening for stream announcements for 60 s"); setTimeout(renderNetAudio, 31000); } catch (e) { fail(e); } });
  $("#na-off").addEventListener("click", async () => { try { await post("/aoip/off"); toast("Network audio off"); setTimeout(renderNetAudio, 900); } catch (e) { fail(e); } });
  $("#na-ref").addEventListener("click", renderNetAudio);
}

// ------------------------------------------------------------------ keyboard
const KEYMAP = "awsedftgyhujkolp;'";
const held = new Set();
function buildKeyboard() {
  const k = $("#keys"); const octs = 3, base = 0;
  const whites = [0, 2, 4, 5, 7, 9, 11];
  let html = "";
  const nW = octs * 7 + 1;
  for (let o = 0; o < octs; o++) for (const w of whites) html += `<div class="w" data-off="${o * 12 + w}">${w === 0 ? `<span data-lbl="${o}"></span>` : ""}</div>`;
  html += `<div class="w" data-off="${octs * 12}"><span data-lbl="${octs}"></span></div>`;
  k.innerHTML = html;
  const bl = [1, 3, 6, 8, 10], pos = { 1: 1, 3: 2, 6: 4, 8: 5, 10: 6 };
  for (let o = 0; o < octs; o++) for (const b of bl) {
    const d = document.createElement("div"); d.className = "b"; d.dataset.off = o * 12 + b;
    const left = (o * 7 + pos[b]) / nW * 100; d.style.left = `calc(${left}% - 1.1%)`; d.style.width = "2.2%"; k.appendChild(d);
  }
  updateOct();
  const down = (el) => { if (!el || !el.dataset.off) return; const n = S.kbdOct * 12 + 12 + +el.dataset.off - 12; noteOn(n + 0); };
  let ptr = null;
  k.addEventListener("pointerdown", (e) => { const el = e.target.closest("[data-off]"); if (!el) return; k.setPointerCapture(e.pointerId); ptr = el; noteOn(keyNote(el)); });
  k.addEventListener("pointermove", (e) => { if (!ptr) return; const el = document.elementFromPoint(e.clientX, e.clientY); const t = el && el.closest("[data-off]"); if (t && t !== ptr) { noteOff(keyNote(ptr)); ptr = t; noteOn(keyNote(t)); } });
  const up = () => { if (ptr) { noteOff(keyNote(ptr)); ptr = null; } };
  k.addEventListener("pointerup", up); k.addEventListener("pointercancel", up);
  void down;
}
const keyNote = (el) => (S.kbdOct + 1) * 12 + +el.dataset.off;
function updateOct() { $("#oct-v").textContent = "C" + S.kbdOct; $$("[data-lbl]").forEach((s) => s.textContent = "C" + (S.kbdOct + +s.dataset.lbl)); }
function markKey(n, on) { const off = n - (S.kbdOct + 1) * 12; const el = $(`#keys [data-off="${off}"]`); if (el) el.classList.toggle("down", on); }
function sendMidi(msg) {
  msg.t = "midi"; msg.target = S.kbdTarget;
  if (S.ws && S.ws.readyState === 1) S.ws.send(JSON.stringify(msg)); else post("/midi", msg).catch(fail);
}
function noteOn(n) { if (n < 0 || n > 127 || held.has(n)) return; held.add(n); markKey(n, true); sendMidi({ note: n, vel: +$("#kbd-vel").value, on: true }); }
function noteOff(n) { if (!held.has(n)) return; held.delete(n); markKey(n, false); sendMidi({ note: n, on: false }); }

$("#btn-kbd").addEventListener("click", () => { const h = $("#kbd").classList.toggle("hidden"); $("#btn-kbd").setAttribute("aria-expanded", h ? "false" : "true"); $("#btn-kbd").classList.toggle("on", !h); });
$("#oct-dn").addEventListener("click", () => { S.kbdOct = Math.max(0, S.kbdOct - 1); updateOct(); });
$("#oct-up").addEventListener("click", () => { S.kbdOct = Math.min(7, S.kbdOct + 1); updateOct(); });
$("#kbd-vel").addEventListener("input", (e) => $("#kbd-vel-v").textContent = e.target.value);
$("#kbd-bend").addEventListener("input", (e) => sendMidi({ bend: +e.target.value }));
const springBack = (e) => { e.target.value = 0; sendMidi({ bend: 0 }); };
$("#kbd-bend").addEventListener("pointerup", springBack); $("#kbd-bend").addEventListener("change", springBack);
$("#kbd-mod").addEventListener("input", (e) => sendMidi({ cc: 1, value: +e.target.value }));
$$("#kbd-target button").forEach((b) => b.addEventListener("click", () => {
  S.kbdTarget = b.dataset.t; $$("#kbd-target button").forEach((x) => x.classList.toggle("on", x === b));
  if (S.kbdTarget === "sound") post("/audition", { slot: S.selSlot }).catch(fail);
}));
window.addEventListener("keydown", (e) => {
  if (e.repeat || e.metaKey || e.ctrlKey || e.altKey) return;
  const t = e.target; if (t && (t.tagName === "INPUT" || t.tagName === "SELECT" || t.tagName === "TEXTAREA")) return;
  if ($("#kbd").classList.contains("hidden")) return;
  const k = e.key.toLowerCase();
  if (k === "z") { S.kbdOct = Math.max(0, S.kbdOct - 1); updateOct(); return; }
  if (k === "x") { S.kbdOct = Math.min(7, S.kbdOct + 1); updateOct(); return; }
  const i = KEYMAP.indexOf(k); if (i < 0) return;
  e.preventDefault(); noteOn((S.kbdOct + 1) * 12 + i);
});
window.addEventListener("keyup", (e) => { const i = KEYMAP.indexOf(e.key.toLowerCase()); if (i >= 0) noteOff((S.kbdOct + 1) * 12 + i); });
window.addEventListener("blur", () => { for (const n of Array.from(held)) noteOff(n); });
window.addEventListener("resize", () => { if (S.view === "signals" && S.graph) renderSignals(); });

boot();

// ------------------------------------------------------------------ Trillium Zero mapping editor
// Built from GET /zero/schema (41 settings, ranges, groups). Every change is validated by
// tbased, sent to the Zero at once and stored in its profile, so it comes back after a replug.
async function zeroSchema() {
  if (!S.zs) { try { S.zs = await get("/zero/schema"); } catch (e) { S.zs = { groups: [], params: [], gm_drums: [] }; } }
  try { S.zpresets = (await get("/zero/presets")).presets; } catch (e) { S.zpresets = S.zpresets || []; }
  return S.zs;
}
const GM = (n) => { const d = S.zs && S.zs.gm_drums.find((x) => x[0] === n); return d ? d[1] : ""; };
function zOption(p, v) {
  if (p.kind === "channel") return Array.from({ length: 16 }, (_, i) => `<option value="${i}" ${i === v ? "selected" : ""}>${i + 1}${i === 9 ? " (drums)" : ""}</option>`).join("");
  if (p.kind === "note") {
    const drum = p.group === "strikes";
    return Array.from({ length: p.max - p.min + 1 }, (_, k) => { const n = p.min + k; const g = drum ? GM(n) : ""; return `<option value="${n}" ${n === v ? "selected" : ""}>${noteName(n)} · ${n}${g ? " · " + g : ""}</option>`; }).join("");
  }
  return p.choices.map(([cv, l]) => `<option value="${cv}" ${cv === v ? "selected" : ""}>${esc(l)}</option>`).join("");
}
function zControl(z, p, v, supported) {
  const dis = !z.found || !supported ? "disabled" : "";
  const id = `zp-${z.key}-${p.id}`;
  let ctl;
  if (p.kind === "bool") ctl = `<label class="switch"><input type="checkbox" id="${id}" data-zp="${p.id}" ${v ? "checked" : ""} ${dis}><span></span></label>`;
  else if (p.kind === "number" || p.kind === "cc") ctl = `<div class="znum"><input class="input mono" type="number" inputmode="numeric" id="${id}" data-zp="${p.id}" min="${p.min}" max="${p.max}" value="${v}" ${dis}>${p.unit ? `<span class="muted small">${esc(p.unit)}</span>` : ""}</div>`;
  else ctl = `<select class="input" id="${id}" data-zp="${p.id}" ${dis}>${zOption(p, v)}</select>`;
  const st = (z.params || []).find((x) => x.id === p.id);
  const differs = st && st.stored != null && st.stored !== st.value;
  return `<div class="zrow"><label for="${id}"><span>${esc(p.name)}</span>${p.help ? `<span class="muted small">${esc(p.help)}</span>` : ""}${!supported ? `<span class="badge off">needs firmware ${esc(p.since)}</span>` : ""}${differs ? `<span class="badge caution" title="Stored value ${st.stored}">not on device</span>` : ""}</label>${ctl}</div>`;
}
// Six strike directions drawn as a small kit map: what each direction plays.
function strikeMap(z) {
  const v = (id) => ((z.params || []).find((x) => x.id === id) || {}).value;
  const on = v(11) === 1, dirs = v(31) || 0;
  const cell = (label, id, n) => { const act = on && dirs >= n; const note = v(id); return `<div class="sdir ${act ? "on" : ""}"><b>${label}</b><span>${act ? esc(GM(note) || noteName(note)) : "—"}</span></div>`; };
  return `<div class="smap" aria-label="Strike directions">
    <div></div>${cell("Up", 33, 2)}${cell("Back", 37, 6)}
    ${cell("Left", 34, 4)}<div class="sdir mid"><b>Tap</b><span>${on ? esc(GM(v(13)) || noteName(v(13))) : "off"}</span></div>${cell("Right", 35, 4)}
    ${cell("Forward", 36, 6)}${cell("Down", 32, 2)}<div></div></div>`;
}
function zeroEditor(z) {
  if (!S.zs || !S.zs.params.length) return "";
  const caps = (z.hello && z.hello.caps) || 0;
  const sup = (id) => id <= 13 || (id <= 30 ? (caps & 0x10) : (caps & 0x20));
  const live = (id) => { const x = (z.params || []).find((p) => p.id === id); return x ? x.value : null; };
  const presets = (S.zpresets || []).map((p) => `<button class="chip ${z.preset === p.name ? "on" : ""}" data-zpreset="${esc(p.id)}" data-zkey="${esc(z.key)}" title="${esc(p.summary)}" ${z.found ? "" : "disabled"}>${esc(p.name)}${p.builtin ? "" : " ·"}</button>`).join("");
  const groups = S.zs.groups.map((g, gi) => {
    const rows = S.zs.params.filter((p) => p.group === g.id && live(p.id) !== null).map((p) => zControl(z, p, live(p.id), sup(p.id))).join("");
    if (!rows) return "";
    return `<details class="zgroup" ${gi === 0 || g.id === "strikes" ? "open" : ""}><summary><span>${esc(g.label)}</span><span class="muted small">${esc(g.help)}</span></summary>${g.id === "strikes" ? strikeMap(z) : ""}<div class="zrows" data-zkey="${esc(z.key)}">${rows}</div></details>`;
  }).join("");
  return `<section class="zedit" aria-labelledby="zed-${esc(z.key)}">
    <div class="row" style="align-items:baseline;margin-top:14px"><div class="lbl" id="zed-${esc(z.key)}">Mapping</div><span class="spacer"></span>
      <span class="row tight muted small" title="The Zero forgets its settings at every power cycle; the Base sends them back when it connects"><span>Restore on connect</span><label class="switch"><input type="checkbox" data-zauto="${esc(z.key)}" ${z.manual ? "" : "checked"} ${z.profile ? "" : "disabled"}><span></span></label></span></div>
    <div class="zsum mono" id="zsum-${esc(z.key)}">${esc(z.summary || "")}</div>
    <div class="zchips">${presets}</div>
    ${groups}
    <div class="row wrap" style="margin-top:10px;gap:8px">
      <button class="btn small ghost" data-zact="recalibrate" data-zkey="${esc(z.key)}" ${z.found ? "" : "disabled"} title="Keep the Zero still for about a second">Recalibrate</button>
      <button class="btn small ghost" data-zact="zero-orientation" data-zkey="${esc(z.key)}" ${z.found ? "" : "disabled"} title="The current tilt becomes level">Set level</button>
      <button class="btn small ghost" data-zact="led-test" data-zkey="${esc(z.key)}" ${z.found ? "" : "disabled"}>LED test</button>
      <button class="btn small ghost" data-zact="panic" data-zkey="${esc(z.key)}" ${z.found ? "" : "disabled"}>Notes off</button>
      <button class="btn small ghost" data-zact="restore-defaults" data-zkey="${esc(z.key)}" ${z.found ? "" : "disabled"}>Firmware defaults…</button>
      <span class="spacer"></span>
      <button class="btn small ghost" data-zsave="${esc(z.key)}" ${z.found ? "" : "disabled"}>Save as preset…</button>
      <button class="btn small ghost" data-zexport="${esc(z.key)}">Export</button>
      <label class="btn small ghost" ${z.found ? "" : "aria-disabled=\"true\""}>Import…<input type="file" accept=".json,application/json" data-zimport="${esc(z.key)}" hidden></label>
    </div>
  </section>`;
}
const zPending = {};
function bindZeroEditor() {
  $$("[data-zp]").forEach((el) => el.addEventListener("change", () => {
    const key = el.closest("[data-zkey]").dataset.zkey, id = +el.dataset.zp;
    const v = el.type === "checkbox" ? (el.checked ? 1 : 0) : +el.value;
    const p = S.zs.params.find((x) => x.id === id);
    if (el.type === "number" && (isNaN(v) || v < p.min || v > p.max)) { toast(`${p.name}: ${p.min} to ${p.max}`, true); return; }
    (zPending[key] = zPending[key] || {})[id] = v;
    debounce("zero-" + key, async () => {
      const values = zPending[key]; delete zPending[key];
      try {
        const r = await post(`/devices/${encodeURIComponent(key)}/settings`, { values });
        const s = $("#zsum-" + CSS.escape(key)); if (s) s.textContent = r.summary;
        if (r.errors.length || r.not_taken.length) toast(`Not taken: ${r.errors.concat(r.not_taken.map(String)).join(", ")}`, true);
        else toast(`Sent to the Zero and saved (${r.sent.length} setting${r.sent.length === 1 ? "" : "s"})`);
        if ([11, 31, 32, 33, 34, 35, 36, 37, 13].some((i) => i in values)) renderDevices();
      } catch (e) { fail(e); renderDevices(); }
    }, 250);
  }));
  $$("[data-zpreset]").forEach((b) => b.onclick = async () => {
    try { b.disabled = true; const r = await post(`/devices/${encodeURIComponent(b.dataset.zkey)}/preset`, { id: b.dataset.zpreset, scene: true }); toast(`Mapping applied${r.scene ? ` · scene “${r.scene}” loaded` : ""}`); renderDevices(); } catch (e) { fail(e); b.disabled = false; }
  });
  $$("[data-zact]").forEach((b) => b.onclick = async () => {
    const a = b.dataset.zact;
    if (a === "restore-defaults" && !(await ask("Firmware defaults?", "The Zero goes back to its firmware defaults now. Its stored profile is kept, so it is restored at the next connect unless you save again.", "Restore defaults"))) return;
    try { await post(`/devices/${encodeURIComponent(b.dataset.zkey)}/action`, { action: a }); toast({ recalibrate: "Recalibrating: keep the Zero still", "zero-orientation": "Current tilt is now level", "led-test": "LED test", panic: "All notes off", "restore-defaults": "Firmware defaults restored" }[a]); if (a === "restore-defaults") renderDevices(); } catch (e) { fail(e); }
  });
  $$("[data-zauto]").forEach((b) => b.onchange = async () => { try { await post(`/devices/${encodeURIComponent(b.dataset.zauto)}/auto`, { manual: !b.checked }); toast(b.checked ? "Profile restored automatically on connect" : "Profile restored only by hand"); } catch (e) { fail(e); b.checked = !b.checked; } });
  $$("[data-zsave]").forEach((b) => b.onclick = async () => {
    const name = await askText("Save mapping as preset", "Name for this mapping. It appears with the built-in presets and can be exported for the Trillium app.", "My mapping", "Save");
    if (!name) return;
    try { await post("/zero/presets", { name, key: b.dataset.zsave }); toast(`Saved “${name}”`); renderDevices(); } catch (e) { fail(e); }
  });
  $$("[data-zexport]").forEach((b) => b.onclick = async () => {
    try {
      const j = await get(`/devices/${encodeURIComponent(b.dataset.zexport)}/export`);
      const a = document.createElement("a"); a.href = URL.createObjectURL(new Blob([JSON.stringify(j, null, 2)], { type: "application/json" })); a.download = "trillium-mapping.json"; a.click(); URL.revokeObjectURL(a.href);
    } catch (e) { fail(e); }
  });
  $$("[data-zimport]").forEach((inp) => inp.onchange = async () => {
    const f = inp.files[0]; if (!f) return;
    try { const preset = JSON.parse(await f.text()); const r = await post(`/devices/${encodeURIComponent(inp.dataset.zimport)}/import`, { preset }); toast(`Imported “${r.name}”`); renderDevices(); } catch (e) { fail(e); }
  });
}

// ------------------------------------------------------------------ firmware card
function firmwareCard(fw) {
  if (!fw) return "";
  const z = (fw.zeros || [])[0];
  const lat = fw.latest && fw.latest.tag ? `${esc(fw.latest.tag)}${fw.latest.asset ? ` · <a href="${esc(fw.latest.asset.download)}" target="_blank" rel="noopener noreferrer">${esc(fw.latest.asset.name)}</a>` : ""}` : "not checked";
  const imgs = (fw.images || []).map((i) => { const r = i.report; return `<tr><td class="mono">${esc(i.name)}</td><td>${r.ok ? '<span class="badge ok">valid</span>' : `<span class="badge caution">refused</span> <span class="muted small">${esc(r.problems.join("; "))}</span>`}</td><td class="mono muted small">${r.blocks} blocks · 0x${r.lo.toString(16)}–0x${r.hi.toString(16)}</td><td class="mono muted small">${esc((r.sha256 || "").slice(0, 12))}</td></tr>`; }).join("");
  const drives = (fw.drives || []).map((d) => `<span class="badge">${esc(d.mount || d.device)}</span>`).join(" ") || '<span class="muted">none (normal; it appears only while the Zero is in its bootloader)</span>';
  return `<div class="card">
    <div class="card-head"><h3>Zero firmware</h3><span class="spacer"></span><span class="badge ${z ? "ok" : "off"}">${z ? "running " + esc(z.firmware) : "no Zero"}</span></div>
    <div class="row wrap">
      <div class="field"><label>On the Zero</label><div class="mono">${z ? esc(z.firmware) + (z.bootloader_on_request ? " · can restart into its bootloader" : "") : "—"}</div></div>
      <div class="field"><label>Latest published</label><div class="mono">${lat}</div></div>
      <div class="field"><label>Bootloader drive</label><div>${drives}</div></div>
    </div>
    ${imgs ? `<div class="tbl-scroll" style="margin-top:8px"><table><thead><tr><th>Image on the Base</th><th>Check</th><th>Range</th><th>SHA-256</th></tr></thead><tbody>${imgs}</tbody></table></div>` : ""}
    <div class="row wrap" style="margin-top:10px;gap:8px">
      <label class="btn small ghost">Check an image…<input type="file" accept=".uf2" id="fw-file" hidden></label>
      <button class="btn small ghost" id="fw-latest">Check for a newer release</button>
      <span class="muted small" id="fw-out"></span>
    </div>
    <div class="muted small" style="margin-top:8px">Checking reads the file only: application window 0x27000–0xEC000, nRF52840 family, never a bootloader image. Installing writes the Zero's flash and asks for a typed confirmation; it keeps a backup of the current image. CLI: <span class="mono">trillium-base firmware check FILE.uf2</span>. Upgrade, restore and backups: <a href="#firmware">Firmware</a>.</div>
  </div>`;
}
function bindFirmware(fw) {
  const f = $("#fw-file");
  if (f) f.onchange = async () => {
    const file = f.files[0]; if (!file) return;
    try {
      const r = await fetch(`${API}/firmware/check?name=${encodeURIComponent(file.name)}`, { method: "POST", headers: { "Authorization": "Bearer " + S.token, "Content-Type": "application/octet-stream" }, body: await file.arrayBuffer() });
      const j = await r.json(); if (!r.ok) throw new Error(j.error || r.statusText);
      const ok = j.report.ok;
      $("#fw-out").innerHTML = ok ? `<span class="badge ok">valid</span> ${esc(j.report.version || "")} ${esc(j.compare.note || "")}` : `<span class="badge caution">refused</span> ${esc(j.report.problems.join("; "))}`;
      if (ok && (fw.zeros || []).length) {
        const z = fw.zeros[0];
        if (await dialog({ title: "Install this firmware?", body: `<p>${esc(file.name)} (${esc(j.compare.note || "")}) will be written to the Trillium Zero <span class="mono">${esc(z.key)}</span>. The Zero restarts into its bootloader, the current image is backed up on the Base, and the Zero restarts again. Its mapping is restored from the profile.</p>`, typed: "install", ok: "Install" }) !== null) {
          toast("Installing… keep the Zero plugged in");
          const u = await post("/firmware/update", { key: z.key, name: file.name, confirm: true });
          toast(u.ok ? `Firmware ${u.after} installed` : `Update finished with problems: ${(u.log || []).join("; ")}`, !u.ok);
        }
      }
      renderDevices();
    } catch (e) { fail(e); }
  };
  const l = $("#fw-latest");
  if (l) l.onclick = async () => { try { l.disabled = true; const r = await get("/firmware?refresh=1"); toast(r.latest && r.latest.tag ? `Latest release: ${r.latest.tag}` : "Could not reach the release page"); renderDevices(); } catch (e) { fail(e); l.disabled = false; } };
}

// ------------------------------------------------------------------ Play (iPad first)
const PADS = [[49, "Crash"], [51, "Ride"], [46, "Open hat"], [42, "Closed hat"], [50, "High tom"], [47, "Mid tom"], [45, "Low tom"], [41, "Floor tom"], [38, "Snare"], [37, "Rim"], [39, "Clap"], [36, "Kick"]];
async function renderPlay() {
  let sc = { scenes: [], active: "" }, dev = { zeros: [] };
  try { [sc, dev] = await Promise.all([get("/scenes"), get("/devices"), zeroSchema()]); } catch (e) { fail(e); }
  if (S.view !== "play") return;
  const z = (dev.zeros || []).find((x) => x.found);
  const master = S.status ? S.status.master_db : -18;
  const scenes = (sc.scenes || []).map((s) => `<button class="bigchip ${s.name === sc.active ? "on" : ""}" data-pscene="${esc(s.name)}" title="${esc(s.description)}">${esc(s.name)}</button>`).join("");
  const maps = z ? (S.zpresets || []).filter((p) => p.builtin).map((p) => `<button class="bigchip ${z.preset === p.name ? "on" : ""}" data-pmap="${esc(p.id)}" title="${esc(p.summary)}">${esc(p.name)}</button>`).join("") : "";
  $("#main").innerHTML = head("Play", sc.active ? `Scene <b>${esc(sc.active)}</b>` : "") + `
    <div class="play">
      <section class="pcard"><h2>Scene</h2><div class="bigchips">${scenes}</div></section>
      ${z ? `<section class="pcard"><h2>Trillium Zero</h2><div class="psum">${esc(z.summary || "")}</div><div class="bigchips">${maps}</div></section>` : `<section class="pcard"><h2>Trillium Zero</h2><div class="muted">Plug in a Trillium Zero to play it here. Pads below work without one.</div></section>`}
      <section class="pcard pads-card"><h2>Pads <span class="muted small">GM drums, channel 10</span></h2><div class="pads">${PADS.map(([n, l]) => `<button class="pad" data-pad="${n}"><b>${esc(l)}</b><span>${noteName(n)}</span></button>`).join("")}</div></section>
      <section class="pcard"><h2>Level</h2><div class="plevel"><input type="range" id="p-master" min="-60" max="-6" step="0.5" value="${master}" aria-label="Master level"><output id="p-master-v" class="mono">${fmtDb(master)}</output></div>
        <button class="btn panic big" id="p-panic">All sound off</button></section>
    </div>`;
  $$("[data-pscene]").forEach((b) => b.onclick = async () => { try { await post(`/scenes/${encodeURIComponent(b.dataset.pscene)}/load`); toast(`Scene ${b.dataset.pscene}`); renderPlay(); } catch (e) { fail(e); } });
  $$("[data-pmap]").forEach((b) => b.onclick = async () => { try { const r = await post(`/devices/${encodeURIComponent(z.key)}/preset`, { id: b.dataset.pmap, scene: true }); toast(`Mapping applied${r.scene ? ` · scene ${r.scene}` : ""}`); renderPlay(); } catch (e) { fail(e); } });
  $$("[data-pad]").forEach((b) => {
    const n = +b.dataset.pad;
    const down = (e) => { e.preventDefault(); b.classList.add("hit"); const r = b.getBoundingClientRect(); const y = e.clientY ? 1 - (e.clientY - r.top) / r.height : 0.7; const vel = Math.max(40, Math.min(127, Math.round(50 + y * 77))); post("/midi", { bytes: [0x99, n, vel] }).catch(fail); };
    const up = () => { if (!b.classList.contains("hit")) return; b.classList.remove("hit"); post("/midi", { bytes: [0x89, n, 0] }).catch(() => {}); };
    b.addEventListener("pointerdown", down); b.addEventListener("pointerup", up); b.addEventListener("pointerleave", up); b.addEventListener("pointercancel", up);
  });
  bindSynthCtl($("#p-master"), "#p-master-v");
  $("#p-panic").onclick = () => post("/panic").then(() => toast("All sound off")).catch(fail);
}

// ------------------------------------------------------------------ first-run setup (docs/first-run.md)
const SETUP_STEPS = [
  ["pair", "Pair", "This browser is paired with the unit."],
  ["name", "Name and clock", "Check the unit's name and that its clock is right."],
  ["sound", "Sound check", "Make sure the DAC output plays, quietly."],
  ["play", "Play something", "Plug in a controller and hear it."],
  ["access", "Network and access", "Who can reach this unit. Radios stay off."],
  ["save", "Save it", "Backups and the app list."],
];
async function renderSetup() {
  let st = { done: [], skipped: [] }, info = S.info || {}, sys = S.sys || {}, dev = { zeros: [], usb: [] }, ins = [];
  try { [st, dev, ins] = await Promise.all([get("/setup"), get("/devices"), get("/midi/inputs")]); } catch (e) { fail(e); }
  if (S.view !== "setup") return;
  const cur = S.setupStep || SETUP_STEPS.find(([id]) => !st.done.includes(id) && !st.skipped.includes(id))?.[0] || "save";
  S.setupStep = cur;
  const idx = SETUP_STEPS.findIndex(([id]) => id === cur);
  const nav = SETUP_STEPS.map(([id, t], i) => `<li class="${id === cur ? "on" : ""} ${st.done.includes(id) ? "done" : st.skipped.includes(id) ? "skip" : ""}"><button data-sstep="${id}"><span class="n">${st.done.includes(id) ? "✓" : i + 1}</span>${esc(t)}</button></li>`).join("");
  const cli = (c) => `<details class="cli"><summary>Command line</summary><pre class="mono">${esc(c)}</pre></details>`;
  const svc = sys.services || [];
  const body = {
    pair: `<p>Paired. This is <b>${esc(info.device || "Trillium Base")}</b> (${esc(info.hostname || "")}), version ${esc(info.version || "")}.</p><p class="muted">To pair a phone or another iPad, open Settings › Pairing, or run the command below and scan the QR code.</p>${cli("trillium-base pair --qr")}`,
    name: `<div class="row wrap"><div class="field"><label for="s-name">Unit name</label><div class="row" style="gap:6px"><input class="input mono" id="s-name" maxlength="40" autocomplete="off" value="${esc(info.hostname || "")}" placeholder="studio"><button class="btn" id="s-rename">Rename</button></div><div class="muted small" id="s-name-hint">Lower-case letters, digits and hyphens. It is also the unit's address: <span class="mono">name.local</span></div></div><div class="field"><label>Clock on the unit</label><div class="mono">${esc(sys.time || sys.clock || new Date().toString().slice(0, 24))}</div></div><div class="field"><label>This browser</label><div class="mono">${esc(new Date().toString().slice(0, 24))}</div></div></div>${cli("timedatectl status")}`,
    sound: `<p>Plug headphones or a speaker into the DAC and <b>turn it down</b>. The test plays a short phrase at the current master level (${fmtDb(S.status ? S.status.master_db : -18)}, never above −18 dB here).</p><div class="row wrap"><button class="btn big" id="s-tone">Play test sound</button><button class="btn ghost" id="s-heard">I heard it</button><button class="btn ghost" id="s-none">No sound</button></div><div id="s-check"></div>${cli("trillium-base note 69 60 1")}`,
    play: `<p>Detected MIDI inputs: ${(ins || []).map((i) => `<span class="badge ok">${esc(i.label || i.name || i)}</span>`).join(" ") || '<span class="muted">none yet — plug in a USB MIDI controller or a Trillium Zero</span>'}</p>${(dev.zeros || []).some((z) => z.found) ? `<p>A Trillium Zero is connected: ${esc((dev.zeros.find((z) => z.found) || {}).summary || "")}. Try the <a href="#play">Play</a> view's Drum kit.</p>` : ""}<p>New MIDI devices are routed to Trillium Synth automatically. Play a key or tap a pad:</p><div class="pads small">${PADS.slice(8).map(([n, l]) => `<button class="pad" data-spad="${n}"><b>${esc(l)}</b></button>`).join("")}</div>${cli("trillium-base inputs\ntrillium-base devices show")}`,
    access: `<p>Nothing here transmits on a radio. Bluetooth and Wi-Fi stay off until you turn them on yourself in Settings.</p><div class="tbl-scroll"><table><tbody>${svc.map((s) => `<tr><td>${esc(s.name)}</td><td><span class="badge ${s.active ? "ok" : "off"}">${s.active ? "on" : "off"}</span></td><td class="muted small">${esc(s.risk || "")}</td></tr>`).join("") || '<tr><td class="muted">Service list loads from the Overview.</td></tr>'}</tbody></table></div>${cli("trillium-base apps list\nsystemctl --user status shairport-sync")}`,
    save: `<p>Your scenes, Zero profiles and settings live in <span class="mono">~/.config/trillium-base</span>; recordings in <span class="mono">~/.local/share/trillium-base</span>. Back them up to the NAS or a USB stick.</p><p class="muted">Apps (AirPlay, Bluetooth MIDI, FluidSynth, ZynAddSubFX, Cabbage) are listed with their licences and switches by the app manager.</p>${cli("tar -czf ~/trillium-backup.tgz -C ~ .config/trillium-base\ntrillium-base apps list")}`,
  }[cur];
  $("#main").innerHTML = head("Set up", `Step ${idx + 1} of 6 · every step can be skipped`) + `
    <div class="setup"><ol class="ssteps">${nav}</ol>
      <section class="pcard"><h2>${esc(SETUP_STEPS[idx][1])}</h2><p class="muted">${esc(SETUP_STEPS[idx][2])}</p>${body}
        <div class="row" style="margin-top:16px;gap:8px"><span class="spacer"></span><button class="btn ghost" id="s-skip">Skip</button><button class="btn primary" id="s-next">${idx === 5 ? "Finish" : "Done, next"}</button></div></section></div>`;
  const mark = async (field) => {
    const s = { done: st.done.filter((x) => x !== cur), skipped: st.skipped.filter((x) => x !== cur) };
    s[field].push(cur);
    try { await put("/setup", s); } catch (e) { fail(e); }
    if (idx === 5) { S.setupStep = null; toast("Setup finished"); location.hash = "play"; return; }
    S.setupStep = SETUP_STEPS[idx + 1][0]; renderSetup();
  };
  $("#s-next").onclick = () => mark("done");
  $("#s-skip").onclick = () => mark("skipped");
  $$("[data-sstep]").forEach((b) => b.onclick = () => { S.setupStep = b.dataset.sstep; renderSetup(); });
  const nm = $("#s-name"), rn = $("#s-rename");
  if (nm && rn) {
    const clean = (v) => v.trim().toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40);
    nm.addEventListener("input", () => { const c = clean(nm.value); $("#s-name-hint").innerHTML = c ? `The address will be <span class="mono">${esc(c)}.local</span>` : "Lower-case letters, digits and hyphens."; });
    rn.onclick = async () => {
      const name = clean(nm.value);
      if (!name || name === info.hostname) return;
      if (!(await ask(`Rename the unit to ${esc(name)}?`, `Its address becomes <span class="mono">${esc(name)}.local</span>. Open the console there afterwards; the browser may ask to pair again at the new address.`, "Rename"))) return;
      rn.disabled = true;
      try {
        await post("/system/name", { name });
        const url = `${location.protocol}//${name}.local${location.port ? ":" + location.port : ""}/`;
        $("#s-name-hint").innerHTML = `Renamed. Open the console at <a href="${esc(url)}">${esc(url)}</a> (it can take a few seconds to be found on the network).`;
        if (S.info) S.info.hostname = name;
      } catch (e) { fail(e); }
      rn.disabled = false;
    };
  }
  const tone = $("#s-tone"); if (tone) tone.onclick = () => post("/midi", { bytes: [0x90, 69, 50] }).then(() => setTimeout(() => post("/midi", { bytes: [0x80, 69, 0] }), 1200)).catch(fail);
  const heard = $("#s-heard"); if (heard) heard.onclick = () => mark("done");
  const none = $("#s-none"); if (none) none.onclick = () => { $("#s-check").innerHTML = `<ul class="muted"><li>DAC detected: ${S.sys && S.sys.dac ? "yes (" + esc(S.sys.dac.state) + ")" : "no — check the HAT and the overlay line in config.txt"}</li><li>Master level: ${fmtDb(S.status ? S.status.master_db : -18)} (raise it a little in the header if very low)</li><li>Synth running: ${S.status && S.status.running ? "yes" : "check Overview › Services"}</li><li>Output linked: see Signals</li></ul>`; };
  $$("[data-spad]").forEach((b) => b.addEventListener("pointerdown", () => post("/midi", { bytes: [0x99, +b.dataset.spad, 100] }).catch(fail)));
}

// First visit after pairing: open the setup steps once, unless they were finished or skipped.
// Called from start(), so it also runs right after a browser is paired (it used to run once at
// page load, before pairing, and so never opened on a new unit).
async function maybeOpenSetup() {
  if (location.hash || !S.token) return;
  try { const st = await get("/setup"); if (!st.done.length && !st.skipped.length && !st.dismissed) location.hash = "setup"; } catch (e) {}
}

// ================================================================== six-view console
// Play · Listen · Record · Devices · Sounds & apps · Settings. Depth stays one tap away:
// the patch panel, system details, scenes and the scene MIDI map sit under Advanced.

// ------------------------------------------------------------------ Listen
async function renderListen() {
  let recs = { recordings: [] };
  try { recs = await get("/recordings"); } catch (e) { fail(e); }
  if (S.view !== "listen") return;
  const sys = S.sys || {}, dac = sys.dac;
  const air = (sys.services || []).filter((x) => /airplay|shairport/i.test(x.id + " " + x.name));
  const master = S.status ? S.status.master_db : -18;
  const airRows = air.map((x) => `<div class="lrow"><span class="dot ${x.active ? "ok" : ""}"></span><div class="grow"><b>${esc(x.name)}</b><div class="muted small">${x.active ? "On: phones and Macs on this network can play here" : "Off"}</div></div>${x.control === "console" ? `<label class="switch"><input type="checkbox" data-lsvc="${esc(x.id)}" ${x.active ? "checked" : ""} aria-label="${esc(x.name)}"><span></span></label>` : `<span class="muted small">${x.active ? "on" : "off"}</span>`}</div>`).join("") || `<div class="muted">AirPlay is not installed on this unit.</div>`;
  const recRows = recs.recordings.slice(0, 20).map((c) => `<div class="lrow"><button class="btn ghost" data-lplay="${esc(c.id)}" aria-label="Play ${esc(c.id)} on the speakers" title="Play on the speakers">▶</button><div class="grow"><b>${esc(c.created.replace("T", " ").slice(0, 16))}</b><div class="muted small">${esc(recWhat(c))} · ${c.duration_s.toFixed(1)} s${recSilent(c) ? ` · <span class="badge caution" title="Nothing reached the recorder: it recorded the synth while the player was playing (before this was fixed)">silent</span>` : ""}</div></div><button class="btn ghost small" data-lweb="${esc(c.id)}" title="Play in this browser instead">In browser</button></div>`).join("") || `<div class="muted">Nothing recorded yet. Use Record to make a take.</div>`;
  $("#main").innerHTML = `<div class="mu li">${head("Listen", `<div class="mu-head-ctl">${outChip("li-out-ind")}</div>`)}
    <div class="play">
      <section class="pcard pads-card"><h2>Recordings <span class="muted small">play on the speakers</span></h2><div id="l-player"></div>${recRows}</section>
      <section class="pcard"><h2>Synth output</h2>
        <div class="lrow"><span class="dot ${dac && dac.state === "RUNNING" ? "ok" : ""}"></span><div class="grow"><b>${esc((dac && (dac.description || dac.name)) || "DAC")}</b><div class="muted small">${dac ? esc(dac.state.toLowerCase()) : "no DAC sink"} · the synth always plays here</div></div></div>
        <div class="plevel"><input type="range" id="l-master" min="-60" max="-6" step="0.5" value="${master}" aria-label="Synth master level"><output id="l-master-v" class="mono">${fmtDb(master)}</output></div>
        <div class="muted small">The synth master and limiter cover the synth, FluidSynth and ZynAddSubFX. Recordings, music, radio and spoken play on the speakers chosen above, at each speaker's own level.</div>
      </section>
      <section class="pcard"><h2>AirPlay receive</h2>${airRows}</section>
    </div>
    <aside id="mu-queue" class="mu-queue ${MU.queueOpen ? "" : "hidden"}" aria-label="Play queue"></aside>
    <div id="mu-bar" class="mu-bar" role="region" aria-label="Now playing"></div></div>`;
  outChipBind($("#main"));
  muStartPoll();
  bindSynthCtl($("#l-master"), "#l-master-v");
  $$("[data-lsvc]").forEach((el) => el.addEventListener("change", async () => {
    const x = air.find((v) => v.id === el.dataset.lsvc), on = el.checked;
    if (on) { const go = await dialog({ title: `Turn on ${x.name}?`, body: `<p>${esc(x.risk)}</p>`, ok: "Turn on" }); if (go == null) { el.checked = false; return; } }
    try { await post(`/services/${x.id}`, { on, confirm: "" }); toast(on ? "AirPlay on" : "AirPlay off"); } catch (e) { fail(e); el.checked = !on; }
  }));
  $$("[data-lplay]").forEach((b) => b.onclick = () => muPlay({ kind: "take", id: b.dataset.lplay }, false));
  $$("[data-lweb]").forEach((b) => b.onclick = () => playRecording(b.dataset.lweb, $("#l-player")));
}

// What a take recorded, and whether it is digital silence (peak known and at the floor).
function recWhat(c) {
  if (c.what === "player") return c.playing ? `What was playing: ${c.playing}` : "What was playing";
  return c.scene ? `Synth · ${c.scene}` : "Synth";
}
function recSilent(c) { return c.peak_dbfs != null ? c.peak_dbfs <= -119 : false; }

async function playRecording(id, where) {
  try {
    where.innerHTML = `<div class="muted small">Loading ${esc(id)}…</div>`;
    const r = await fetch(`/api/v1/recordings/${encodeURIComponent(id)}/audio`, { headers: { Authorization: `Bearer ${S.token}` } });
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    const url = URL.createObjectURL(await r.blob());
    if (S.recUrl) URL.revokeObjectURL(S.recUrl);
    S.recUrl = url;
    where.innerHTML = `<div class="lplayer"><b>${esc(id)}</b><audio controls autoplay src="${url}"></audio><div class="muted small">Plays in this browser, not on the unit.</div></div>`;
  } catch (e) { where.innerHTML = ""; fail(e); }
}

// ------------------------------------------------------------------ Record
async function renderRecord() {
  let recs = { recordings: [], location: "" }, ready = { stems: [], missing: [], captures: "" };
  try { [recs, ready] = await Promise.all([get("/recordings"), post("/record/preview")]); } catch (e) { fail(e); }
  if (S.view !== "record") return;
  const rec = (S.status && S.status.rec) || {};
  const inp = (S.status && S.status.input) || {};
  const rows = recs.recordings.slice(0, 30).map((c) => `<tr><td><button class="btn ghost small" data-rplay="${esc(c.id)}" aria-label="Play ${esc(c.id)}">▶</button></td><td class="small">${esc(c.created.replace("T", " ").slice(0, 19))}</td><td class="small">${esc(recWhat(c))}${recSilent(c) ? ` <span class="badge caution">silent</span>` : ""}</td><td class="num">${c.duration_s.toFixed(1)} s</td><td>${c.filed ? `<span class="badge ok">filed</span>` : `<span class="badge caution">on this unit</span>`}</td></tr>`).join("") || `<tr><td class="empty" colspan="5">No recordings yet.</td></tr>`;
  $("#main").innerHTML = head("Record", "Takes of the master, plus a stem for each armed input") + `
    <div class="play">
      <section class="pcard"><h2>Take</h2>
        <button class="btn big ${rec.recording ? "panic" : "primary"}" id="r-toggle" style="width:100%">${rec.recording ? `Stop · ${fmtTime(rec.seconds || 0)}` : "● Start recording"}</button>
        <div class="muted small" style="margin-top:10px">Records what is playing, as 32-bit float WAV. While Music, Radio or Spoken plays, a take records the player (the signal the speakers get). Otherwise it records the synth master (after the limiter), plus a stem WAV for each armed input. Arm inputs on <a href="#signals">Signals</a> (or the Devices picker). ${inp.connected ? "An input is connected now." : ""}</div>
      </section>
      <section class="pcard" id="r-inputs"><h2>Armed inputs</h2>
        <div class="muted small">${esc(ready.captures || "Record captures inputs attached to this unit, not this browser's microphone")}. Meters show the armed inputs live, before and during a take; Monitor stays as set, so nothing is sent to the speakers unless Monitor is on.</div>
        <div id="r-warn">${recWarn(ready.missing)}</div>
        <div id="r-stems">${(ready.stems || []).map(recStemHtml).join("") || `<div class="muted small" style="margin-top:8px">No inputs armed. A take records the master only. Arm inputs on <a href="#signals">Signals</a>.</div>`}</div>
      </section>
      <section class="pcard"><h2>Where takes go</h2><div class="mono small">${esc(recs.location)}</div><div class="muted small" style="margin-top:6px">Takes stay on this unit until filed to the NAS archive (Settings).</div><a class="btn ghost" href="#settings" style="margin-top:10px">Recording settings</a></section>
      <section class="pcard pads-card"><h2>Recordings</h2><div id="r-player"></div><div class="tbl-scroll"><table class="tbl"><thead><tr><th><span class="sr">Play</span></th><th>When</th><th>Source</th><th class="num">Length</th><th>State</th></tr></thead><tbody>${rows}</tbody></table></div></section>
    </div>`;
  $("#r-toggle").onclick = async () => {
    const on = !(S.status && S.status.rec.recording);
    try { const r = await recPost(on); if (!r) return; toast(on ? `Recording ${r.id}` : `Saved ${r.card.id} (${r.card.duration_s.toFixed(1)} s)`); setTimeout(renderRecord, 300); } catch (e) { fail(e); }
  };
  $$("[data-rplay]").forEach((b) => b.onclick = () => playRecording(b.dataset.rplay, $("#r-player")));
  $$("[data-r-gain]").forEach((el) => {
    const id = el.dataset.rGain;
    bindCtl(el, "ingain:" + id, (db) => post(`/input/sources/${encodeURIComponent(id)}`, { gain_db: db }),
      (db) => { const gv = document.querySelector(`[data-r-gv="${CSS.escape(id)}"]`); if (gv) gv.textContent = fmtDb(db).replace(" dB", ""); });
  });
  clearInterval(S.recTimer);
  let ticks = 0;
  S.recTimer = setInterval(() => {
    if (S.view !== "record") { clearInterval(S.recTimer); return; }
    const b = $("#r-toggle"), r = S.status && S.status.rec;
    if (b && r) b.textContent = r.recording ? `Stop · ${fmtTime(r.seconds || 0)}` : "● Start recording";
    // Keep the pre-record meter lease (15 s) while this page is open.
    if (++ticks % 10 === 0) {
      if (S.ws && S.ws.readyState === 1) S.ws.send(JSON.stringify({ t: "record-preview" }));
      else post("/record/preview").catch(() => {});
    }
    paintRecordInputs(S.status && S.status.input);
  }, 500);
}
function recWarn(missing) {
  if (!missing || !missing.length) return "";
  return `<div class="risk caution" style="margin-top:8px"><b>!</b> Armed but not attached to this unit: ${missing.map(esc).join(", ")}. A synth take would write a silent stem for it. Plug it in, <button class="btn ghost small" data-restart-audio>Restart audio devices</button>, or disarm it on <a href="#signals">Signals</a>. Start recording asks before recording anyway.</div>`;
}
function recStemHtml(s) {
  const id = esc(s.id), db = s.gain_db == null ? 0 : s.gain_db;
  return `<div class="r-stem" data-r-stem="${id}">
    <span class="badge ${s.present ? "ok" : "caution"}" data-r-pres="${id}">${s.present ? "connected" : "missing"}</span>
    <b class="r-stem-l">${esc(s.label)}</b>
    <span class="mtr" data-in-mtr="${id}" title="Live peak after gain"><i><b></b></i><i><b></b></i></span>
    <input type="range" class="mini" data-r-gain="${id}" min="-60" max="24" step="0.5" value="${db}" aria-label="${esc(s.label)} gain" title="Input gain (−60 to +24 dB)">
    <span class="sv mono small" data-r-gv="${id}">${fmtDb(db).replace(" dB", "")}</span>
    <span class="badge mono" data-r-clip="${id}" title="Peak after gain; CLIP at −0.1 dBFS or above (held 2 s)">—</span>
  </div>`;
}
function paintRecordInputs(inp) {
  if (!inp || S.view !== "record") return;
  const w = $("#r-warn");
  if (w) { const h = recWarn(inp.missing); if (w.dataset.h !== h) { w.dataset.h = h; w.innerHTML = h; } }
  for (const s of inp.sources || []) {
    const pres = document.querySelector(`[data-r-pres="${CSS.escape(s.id)}"]`);
    if (pres && s.present != null) { pres.className = "badge " + (s.present ? "ok" : "caution"); pres.textContent = s.present ? "connected" : "missing"; }
    const clip = document.querySelector(`[data-r-clip="${CSS.escape(s.id)}"]`);
    if (clip) {
      const pk = Math.max(...(s.peak_db || [-120]));
      clip.className = "badge mono " + (s.clip ? "clip" : pk > -6 ? "caution" : "");
      clip.textContent = s.clip ? "CLIP" : pk <= -119 ? "—" : pk.toFixed(1) + " dB";
    }
    if (s.gain_db != null) ctlServer("ingain:" + s.id, s.gain_db);
  }
}

// ------------------------------------------------------------------ Devices: MIDI router + monitor
async function renderDevices() {
  await renderDevicesBase();
  if (S.view !== "devices") return;
  let r;
  try { r = await get("/midi/router"); } catch (e) { fail(e); return; }
  if (!S.midiLog || !S.midiLog.length) { try { const m = await get("/midi/monitor?limit=200"); S.midiLog = (m.events || []).slice(-200).reverse(); } catch (e) { /* the live stream fills it */ } }
  if (S.view !== "devices") return;
  S.router = r;
  const main = $("#main");
  let host = $("#router-host");
  if (!host) {
    host = document.createElement("div"); host.id = "router-host"; host.className = "grid g1";
    const ph = $(".page-head", main); if (ph) ph.insertAdjacentElement("afterend", host); else main.appendChild(host);
  }
  host.innerHTML = routerCard(r) + monitorCard();
  bindRouter();
  updateRouterMonitor(true);
}

const RT_FROM = (r) => [["any", "Every input"], ["zero", "Trillium Zero"], ["console", "Console pads and keys"], ["zero-motion", "Zero motion (CC 16-18)"], ...(r.sources || []).filter((s) => s.port > 0).map((s) => [`*${s.label}*`, s.label])];
const RT_TO = (r) => [["scene", `The scene (${r.scene_engine || "built-in synth"})`], ["synth", "Built-in synth"], ["fluidsynth", "FluidSynth (GM)"], ["zynaddsubfx", "ZynAddSubFX"], ...(r.destinations || []).map((d) => [`*${d.label}*`, d.label])];
const epLabel = (list, v) => (list.find((x) => x[0] === v) || [v, v.replace(/^\*|\*$/g, "")])[1];

function routeLine(rt, st, r) {
  const bits = [];
  if (rt.channels && rt.channels.length) bits.push(`ch ${rt.channels.join(",")}`);
  if (rt.to_channel) bits.push(`→ ch ${rt.to_channel}`);
  if (rt.note_lo > 0 || rt.note_hi < 127) bits.push(`${noteName(rt.note_lo)}–${noteName(rt.note_hi)}`);
  if (rt.types && rt.types.length) bits.push(rt.types.join(" + "));
  if (rt.transpose) bits.push(`${rt.transpose > 0 ? "+" : ""}${rt.transpose} st`);
  const live = st && st.active;
  return `<div class="rt" data-rid="${esc(rt.id)}">
    <label class="switch"><input type="checkbox" data-rt-on="${esc(rt.id)}" ${rt.enabled ? "checked" : ""} aria-label="Route ${esc(rt.name || rt.id)} on"><span></span></label>
    <div class="grow"><div><b>${esc(epLabel(RT_FROM(r), rt.from))}</b> <span class="muted">→</span> <b>${esc(epLabel(RT_TO(r), rt.to))}</b></div>
      <div class="muted small">${esc(rt.name || "")}${rt.name && bits.length ? " · " : ""}${esc(bits.join(" · "))}</div></div>
    <span class="badge ${live ? "ok" : "caution"}" title="${esc((st && st.note) || "")}">${live ? "live" : esc((st && st.note) || "idle")}</span>
    <button class="btn ghost small" data-rt-edit="${esc(rt.id)}">Edit</button>
    <button class="btn ghost small" data-rt-del="${esc(rt.id)}" aria-label="Delete route ${esc(rt.name || rt.id)}">✕</button>
  </div>`;
}

function routerCard(r) {
  const st = (id) => (r.status || []).find((s) => s.id === id);
  const routes = r.config.routes.map((rt) => routeLine(rt, st(rt.id), r)).join("") || `<div class="muted">No routes: nothing plays. Add one, or reset.</div>`;
  const srcs = (r.sources || []).filter((s) => s.port > 0);
  const prof = srcs.map((s) => {
    const p = r.config.profiles.find((x) => x.matches === `*${s.label}*`) || {};
    return `<div class="prof" data-prof="${esc(`*${s.label}*`)}"><b>${esc(s.label)}</b>${s.device ? ` <span class="badge ok">${esc(s.device)}</span>` : ""}
      <div class="prow">
        <label class="row tight small"><input type="checkbox" data-pf="enabled" ${p.enabled === false ? "" : "checked"}> Use this device</label>
        <label class="small">Force channel <select class="input" data-pf="channel">${[0, ...Array.from({ length: 16 }, (_, i) => i + 1)].map((c) => `<option value="${c}" ${(p.channel || 0) === c ? "selected" : ""}>${c ? c : "keep"}</option>`).join("")}</select></label>
        <label class="small">Transpose <input class="input" type="number" min="-48" max="48" data-pf="transpose" value="${p.transpose || 0}"></label>
        <label class="small">Fixed velocity <input class="input" type="number" min="0" max="127" data-pf="velocity_fixed" value="${p.velocity_fixed || 0}" title="0 keeps the played velocity"></label>
        <label class="small">Velocity × <input class="input" type="number" min="0" max="4" step="0.05" data-pf="velocity_scale" value="${p.velocity_scale ?? 1}"></label>
        <span class="small">Drop: ${(r.types || []).map((t) => `<label class="row tight"><input type="checkbox" data-pf-block="${t}" ${(p.block || []).includes(t) ? "checked" : ""}> ${t}</label>`).join(" ")}</span>
      </div></div>`;
  }).join("") || `<div class="muted small">Connect a MIDI device to give it a profile.</div>`;
  return `<div class="card">
    <div class="card-head"><h3>MIDI routing</h3><span class="muted small">Any input to any destination: split by keys, merge several inputs, remap channels, filter messages. Saved and live.</span>
      <div class="spacer"></div><button class="btn primary small" id="rt-add">Add route</button></div>
    <div class="rts">${routes}</div>
    <div id="rt-form"></div>
    <details class="zgroup"><summary>Device profiles <span class="muted small">per-device channel, transpose, velocity and filters, applied before routes</span></summary>${prof}</details>
    <details class="zgroup"><summary>More <span class="muted small">reset, CLI</span></summary>
      <div class="row wrap" style="gap:8px;padding:6px 0 10px 22px"><button class="btn ghost small" id="rt-reset">Reset to “every input to the scene”</button></div>
      <pre class="mono small" style="margin-left:22px">trillium-base midi routes
trillium-base midi route add "*Launchkey*" fluidsynth --keys C2-B3 --to-ch 2
trillium-base midi profile set "*Launchkey*" channel=1 velocity_fixed=100
trillium-base midi monitor --follow</pre></details>
  </div>`;
}

function routeForm(r, rt) {
  rt = rt || { id: "", name: "", enabled: true, from: "any", to: "scene", channels: [], to_channel: 0, note_lo: 0, note_hi: 127, types: [], transpose: 0 };
  const opt = (list, v) => { const l = list.some((x) => x[0] === v) ? list : [...list, [v, v]]; return l.map(([k, n]) => `<option value="${esc(k)}" ${k === v ? "selected" : ""}>${esc(n)}</option>`).join(""); };
  return `<form class="rtf" id="rt-edit" data-id="${esc(rt.id)}">
    <div class="g2">
      <label class="field"><span>From</span><select class="input" name="from">${opt(RT_FROM(r), rt.from)}</select></label>
      <label class="field"><span>To</span><select class="input" name="to">${opt(RT_TO(r), rt.to)}</select></label>
    </div>
    <details ${rt.channels.length || rt.to_channel || rt.note_lo || rt.note_hi < 127 || rt.types.length || rt.transpose ? "open" : ""}><summary class="small">Channels, keys and filters</summary>
      <div class="g2">
        <label class="field"><span>Only channels (e.g. 1,10; empty = all)</span><input class="input" name="channels" value="${esc(rt.channels.join(","))}"></label>
        <label class="field"><span>Send on channel</span><select class="input" name="to_channel">${[0, ...Array.from({ length: 16 }, (_, i) => i + 1)].map((c) => `<option value="${c}" ${rt.to_channel === c ? "selected" : ""}>${c ? c : "keep"}</option>`).join("")}</select></label>
        <label class="field"><span>Lowest key</span><input class="input" name="note_lo" value="${noteName(rt.note_lo)}"></label>
        <label class="field"><span>Highest key</span><input class="input" name="note_hi" value="${noteName(rt.note_hi)}"></label>
        <label class="field"><span>Transpose (semitones)</span><input class="input" type="number" min="-48" max="48" name="transpose" value="${rt.transpose}"></label>
        <div class="field"><span>Messages (none ticked = all)</span><div class="row wrap">${(r.types || []).map((t) => `<label class="row tight"><input type="checkbox" name="type" value="${t}" ${rt.types.includes(t) ? "checked" : ""}> ${t}</label>`).join(" ")}</div></div>
      </div>
    </details>
    <label class="field"><span>Name (optional)</span><input class="input" name="name" value="${esc(rt.name)}"></label>
    <div class="row" style="gap:8px;justify-content:flex-end"><button type="button" class="btn ghost" id="rt-cancel">Cancel</button><button type="submit" class="btn primary">${rt.id ? "Save route" : "Add route"}</button></div>
  </form>`;
}

const noteNum = (v) => { v = String(v).trim(); if (/^\d+$/.test(v)) return Math.min(127, +v); const m = v.match(/^([A-Ga-g])([#b]?)(-?\d)$/); if (!m) return null; const pc = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 }[m[1].toUpperCase()] + (m[2] === "#" ? 1 : m[2] === "b" ? -1 : 0); const n = (+m[3] + 1) * 12 + pc; return n >= 0 && n <= 127 ? n : null; };

function bindRouter() {
  const r = S.router;
  const save = async (fn) => { try { S.router = await fn(); renderDevicesRouterOnly(); } catch (e) { fail(e); } };
  $("#rt-add").onclick = () => { $("#rt-form").innerHTML = routeForm(r); bindRouteForm(); };
  $$("[data-rt-edit]").forEach((b) => b.onclick = () => { $("#rt-form").innerHTML = routeForm(r, r.config.routes.find((x) => x.id === b.dataset.rtEdit)); bindRouteForm(); $("#rt-form").scrollIntoView({ block: "nearest" }); });
  $$("[data-rt-del]").forEach((b) => b.onclick = () => save(() => api("DELETE", `/midi/router/routes/${encodeURIComponent(b.dataset.rtDel)}`)));
  $$("[data-rt-on]").forEach((el) => el.onchange = () => { const rt = { ...r.config.routes.find((x) => x.id === el.dataset.rtOn), enabled: el.checked }; save(() => put(`/midi/router/routes/${encodeURIComponent(rt.id)}`, rt)); });
  $("#rt-reset").onclick = async () => { const go = await dialog({ title: "Reset MIDI routing?", body: "<p>Every route and device profile is replaced by one route: every input to the scene.</p>", ok: "Reset" }); if (go != null) save(() => post("/midi/router/reset")); };
  $$("[data-prof]").forEach((box) => {
    const send = () => {
      const p = { matches: box.dataset.prof, enabled: box.querySelector('[data-pf="enabled"]').checked, channel: +box.querySelector('[data-pf="channel"]').value, transpose: +box.querySelector('[data-pf="transpose"]').value || 0, velocity_fixed: +box.querySelector('[data-pf="velocity_fixed"]').value || 0, velocity_scale: +box.querySelector('[data-pf="velocity_scale"]').value || 1, block: $$("[data-pf-block]", box).filter((c) => c.checked).map((c) => c.dataset.pfBlock) };
      debounce("prof" + p.matches, () => put("/midi/router/profiles", p).then((x) => { S.router = x; toast("Device profile saved"); }).catch(fail), 400);
    };
    $$("input, select", box).forEach((el) => el.addEventListener("change", send));
  });
}

function bindRouteForm() {
  const f = $("#rt-edit");
  $("#rt-cancel").onclick = () => { $("#rt-form").innerHTML = ""; };
  f.onsubmit = async (ev) => {
    ev.preventDefault();
    const fd = new FormData(f);
    const lo = noteNum(fd.get("note_lo")), hi = noteNum(fd.get("note_hi"));
    if (lo == null || hi == null) return toast("Keys are note names like C2 or numbers 0-127", true);
    const chans = String(fd.get("channels") || "").split(",").map((x) => x.trim()).filter(Boolean).map(Number);
    if (chans.some((c) => !(c >= 1 && c <= 16))) return toast("Channels are 1-16", true);
    const rt = { name: fd.get("name") || "", enabled: true, from: fd.get("from"), to: fd.get("to"), channels: chans, to_channel: +fd.get("to_channel"), note_lo: lo, note_hi: hi, types: fd.getAll("type"), transpose: +fd.get("transpose") || 0 };
    const id = f.dataset.id;
    try {
      S.router = id ? await put(`/midi/router/routes/${encodeURIComponent(id)}`, { ...rt, enabled: (S.router.config.routes.find((x) => x.id === id) || {}).enabled ?? true }) : await post("/midi/router/routes", rt);
      toast(id ? "Route saved" : "Route added");
      renderDevicesRouterOnly();
    } catch (e) { fail(e); }
  };
}

function renderDevicesRouterOnly() {
  const host = $("#router-host"); if (!host || !S.router) return;
  host.innerHTML = routerCard(S.router) + monitorCard();
  bindRouter(); updateRouterMonitor(true);
}

function monitorCard() {
  return `<div class="card">
    <div class="card-head"><h3>MIDI monitor</h3><span class="muted small">Live: what came in and where it went</span><div class="spacer"></div>
      <button class="btn ghost small" id="mon-pause" aria-pressed="${S.monPaused ? "true" : "false"}">${S.monPaused ? "Resume" : "Pause"}</button>
      <button class="btn ghost small" id="mon-clear">Clear</button>
      <button class="btn ghost small" id="mon-csv">Download CSV</button></div>
    <div class="tbl-scroll mon"><table class="tbl"><thead><tr><th>Time</th><th>From</th><th>Ch</th><th>Message</th><th>To</th></tr></thead><tbody id="mon-body"></tbody></table></div>
  </div>`;
}

function updateRouterMonitor(force) {
  const b = $("#mon-body"); if (!b) return;
  if (!force && S.monPaused) return;
  if (!S.monBound) S.monBound = true;
  const rows = (S.midiLog || []).slice(0, 60).map((e) => `<tr><td class="mono small">${(e.t || 0).toFixed(2)}</td><td class="small">${esc(e.source || (e.port === 8 ? "console" : ""))}</td><td class="num">${e.ch}</td><td class="small">${esc(e.kind)} <span class="muted">${esc(e.text)}</span></td><td class="small">${e.to && e.to.length ? esc(e.to.join(", ")) : `<span class="muted">filtered</span>`}</td></tr>`).join("") || `<tr><td class="empty" colspan="5">No MIDI yet. Play a pad, a key or the Zero.</td></tr>`;
  b.innerHTML = rows;
  const p = $("#mon-pause"); if (p && !p.onclick) {
    p.onclick = () => { S.monPaused = !S.monPaused; p.textContent = S.monPaused ? "Resume" : "Pause"; p.setAttribute("aria-pressed", String(S.monPaused)); if (!S.monPaused) updateRouterMonitor(true); };
    $("#mon-clear").onclick = async () => { try { await api("DELETE", "/midi/monitor"); S.midiLog = []; updateRouterMonitor(true); } catch (e) { fail(e); } };
    $("#mon-csv").onclick = async () => {
      try {
        const r = await fetch("/api/v1/midi/monitor.csv", { headers: { Authorization: `Bearer ${S.token}` } });
        if (!r.ok) throw new Error(`HTTP ${r.status}`);
        const url = URL.createObjectURL(await r.blob()), a = document.createElement("a");
        a.href = url; a.download = `midi-monitor-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-")}.csv`; document.body.appendChild(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(url), 2000);
      } catch (e) { fail(e); }
    };
  }
}

// ------------------------------------------------------------------ Sounds & apps: engines and credits
function renderSounds() {
  renderSoundsBase();
  if (S.view !== "sounds" || !$("#main .page-head")) return;
  if (!S.eng || Date.now() - S.eng.t > 8000) {
    if (!S.engLoading) { S.engLoading = true; get("/engines").then((e) => { S.eng = { ...e, t: Date.now() }; S.engLoading = false; if (S.view === "sounds") renderSounds(); }).catch(() => { S.engLoading = false; }); }
  }
  const box = document.createElement("div");
  box.id = "apps-host";
  box.innerHTML = enginesCard() + `<div class="card"><div class="card-head"><h3>More</h3><span class="muted small">Scenes and the scene MIDI map</span></div><div class="row wrap" style="gap:8px"><a class="btn ghost" href="#scenes">Scenes</a><a class="btn ghost" href="#midimap">Scene MIDI map</a></div>${creditsHtml()}</div>`;
  $("#main .page-head").insertAdjacentElement("afterend", box);
  bindEngines();
}

function creditsHtml() {
  const items = ((S.samples && S.samples.banks) || []).filter((b) => b.credit);
  if (!items.length) return "";
  return `<div class="credits"><div class="lbl">Credits</div>${items.map((b) => `<div class="small">${esc(b.title)}: ${esc(b.credit)} <span class="badge">${esc(b.license)}</span></div>`).join("")}</div>`;
}

function enginesCard() {
  const e = S.eng;
  if (!e) return `<div class="card"><div class="card-head"><h3>Engines</h3></div><div class="muted small">Loading…</div></div>`;
  const fs = e.engines.find((x) => x.id === "fluidsynth") || {}, zy = e.engines.find((x) => x.id === "zynaddsubfx") || {};
  const state = (x) => x.running ? `<span class="badge ok">running</span>` : x.installed ? `<span class="badge">stopped</span>` : `<span class="badge caution">not installed</span>`;
  const toggle = (x) => x.installed ? `<button class="btn ${x.running ? "ghost" : "primary"} small" data-eng-toggle="${x.id}">${x.running ? "Stop" : "Start"}</button>` : "";
  const sf = (e.soundfonts || []).map((f) => `<option value="${esc(f.path)}" ${f.path === fs.sound ? "selected" : ""}>${esc(f.name)} (${esc(f.license)})</option>`).join("");
  const banks = [...new Set((e.zyn_instruments || []).map((i) => i.bank))];
  const curBank = S.zynBank || ((e.zyn_instruments || []).find((i) => i.path === zy.sound) || {}).bank || banks[0] || "";
  const insts = (e.zyn_instruments || []).filter((i) => i.bank === curBank).map((i) => `<option value="${esc(i.path)}" ${i.path === zy.sound ? "selected" : ""}>${esc(i.name)}</option>`).join("");
  const gm = (e.gm_programs || []).map((n, i) => `<option value="${i}">${i + 1}. ${esc(n)}</option>`).join("");
  return `<div class="card">
    <div class="card-head"><h3>Engines</h3><span class="muted small">Sound engines beside the built-in synth; their audio goes through the master level and limiter</span></div>
    <div class="engs">
      <div class="eng"><div class="row"><b>FluidSynth</b> ${state(fs)}<div class="spacer"></div>${toggle(fs)}</div>
        <div class="muted small">General MIDI: 128 instruments, drums on channel 10 · ${esc(fs.license || "")}</div>
        <label class="field"><span>SoundFont</span><select class="input" id="eng-sf2">${sf}</select></label>
        <div class="row wrap" style="gap:8px;align-items:flex-end">
          <label class="field" style="flex:0 0 90px"><span>Channel</span><select class="input" id="eng-ch">${Array.from({ length: 16 }, (_, i) => `<option value="${i + 1}">${i + 1}${i === 9 ? " (drums)" : ""}</option>`).join("")}</select></label>
          <label class="field" style="flex:1 1 200px"><span>Instrument</span><select class="input" id="eng-prog">${gm}</select></label>
          <button class="btn ghost" id="eng-prog-send" ${fs.running ? "" : "disabled"}>Set</button>
        </div>
        <button class="btn primary" data-eng-scene="fluidsynth" ${fs.installed ? "" : "disabled"}>Play the General MIDI scene</button>
      </div>
      <div class="eng"><div class="row"><b>ZynAddSubFX</b> ${state(zy)}<div class="spacer"></div>${toggle(zy)}</div>
        <div class="muted small">Additive, subtractive and pad synthesis, ${(e.zyn_instruments || []).length} instruments in ${banks.length} banks · ${esc(zy.license || "")}</div>
        <div class="row wrap" style="gap:8px">
          <label class="field" style="flex:1 1 140px"><span>Bank</span><select class="input" id="eng-zbank">${banks.map((b) => `<option ${b === curBank ? "selected" : ""}>${esc(b)}</option>`).join("")}</select></label>
          <label class="field" style="flex:2 1 200px"><span>Instrument</span><select class="input" id="eng-zinst"><option value="">Choose…</option>${insts}</select></label>
        </div>
        <button class="btn primary" data-eng-scene="zynaddsubfx" ${zy.installed ? "" : "disabled"}>Play the ZynAddSubFX scene</button>
      </div>
    </div>
  </div>`;
}

function bindEngines() {
  const refresh = () => { S.eng = null; setTimeout(() => { if (S.view === "sounds") renderSounds(); }, 1500); };
  $$("[data-eng-toggle]").forEach((b) => b.onclick = async () => {
    const x = S.eng.engines.find((e) => e.id === b.dataset.engToggle);
    try { b.disabled = true; await post(`/engines/${x.id}/${x.running ? "stop" : "start"}`); toast(`${x.name} ${x.running ? "stopped" : "starting"}`); refresh(); } catch (e) { fail(e); b.disabled = false; }
  });
  $$("[data-eng-scene]").forEach((b) => b.onclick = async () => { try { b.disabled = true; const r = await post(`/engines/${b.dataset.engScene}/scene`); toast(`Scene “${r.scene}” loaded`); refresh(); } catch (e) { fail(e); b.disabled = false; } });
  const sf = $("#eng-sf2"); if (sf) sf.onchange = async () => { try { await post("/engines/fluidsynth/sound", { file: sf.value }); toast("SoundFont set"); refresh(); } catch (e) { fail(e); } };
  const ps = $("#eng-prog-send"); if (ps) ps.onclick = async () => { try { await post("/engines/fluidsynth/program", { channel: +$("#eng-ch").value, program: +$("#eng-prog").value }); toast(`Channel ${$("#eng-ch").value}: ${$("#eng-prog").selectedOptions[0].textContent}`); } catch (e) { fail(e); } };
  const zb = $("#eng-zbank"); if (zb) zb.onchange = () => { S.zynBank = zb.value; renderSounds(); };
  const zi = $("#eng-zinst"); if (zi) zi.onchange = async () => { if (!zi.value) return; try { await post("/engines/zynaddsubfx/sound", { file: zi.value }); toast("ZynAddSubFX instrument set"); refresh(); } catch (e) { fail(e); } };
}

// ------------------------------------------------------------------ Settings: pair another device + Advanced
async function renderSettings() {
  await renderSettingsBase();
  if (S.view !== "settings" || !$("#main .page-head")) return;
  const box = document.createElement("div");
  box.id = "set-top";
  box.className = "play";
  box.innerHTML = `
    <section class="pcard"><h2>Pair another device</h2>
      <div class="muted small">A one-time code for a phone, iPad or computer: scan it or type it on the new device. Valid 5 minutes, works once.</div>
      <div id="pair-out"></div>
      <button class="btn primary big" id="pair-new" style="width:100%;margin-top:10px">Show a pairing code</button>
    </section>
    <section class="pcard" id="set-apps"><h2>Console apps</h2>
      <div class="muted small">Pages that plug into the console. Turning one off removes its page, its menu entry and its API, and stops anything it is playing.</div>
      <div id="set-apps-list" class="set-apps"></div>
    </section>
    <section class="pcard"><h2>Advanced</h2>
      <div class="adv">
        <a href="#signals"><b>Patch panel</b><span>Audio and MIDI connections between programs and devices</span></a>
        <a href="#eq"><b>Output chain</b><span>EQ, delay and trim per speaker, and speaker measurement</span></a>
        <a href="#overview"><b>System</b><span>CPU, audio engine, services, network ports, storage</span></a>
        <a href="#scenes"><b>Scenes</b><span>Save, load and duplicate whole setups</span></a>
        <a href="#midimap"><b>Scene MIDI map</b><span>Which inputs and channels play which sound slot</span></a>
        <a href="#setup"><b>Set up again</b><span>The six first-run steps</span></a>
      </div>
    </section>`;
  $("#main .page-head").insertAdjacentElement("afterend", box);
  const appsList = () => {
    const el = $("#set-apps-list"); if (!el) return;
    el.innerHTML = APPS.list.length ? APPS.list.map((a) => `<label class="set-app"><span class="grow"><b>${esc(a.name)}</b> <span class="muted small mono">${esc(a.version)}</span><br><span class="muted small">${esc(a.summary)}</span></span><span class="switch"><input type="checkbox" data-capp="${esc(a.id)}" ${a.enabled ? "checked" : ""} aria-label="${esc(a.name)} on"><span></span></span></label>`).join("") : `<div class="muted small">No console apps installed.</div>`;
    $$("[data-capp]", el).forEach((c) => c.onchange = async () => {
      try { await api("PUT", `/apps/console/${encodeURIComponent(c.dataset.capp)}`, { enabled: c.checked }); await loadConsoleApps(); appsList(); toast(c.checked ? "App on" : "App off"); } catch (e) { fail(e); c.checked = !c.checked; }
    });
  };
  appsList();
  // One request at a time; a repeated click shows the same active code (the server is
  // idempotent), "New code" replaces it, "Withdraw" cancels it (docs/enrollment.md).
  const showPairCode = async (fresh) => {
    const btn = $("#pair-new");
    if (!btn || btn.disabled) return;
    btn.disabled = true;
    try {
      const r = await post("/pair/code", fresh ? { new: true } : {});
      const svg = r.qr_svg ? r.qr_svg.replace(/<\?xml[^>]*>/, "").replace(/<!DOCTYPE[^>]*>/, "") : "";
      $("#pair-out").innerHTML = `<div class="pairbox">${svg ? `<div class="qr" aria-hidden="true">${svg}</div>` : ""}<div><div class="lbl">Code</div><div class="code mono">${esc(r.code)}</div><div class="lbl" style="margin-top:8px">Or open</div><div class="mono small brk">${esc(r.url)}</div><div class="muted small" id="pair-ttl"></div><div class="row" style="margin-top:8px"><button class="btn ghost small" id="pair-rotate">New code</button><button class="btn ghost small" id="pair-cancel">Withdraw</button></div></div></div>`;
      $("#pair-rotate").onclick = () => showPairCode(true);
      $("#pair-cancel").onclick = async () => {
        try { await api("DELETE", "/pair/code"); clearInterval(S.pairTimer); $("#pair-out").innerHTML = `<div class="muted small" style="margin-top:10px">Code withdrawn.</div>`; } catch (e) { fail(e); }
      };
      const end = Date.now() + r.ttl * 1000;
      const note = r.reused ? "Same code as before. " : "";
      clearInterval(S.pairTimer);
      const tick = () => { const el = $("#pair-ttl"); const left = Math.max(0, Math.round((end - Date.now()) / 1000)); if (!el || !left) { clearInterval(S.pairTimer); if (el) el.textContent = "Expired. Make a new one."; return; } el.textContent = `${note}Expires in ${fmtTime(left)}`; };
      tick();
      S.pairTimer = setInterval(tick, 1000);
    } catch (e) { fail(e); } finally { const b = $("#pair-new"); if (b) b.disabled = false; }
  };
  $("#pair-new").onclick = () => showPairCode(false);
}

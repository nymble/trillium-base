// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Trillium Console: Music page. Library (albums, artists, songs, playlists, recordings),
// search, album detail, now-playing bar and queue. Internet radio has its own page
// (#radio). Playback is on the unit (MPD through the DAC); this page is the remote.
// Loaded before app.js and uses its helpers
// ($, $$, esc, get, post, put, api, toast, fail, head, dialog, askText, ask, playRecording).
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

const MU = {
  tab: localStorage.getItem("tbase.music.tab") || "albums",
  lib: localStorage.getItem("tbase.music.lib") || "all",
  libs: null,          // [{id, name, ...}] for the Library pulldown
  detail: null,        // { type: "album"|"artist"|"playlist", id }
  q: "",
  st: null,            // last /music/status
  stAt: 0,             // when it arrived (for the moving seek bar)
  queueOpen: false,
  sourcesOpen: false,
  poll: 0,
  seeking: false,
  volBusy: 0,
  data: {},
};
const MU_ICON = {
  prev: '<path d="M6 5v14"/><path d="M19 5 9 12l10 7z" fill="currentColor"/>',
  next: '<path d="M18 5v14"/><path d="m5 5 10 7-10 7z" fill="currentColor"/>',
  play: '<path d="m7 4 13 8-13 8z" fill="currentColor"/>',
  pause: '<rect x="6" y="4.5" width="4" height="15" rx="1" fill="currentColor"/><rect x="14" y="4.5" width="4" height="15" rx="1" fill="currentColor"/>',
  shuffle: '<path d="M3 7h3.5c2.5 0 3.9 1.3 5.5 5s3 5 5.5 5H21"/><path d="M3 17h3.5c1.4 0 2.4-.4 3.3-1.3"/><path d="M14.2 8.3C15 7.4 16 7 17.5 7H21"/><path d="m18 4 3 3-3 3"/><path d="m18 14 3 3-3 3"/>',
  repeat: '<path d="M17 2.5 20.5 6 17 9.5"/><path d="M3.5 11.5V10a4 4 0 0 1 4-4h13"/><path d="M7 21.5 3.5 18 7 14.5"/><path d="M20.5 12.5V14a4 4 0 0 1-4 4h-13"/>',
  queue: '<path d="M4 6h12M4 12h12M4 18h8"/><path d="m16 15 5 3-5 3z" fill="currentColor"/>',
  speaker: '<rect x="5" y="2.5" width="14" height="19" rx="2.5"/><circle cx="12" cy="14.5" r="3.5"/><circle cx="12" cy="7" r="1.2" fill="currentColor"/>',
  trash: '<path d="M4 7h16"/><path d="M9.5 7V4.5h5V7"/><path d="M6.5 7l1 13h9l1-13"/><path d="M10 11v6M14 11v6"/>',
  phones: '<path d="M4 15v-3a8 8 0 0 1 16 0v3"/><rect x="3.5" y="14" width="4" height="6.5" rx="1.5"/><rect x="16.5" y="14" width="4" height="6.5" rx="1.5"/>',
  vol: '<path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" fill="currentColor"/><path d="M15.5 9a4 4 0 0 1 0 6"/><path d="M18 6.5a7.5 7.5 0 0 1 0 11"/>',
};
const muIcon = (n) => `<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${MU_ICON[n]}</svg>`;
const MU_TABS = [["albums", "Albums"], ["artists", "Artists"], ["songs", "Songs"], ["playlists", "Playlists"], ["recordings", "Recordings"]];

const muLibFilter = () => MU.lib || localStorage.getItem("tbase.music.lib") || "all";
const muSrcQs = () => {
  const f = muLibFilter();
  return f && f !== "all" ? `source=${encodeURIComponent(f)}` : "";
};
const muLibOptions = () => {
  const f = muLibFilter();
  const opt = (id, label) => `<option value="${esc(id)}"${f === id ? " selected" : ""}>${esc(label)}</option>`;
  return opt("all", "All libraries") + (MU.libs || []).map((s) => opt(s.id, s.display_name || s.name || s.id)).join("");
};
async function muLoadLibs() {
  try {
    const lib = await get("/music/libraries");
    MU.libs = (lib.libraries || []).filter((s) => s.kind === "library" || s.kind === "smb" || s.kind === "folder" || s.kind === "usb" || s.library_id);
  } catch (e) {
    MU.libs = MU.libs || [];
  }
  const sel = $("#mu-lib-sel");
  if (sel) {
    const keep = sel.value;
    sel.innerHTML = muLibOptions();
    if (keep && $$("option", sel).some((o) => o.value === keep)) sel.value = keep;
  }
  return MU.libs;
}
function muSetLib(id) {
  MU.lib = id || "all";
  localStorage.setItem("tbase.music.lib", MU.lib);
  MU.data = {};
  const sel = $("#mu-lib-sel");
  if (sel && sel.value !== MU.lib) sel.value = MU.lib;
  if (MU.detail && (MU.detail.type === "album" || MU.detail.type === "artist")) MU.detail = null;
  muTabsSync();
  muBody();
}
// Views that show the shared now-playing bar (#mu-bar).
const MU_BAR_VIEWS = ["music", "listen"];
function muOutCurrent() {
  return (MU.st && MU.st.outputs) ? muOutLabel(MU.st.outputs) : "This unit";
}
function muUpdateHead() {
  $$("[data-outchip] .mu-out-l").forEach((l) => { l.textContent = muOutCurrent(); });
  $$("[data-outchip]").forEach((b) => b.setAttribute("aria-label", `Speakers: ${muOutCurrent()}`));
}

// ------------------------------------------------------------------ shared speaker control
// One control for every player (Music, Radio, Spoken, Listen): it shows where sound plays and
// opens the one speaker picker. The chosen speakers and each speaker's own level are kept on
// the unit and are the same for every player; nothing but the user changes them.
function outChip(id) {
  return `<button type="button" class="mu-out" id="${id}" data-outchip title="Choose speakers" aria-label="Speakers: ${esc(muOutCurrent())}">${muIcon("speaker")}<span class="mu-out-l">${esc(muOutCurrent())}</span></button>`;
}
function outChipBind(root) {
  $$("[data-outchip]", root || document).forEach((b) => { b.onclick = () => muOutputs(); });
  // A page opened before Music has no output state yet: read it once.
  if (!(MU.st && MU.st.outputs)) get("/music/outputs").then((o) => { MU.st = MU.st || {}; MU.st.outputs = o; muUpdateHead(); }).catch(() => {});
}

const muTime = (s) => {
  s = Math.max(0, Math.floor(s || 0));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${x}` : `${m}:${x}`;
};
const muTotal = (s) => { const m = Math.round((s || 0) / 60); return m >= 60 ? `${Math.floor(m / 60)} hr ${m % 60} min` : `${m} min`; };
const muInitials = (t) => esc(String(t || "?").replace(/^the /i, "").split(/\s+/).slice(0, 2).map((w) => w[0] || "").join("").toUpperCase() || "♪");

// ------------------------------------------------------------------ cover art
// Ordinary <img> tags, authenticated by the tbase_token cookie (set at pair/boot).
// Safari can cache these; the old Authorization+blob path could not, and felt laggy on Wi-Fi.
function muArt(key, title, cls = "") {
  const size = (cls || "").includes("lg") ? 600 : 300;
  const img = key ? `<img alt="" decoding="async" loading="lazy" src="/api/v1/music/art/${encodeURIComponent(key)}?size=${size}">` : "";
  return `<div class="mu-art ${cls}" ${key ? `data-art="${esc(key)}"` : ""} aria-hidden="true"><span>${muInitials(title)}</span>${img}</div>`;
}
function muBindArtImg(img) {
  if (!img) return;
  const el = img.closest(".mu-art");
  if (!el || el.classList.contains("has-img") || img.dataset.bound) return;
  img.dataset.bound = "1";
  const done = () => {
    el.classList.add("has-img");
    const settle = () => el.classList.add("settled");
    img.addEventListener("transitionend", settle, { once: true });
    setTimeout(settle, 220);
  };
  if (img.complete && img.naturalWidth) done();
  else img.addEventListener("load", done, { once: true });
}
function muHydrateArt(root) {
  if (root && root.matches && root.matches(".mu-art")) muBindArtImg(root.querySelector("img"));
  $$(".mu-art[data-art] img", root).forEach(muBindArtImg);
}

// ------------------------------------------------------------------ player actions
async function muPlay(body, msg) {
  try {
    const r = await post("/music/play", body);
    if (msg !== false) toast(msg || (r.mode === "replace" ? "Playing on this unit" : r.mode === "next" ? `Playing next (${r.queued})` : `Added to the queue (${r.queued})`));
    muPollNow();
    if (MU.queueOpen) muQueue();
  } catch (e) { fail(e); }
}
async function muCtl(action, value) {
  try { const r = await post("/music/control", { action, value }); if (r.capped) toast(`Volume is capped at ${r.volume_max}% on this unit`); MU.st && (MU.st.player = r.player, MU.stAt = performance.now()); muBar(); } catch (e) { fail(e); }
}
async function muAddToPlaylist(items) {
  let pls = [];
  try { pls = (await get("/music/playlists")).playlists; } catch (e) { return fail(e); }
  const opts = pls.map((p) => `<button class="btn ghost mu-pick" data-pl="${p.id}">${esc(p.name)} <span class="muted small">${p.count}</span></button>`).join("");
  const d = document.createElement("dialog");
  d.className = "dlg";
  d.innerHTML = `<h3>Add to playlist</h3><div class="dlg-body mu-picklist">${opts || `<p class="muted">No playlists yet.</p>`}</div>
    <div class="row" style="justify-content:space-between;margin-top:14px"><button class="btn ghost" data-x="new">New playlist…</button><button class="btn ghost" data-x="cancel">Cancel</button></div>`;
  document.body.appendChild(d);
  const close = () => { d.close(); d.remove(); };
  const add = async (id, name) => {
    close();
    try { const r = await post(`/music/playlists/${id}/items`, { items }); toast(`Added ${r.added} to ${name}`); if (MU.tab === "playlists") muBody(); } catch (e) { fail(e); }
  };
  $$("[data-pl]", d).forEach((b) => b.onclick = () => add(b.dataset.pl, b.textContent.trim()));
  $('[data-x="cancel"]', d).onclick = close;
  $('[data-x="new"]', d).onclick = async () => {
    close();
    const name = await askText("New playlist", "Name", "", "Create");
    if (!name) return;
    try { const r = await post("/music/playlists", { name }); await add(r.id, name); } catch (e) { fail(e); }
  };
  d.addEventListener("cancel", close);
  d.showModal();
}
// Small action sheet for a song or take: play next, add to queue, add to playlist.
function muMenu(ev, kind, id, title) {
  ev.stopPropagation();
  const d = document.createElement("dialog");
  d.className = "dlg mu-sheet";
  const canList = kind === "track" || kind === "take" || kind === "album";
  d.innerHTML = `<h3>${esc(title)}</h3><div class="mu-picklist">
    <button class="btn ghost" data-a="next">Play next</button>
    <button class="btn ghost" data-a="append">Add to queue</button>
    ${canList ? `<button class="btn ghost" data-a="pl">Add to playlist…</button>` : ""}
    ${kind === "take" ? `<button class="btn ghost danger" data-a="trash">${muIcon("trash")}<span>Move to Trash…</span></button>` : ""}
    <button class="btn ghost" data-a="cancel">Cancel</button></div>`;
  document.body.appendChild(d);
  const close = () => { d.close(); d.remove(); };
  $$("[data-a]", d).forEach((b) => b.onclick = () => {
    close();
    const a = b.dataset.a;
    if (a === "next" || a === "append") muPlay({ kind, id, mode: a });
    if (a === "pl") muAddToPlaylist([{ kind, id }]);
    if (a === "trash") muTrashTake(id, title);
  });
  d.addEventListener("cancel", close);
  d.showModal();
}

// ------------------------------------------------------------------ recordings trash
// A toast with one action (Undo). The app's toast has no buttons; this one sits above it.
function muActionToast(msg, label, fn) {
  let t = $("#mu-atoast");
  if (!t) { t = document.createElement("div"); t.id = "mu-atoast"; t.className = "mu-atoast"; t.setAttribute("role", "status"); document.body.appendChild(t); }
  t.innerHTML = `<span>${esc(msg)}</span><button class="btn small">${esc(label)}</button>`;
  t.classList.remove("hidden");
  clearTimeout(MU.atoast);
  const hide = () => t.classList.add("hidden");
  $("button", t).onclick = () => { hide(); fn(); };
  MU.atoast = setTimeout(hide, 9000);
}
async function muTrashTake(id, title) {
  const ok = await ask("Move this recording to the Trash?", `<b>${esc(title)}</b> moves to the Trash in its recordings folder. You can restore it from Recordings → Trash until you empty the Trash. Published music is never deleted from here.`, "Move to Trash");
  if (!ok) return;
  try {
    const r = await api("DELETE", `/music/takes/${encodeURIComponent(id)}`);
    muActionToast(`“${title}” moved to the Trash`, "Undo", () => muRestore(r.trash.id, title));
    setTimeout(muBody, 300);
  } catch (e) { fail(e); }
}
async function muRestore(tid, title) {
  try { await post(`/music/trash/${encodeURIComponent(tid)}/restore`, {}); toast(`Restored “${title}”`); setTimeout(muBody, 400); } catch (e) { fail(e); }
}
async function muTrashPanel(el) {
  let r;
  try { r = await get("/music/trash"); } catch (e) { return; }
  const box = document.createElement("details");
  box.className = "mu-trash";
  box.open = !!MU.trashOpen;
  const mb = (b) => `${(b / 1e6).toFixed(b < 1e7 ? 1 : 0)} MB`;
  box.innerHTML = `<summary>${muIcon("trash")}<span>Trash</span><span class="muted small">${r.items.length ? `${r.items.length} · ${mb(r.bytes)}` : "empty"}</span></summary>
    ${r.items.length ? `<div class="mu-list">${r.items.map((e) => `<div class="mu-row" data-tid="${esc(e.id)}">
      <div class="mu-art sm mu-glyph" aria-hidden="true"><span>●</span></div>
      <div class="grow"><div class="mu-t1">${esc(e.title)}</div><div class="mu-t2">deleted ${esc(new Date(e.deleted_unix * 1000).toLocaleString())} · ${mb(e.bytes)}</div></div>
      <button class="btn ghost small" data-restore="${esc(e.id)}">Restore</button></div>`).join("")}</div>
      <div class="row" style="justify-content:flex-end;margin-top:10px"><button class="btn ghost small danger" id="mu-trash-empty">Empty Trash…</button></div>` : `<p class="muted small">Recordings you delete wait here and can be restored.</p>`}`;
  el.appendChild(box);
  box.addEventListener("toggle", () => { MU.trashOpen = box.open; });
  $$("[data-restore]", box).forEach((b) => b.onclick = () => { const e = r.items.find((x) => x.id === b.dataset.restore); muRestore(e.id, e.title); });
  const emp = $("#mu-trash-empty", box);
  if (emp) emp.onclick = async () => {
    const v = await dialog({ title: "Empty the Trash?", body: `<p>${r.items.length} recording(s), ${mb(r.bytes)}, will be deleted for good. This cannot be undone.</p><p class="muted small">Type <b>delete</b> to confirm.</p>`, typed: "delete", ok: "Delete for good" });
    if (v === null) return;
    try { const x = await post("/music/trash/empty", { confirm: "delete" }); toast(`Deleted ${x.deleted} for good`); muBody(); } catch (e) { fail(e); }
  };
}

// ------------------------------------------------------------------ outputs
const MU_KIND = { dac: "This unit", usb: "USB", airplay: "AirPlay", bluetooth: "Bluetooth", hdmi: "HDMI", other: "Other" };
function muOutLabel(o) {
  const outs = (o && o.outputs) || [];
  const used = outs.some((x) => x.active) ? outs.filter((x) => x.active) : outs.filter((x) => x.used);
  if (!used.length) return "No output";
  const ch = (x) => (x.channels || []).length;
  if (used.length === 1) return `${used[0].label} · ${ch(used[0])} ch`;
  return used.map((x) => x.label).join(" + ");
}
async function muOutputs() {
  let o;
  try { o = await get("/music/outputs"); } catch (e) { return fail(e); }
  const d = document.createElement("dialog");
  d.className = "dlg mu-sheet mu-outs";
  const groups = {};
  o.outputs.forEach((x) => (groups[x.kind] = groups[x.kind] || []).push(x));
  const order = ["dac", "usb", "airplay", "bluetooth", "hdmi", "other"].filter((k) => groups[k]);
  const caps = (c) => c && c.playback ? `${c.playback.channels || "?"} out${c.capture ? ` / ${c.capture.channels} in` : ""} · ${Math.min(...(c.playback.rates || [0])) / 1000}–${Math.max(...(c.playback.rates || [0])) / 1000} kHz · ${c.playback.bits || "?"}-bit` : "";
  // Each output has its own level, as in the Music app's AirPlay menu: a speaker's own volume,
  // and for this unit the player volume (the DAC's PipeWire level stays at its default).
  const level = (x) => x.kind === "dac" ? { key: "music", v: Math.max(0, (MU.st && MU.st.player && MU.st.player.volume) || 0), off: !(MU.st && MU.st.player && MU.st.player.volume >= 0), t: "Player volume; the DAC level and synth master are unchanged" }
    : x.volume == null ? null : { key: "out:" + x.name, v: Math.round(x.volume * 100), off: false, t: "This speaker's own volume" };
  const slider = (x) => { const l = level(x); return l ? `<div class="mu-out-vol" title="${esc(l.t)}">${muIcon("vol")}<input type="range" min="0" max="100" step="1" value="${l.v}" data-out-vol="${esc(x.name)}" data-pct="1" aria-label="${esc(x.label)} volume" ${l.off ? "disabled" : ""}><span class="sv mono small">${l.v}%</span></div>` : ""; };
  // AirPlay session state (raop.rs): a badge, the stereo pair role, and Reconnect when stalled.
  const SES = { streaming: "Streaming", connecting: "Connecting", idle: "Idle", stalled: "Stalled", error: "Error" };
  const ROLE = { "pair-leader": "Stereo pair · leader", "pair-follower": "Stereo pair · follower" };
  const ses = (x) => {
    const s = x.session;
    if (!s || !s.state) return "";
    const tip = [s.reason, s.ip ? "AirPlay " + s.ip : "", s.role === "pair-follower" && s.pair_leader ? "Play to " + s.pair_leader + " (pair leader) for both speakers" : ""].filter(Boolean).join("\n");
    return ' <span class="mu-ses mu-ses-' + esc(s.state) + '" title="' + esc(tip) + '">' + (SES[s.state] || esc(s.state)) + '</span>' + (ROLE[s.role] ? ' <span class="mu-ses mu-ses-role" title="Apple stereo pair ' + esc(s.pair_name || "") + '">' + ROLE[s.role] + '</span>' : "");
  };
  const recon = (x) => x.kind === "airplay" && x.session && (x.session.state === "stalled" || x.session.state === "error" || x.used) ? '<button class="btn ghost small mu-recon" data-recon="' + esc(x.name) + '" title="Reopen this speaker\'s AirPlay session (volume unchanged)">Reconnect</button>' : "";
  const row = (x) => `<div class="mu-out-item"><label class="mu-out-row">
      <input type="checkbox" value="${esc(x.name)}" data-kind="${esc(x.kind)}" ${x.used ? "checked" : ""}>
      <span class="grow"><span class="mu-t1">${esc(x.label)}${x.kind === "dac" ? ' <span class="muted small">(default)</span>' : ""}${ses(x)}</span>
      <span class="mu-t2">${esc([(x.channels || []).join(" "), caps(x.caps), x.latency ? `delay ${x.latency}` : "", x.active ? "playing now" : "", x.session && x.session.state === "stalled" ? x.session.reason : ""].filter(Boolean).join(" · "))}</span></span></label>${recon(x)}${slider(x)}</div>`;
  const airplay = groups.airplay ? "" : `<div class="mu-out-hint"><div class="muted small">AirPlay speakers appear here when the AirPlay sender is on (about 2 s delay; for listening, not playing live).</div><button class="btn ghost small" id="mu-ap-on">Find AirPlay speakers</button></div>`;
  const un = (o.unclaimed_cards || []).map((c) => `<div class="mu-out-warn">Sound card ${c.card} (${esc(c.name)}) is attached but PipeWire has not set it up yet. Replug it, or <button class="btn ghost small" data-restart-audio>Restart audio devices</button></div>`).join("");
  const miss = (o.missing || []).length ? `<div class="mu-out-warn">Chosen but not connected: ${o.missing.map(esc).join(", ")}. Playing on ${esc(muOutLabel(o))} meanwhile.</div>` : "";
  d.innerHTML = `<h3>Speakers</h3><div class="dlg-body">
    ${order.map((k) => `<div class="mu-out-group"><div class="mu-out-h muted small">${MU_KIND[k]}</div>${groups[k].map(row).join("")}</div>`).join("")}
    ${airplay}${un}${miss}
    <details class="mu-pw"><summary class="muted small">PipeWire &amp; AirPlay sessions</summary><div class="mu-pw-body muted small">Loading…</div></details>
    <p class="muted small">Music, Radio, Spoken and Listen all play on the speakers ticked here, each at its own level. Levels are yours: the unit reads each speaker's level and leaves it as it is. Switching players, changing speed, a restart or a speaker dropping off the network never changes them. The synth always plays on the DAC; the DAC level and synth master are unchanged.</p></div>
    <div class="row" style="justify-content:space-between;margin-top:14px"><button class="btn ghost" data-x="dac">DAC only</button><span><button class="btn ghost" data-x="cancel">Cancel</button> <button class="btn primary" data-x="ok">Play here</button></span></div>`;
  document.body.appendChild(d);
  const close = () => { d.close(); d.remove(); };
  const send = async (names) => {
    try { const r = await api("PUT", "/music/outputs", { outputs: names }); close(); MU.st = MU.st || {}; MU.st.outputs = r; muBar(); toast(`Playing on ${muOutLabel(r)}`); } catch (e) { fail(e); }
  };
  $('[data-x="ok"]', d).onclick = () => { const v = $$("input[type=checkbox]", d).filter((c) => c.checked).map((c) => c.value); if (!v.length) return toast("Pick at least one output", true); send(v); };
  $('[data-x="dac"]', d).onclick = () => send([]);
  $('[data-x="cancel"]', d).onclick = close;
  // Checking an AirPlay (or Bluetooth) speaker unchecks the DAC so the stream moves there;
  // tick This unit again if you want both. The dialog stays open if the move fails.
  $$("input[type=checkbox]", d).forEach((c) => {
    c.addEventListener("change", () => {
      if (!c.checked) return;
      if (c.getAttribute("data-kind") !== "airplay" && c.getAttribute("data-kind") !== "bluetooth") return;
      $$("input[type=checkbox]", d).forEach((o) => { if (o.getAttribute("data-kind") === "dac") o.checked = false; });
    });
  });
  $$("[data-recon]", d).forEach((b) => {
    b.onclick = async (ev) => {
      ev.preventDefault();
      b.disabled = true;
      try { const r = await post("/music/outputs/reconnect", { name: b.dataset.recon }); toast(r.streaming ? "AirPlay session reopened" : (r.note || "Reconnect sent")); }
      catch (e) { fail(e); }
      finally { b.disabled = false; }
    };
  });
  const pw = $(".mu-pw", d);
  if (pw) pw.addEventListener("toggle", () => { if (pw.open) muPwPanel($(".mu-pw-body", d)); });
  const ap = $("#mu-ap-on", d);
  if (ap) ap.onclick = async () => {
    if (!(await ask("Turn on the AirPlay sender?", "The unit looks for AirPlay speakers on this network and lists them here. Nothing plays on them until you pick one.", "Turn on"))) return;
    try { await post("/services/airplay-tx", { on: true }); toast("Looking for AirPlay speakers…"); close(); setTimeout(muOutputs, 5000); } catch (e) { fail(e); }
  };
  // Level sliders use the shared slider behaviour (local while dragging, 50 ms sends, one in flight).
  $$("input[data-out-vol]", d).forEach((el) => {
    const x = o.outputs.find((y) => y.name === el.dataset.outVol);
    if (!x) return;
    if (x.kind === "dac") return bindMusicCtl(el);
    bindCtl(el, "out:" + x.name, (v) => api("PUT", "/music/outputs/volume", { name: x.name, volume: v / 100 }), (v, e) => { const sv = e.parentElement.querySelector(".sv"); if (sv) sv.textContent = v + "%"; });
  });
  muScope(d, o, close);
  d.addEventListener("cancel", close);
  d.showModal();
}

// PipeWire nodes, AirPlay sessions and audio services (GET /audio/pipewire), read on open.
async function muPwPanel(el) {
  let v;
  try { v = await get("/audio/pipewire"); } catch (e) { el.textContent = "Could not read PipeWire: " + (e.message || e); return; }
  const ST = { R: "running", I: "idle", S: "suspended", C: "creating", E: "error" };
  const ses = (v.sessions || []).map((s) => `<tr><td>${esc(s.host)}</td><td><span class="mu-ses mu-ses-${esc(s.state)}">${esc(s.state)}</span></td><td class="mono">${esc(s.ip)}</td><td>${s.rtsp ? "RTSP" : "no RTSP"} · ${s.udp_sockets} UDP</td><td class="mono">${s.errors == null ? "" : s.errors}</td><td>${esc(s.role === "solo" ? "" : s.role)}</td><td>${esc(s.reason || "")}${s.recovery && s.recovery.stalls ? ` <span class="muted">(${s.recovery.stalls} stall${s.recovery.stalls > 1 ? "s" : ""}${s.recovery.auto_paused ? ", auto reconnect paused" : ""})</span>` : ""}</td></tr>`).join("");
  const nodes = (v.nodes || []).filter((n) => n.state === "R" || n.errors).map((n) => `<tr><td class="mono">${n.id}</td><td>${esc(n.name)}</td><td>${ST[n.state] || esc(n.state)}</td><td class="mono">${n.rate ? n.rate / 1000 + " kHz" : ""}</td><td class="mono">${n.quantum || ""}</td><td class="mono">${n.errors}</td></tr>`).join("");
  const svc = (v.services || []).map((s) => `<span class="mu-ses ${s.state === "active" ? "mu-ses-streaming" : s.state === "failed" ? "mu-ses-stalled" : "mu-ses-idle"}" title="${esc(s.state)}">${esc(s.unit.replace(/\.service$/, ""))}</span>`).join(" ");
  el.innerHTML = `<div class="mu-pw-h">AirPlay sessions</div>${ses ? `<table class="mu-pw-t"><tr><th>Speaker</th><th>Session</th><th>Address</th><th>Sockets</th><th>Errors</th><th>Role</th><th>Note</th></tr>${ses}</table>` : "<div>No AirPlay speakers in PipeWire.</div>"}
    <div class="mu-pw-h">Active PipeWire nodes</div>${nodes ? `<table class="mu-pw-t"><tr><th>ID</th><th>Node</th><th>State</th><th>Rate</th><th>Quantum</th><th>Errors</th></tr>${nodes}</table>` : "<div>No node is running.</div>"}
    <div class="mu-pw-h">Audio services</div><div>${svc}</div>
    <div class="mu-pw-h">A session counts as stalled after ${v.stall_after_s} s of playing with no stream; it is reopened automatically at most ${v.auto_max} times per ${v.auto_window_s / 60} min, ${v.auto_cooldown_s} s apart. Volumes are never changed.</div>`;
}

// Per-player speakers (additive): the scope pills choose whether "Play here" sets every
// player's speakers or one player's own; the Fabric view shows the whole signal graph.
function muScope(d, o, close) {
  const ok = $('[data-x="ok"]', d);
  if (!ok || !o) return;
  const forAll = ok.onclick;
  const boxes = () => $$("input[type=checkbox]", d);
  const initial = boxes().map((c) => c.checked);
  const per = o.per_source || {};
  const NAMES = { music: "Music", spoken: "Spoken" };
  const bar = document.createElement("div");
  bar.className = "mu-scope";
  bar.innerHTML = '<button type="button" class="np-btn on" data-s="">All players</button><button type="button" class="np-btn" data-s="music">Music</button><button type="button" class="np-btn" data-s="spoken">Spoken</button>'
    + '<button type="button" class="np-btn hidden" data-inherit="1">Follow All players</button><a class="mu-scope-link" href="#fabric">Fabric ›</a>';
  const h = d.querySelector("h1, h2, h3");
  if (h) h.after(bar); else d.prepend(bar);
  let scope = "";
  const put = async (body, msg) => {
    try { const r = await api("PUT", "/music/outputs", body); close(); MU.st = MU.st || {}; MU.st.outputs = r; muBar(); toast(msg); } catch (e) { fail(e); }
  };
  const pick = (s) => {
    scope = s;
    $$("[data-s]", bar).forEach((b) => b.classList.toggle("on", b.dataset.s === s));
    const p = per[s];
    $("[data-inherit]", bar).classList.toggle("hidden", !(p && p.override && p.override.length));
    if (!s) boxes().forEach((c, i) => (c.checked = initial[i]));
    else { const list = (p && ((p.override && p.override.length && p.override) || p.used)) || []; boxes().forEach((c) => (c.checked = list.includes(c.value))); }
    ok.onclick = s ? () => {
      const v = boxes().filter((c) => c.checked).map((c) => c.value);
      if (!v.length) return toast("Pick at least one output", true);
      put({ source: s, outputs: v }, NAMES[s] + " plays on its own speakers");
    } : forAll;
  };
  $$("[data-s]", bar).forEach((b) => (b.onclick = () => pick(b.dataset.s)));
  $("[data-inherit]", bar).onclick = () => put({ source: scope, outputs: null }, NAMES[scope] + " follows All players");
  $(".mu-scope-link", bar).onclick = () => close();
}

// ------------------------------------------------------------------ page
async function renderMusic() {
  $("#main").innerHTML = `<div class="mu">
    ${head("Music", `<div class="mu-head-ctl">
      <label class="mu-lib-pick"><span class="sr">Library</span><select id="mu-lib-sel" aria-label="Library">${muLibOptions()}</select></label>
      ${outChip("mu-out-ind")}
    </div>`, `<div class="mu-head-r">
      <label class="mu-search"><span class="sr">Search music</span><input class="input" id="mu-q" type="search" placeholder="Search albums, artists, songs" autocomplete="off" value="${esc(MU.q)}"></label>
      <button class="btn ghost" id="mu-src-btn" aria-expanded="${MU.sourcesOpen}" aria-controls="mu-sources">Manage</button></div>`)}
    <div class="mu-tabs" role="tablist" aria-label="Music library">${MU_TABS.map(([k, l]) => `<button role="tab" data-tab="${k}" aria-selected="${!MU.q && !MU.detail && MU.tab === k}" class="${!MU.q && MU.tab === k ? "on" : ""}">${l}</button>`).join("")}</div>
    <div id="mu-sources" class="${MU.sourcesOpen ? "" : "hidden"}"></div>
    <div id="mu-body" class="mu-body"></div>
    <aside id="mu-queue" class="mu-queue ${MU.queueOpen ? "" : "hidden"}" aria-label="Play queue"></aside>
    <div id="mu-bar" class="mu-bar" role="region" aria-label="Now playing"></div>
  </div>`;
  $$(".mu-tabs [data-tab]").forEach((b) => b.onclick = () => { MU.tab = b.dataset.tab; MU.detail = null; MU.q = ""; $("#mu-q").value = ""; localStorage.setItem("tbase.music.tab", MU.tab); muTabsSync(); muBody(); });
  $("#mu-q").addEventListener("input", (e) => debounce("mu-q", () => { MU.q = e.target.value.trim(); MU.detail = null; muTabsSync(); muBody(); }, 220));
  $("#mu-src-btn").onclick = () => { MU.sourcesOpen = !MU.sourcesOpen; $("#mu-src-btn").setAttribute("aria-expanded", MU.sourcesOpen); $("#mu-sources").classList.toggle("hidden", !MU.sourcesOpen); if (MU.sourcesOpen) { MU.libs = null; muSources(); muLoadLibs(); } };
  $("#mu-lib-sel").onchange = (e) => muSetLib(e.target.value);
  outChipBind($("#main"));
  if (MU.sourcesOpen) muSources();
  muLoadLibs();
  muBar();
  muBody();
  if (MU.queueOpen) muQueue();
  muStartPoll();
}
function muTabsSync() {
  $$(".mu-tabs [data-tab]").forEach((b) => { const on = !MU.q && MU.tab === b.dataset.tab; b.classList.toggle("on", on); b.setAttribute("aria-selected", on && !MU.detail); });
}
async function muBody() {
  const el = $("#mu-body");
  if (!el) return;
  try {
    if (MU.q) await muSearch(el);
    else if (MU.detail && MU.detail.type === "album") await muAlbum(el, MU.detail.id);
    else if (MU.detail && MU.detail.type === "artist") await muArtist(el, MU.detail.id);
    else if (MU.detail && MU.detail.type === "playlist") await muPlaylist(el, MU.detail.id);
    else if (MU.detail && MU.detail.type === "library") await muLibrary(el, MU.detail.id);
    else if (MU.detail && MU.detail.type === "libhelp") await muLibHelp(el);
    else if (MU.detail && MU.detail.type === "compare") await muCompare(el);
    else await ({ albums: muAlbums, artists: muArtists, songs: muSongs, playlists: muPlaylists, recordings: muTakes }[MU.tab] || muAlbums)(el);
  } catch (e) { el.innerHTML = `<div class="empty-state">${esc(e.message || e)}</div>`; }
  muHydrateArt(el);
  muMarkPlaying();
}
const muOpen = (type, id) => { MU.detail = { type, id }; muTabsSync(); muBody(); $("#main").scrollTop = 0; };
const muBack = (label) => `<button class="btn ghost small mu-back" data-back>‹ ${esc(label)}</button>`;
function muBindBack(el) { $$("[data-back]", el).forEach((b) => b.onclick = () => { MU.detail = null; muTabsSync(); muBody(); }); }

function muAvail(av) {
  if (!av) return "";
  const lab = av === "local" ? "Local" : av === "remote-playable" ? "On shelf" : av === "remote-offline" ? "Offline" : av;
  const cls = av === "local" ? "ok" : av === "remote-playable" ? "on-shelf" : av === "remote-offline" ? "off" : "";
  return ` <span class="badge mu-av ${cls}" title="${esc(av)}">${lab}</span>`;
}
function muLocations(locs) {
  if (!locs || !locs.length) return "";
  return ` <span class="mu-locs">${locs.map((l) => {
    const name = typeof l === "string" ? l : (l.name || l.id);
    if (!name) return "";
    const fmt = (l && l.format) ? String(l.format) : "";
    const tip = fmt ? `${name} · ${fmt}` : name;
    return `<span class="badge" title="${esc(tip)}">${esc(name)}${fmt ? ` <span class="mu-loc-fmt">${esc(fmt)}</span>` : ""}</span>`;
  }).join(" ")}</span>`;
}
function muMatchBadge(a) {
  if (!a || a.match_kind !== "title") return "";
  return ` <span class="badge" title="These copies were matched by album artist and title">Matched by title</span>`;
}
function muEditionLabel(e) {
  if (!e) return "";
  return [e.year || "", e.edition || "", e.format || ""].filter(Boolean).join(" · ");
}
function muEditionBadges(a) {
  const eds = (a && a.editions) || [];
  if (eds.length > 1) {
    return eds.map((e) => {
      const lab = muEditionLabel(e) || "Edition";
      return ` <span class="badge" title="${esc(lab)}">${esc(lab)}</span>`;
    }).join("");
  }
  if (a && a.edition) return ` <span class="muted small">${esc(a.edition)}</span>`;
  if (eds.length === 1) {
    const lab = muEditionLabel(eds[0]);
    return lab ? ` <span class="muted small">${esc(lab)}</span>` : "";
  }
  return "";
}
// One edition (or none listed): plain grey text, no picker.
function muOneEdition(a) {
  const eds = (a && a.editions) || [];
  if (eds.length > 1) return "";
  const lab = eds.length === 1 ? (muEditionLabel(eds[0]) || a.edition || "") : (a.edition || "");
  return lab ? ` <span class="muted small">${esc(lab)}</span>` : "";
}
// The album's MusicBrainz release page, in a new tab.
function muMbLink(mbid) {
  if (!webLinksOn()) return "";
  if (!mbid || !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(mbid)) return "";
  return ` <a class="badge mu-mb" href="https://musicbrainz.org/release/${encodeURIComponent(mbid.toLowerCase())}" target="_blank" rel="noopener noreferrer" title="Open MusicBrainz release ${esc(mbid)} in a new tab">MusicBrainz ↗</a>`;
}
function muAlbumTile(a) {
  return `<div class="mu-tile" data-album="${a.id}" tabindex="0" role="button" aria-label="${esc(a.title)} by ${esc(a.artist)}">
    <div class="mu-cover">${muArt(a.art, a.title)}<button class="mu-tile-play" data-play-album="${a.id}" aria-label="Play ${esc(a.title)}" title="Play">${muIcon("play")}</button></div>
    <div class="mu-t1">${esc(a.title)}${muEditionBadges(a)}</div><div class="mu-t2">${esc(a.artist)}${a.year ? ` · ${a.year}` : ""}${muAvail(a.availability)}${muMatchBadge(a)}${muLocations(a.locations)}</div></div>`;
}
function muBindTiles(el) {
  $$("[data-album]", el).forEach((t) => {
    t.onclick = () => muOpen("album", t.dataset.album);
    t.onkeydown = (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); t.click(); } };
  });
  $$("[data-play-album]", el).forEach((b) => b.onclick = (e) => { e.stopPropagation(); muPlay({ kind: "album", id: b.dataset.playAlbum }); });
}

function muFillGrid(grid, albums) {
  const CHUNK = 40;
  let i = 0;
  const paint = () => {
    if (!grid.isConnected) return;
    const end = Math.min(i + CHUNK, albums.length);
    grid.insertAdjacentHTML("beforeend", albums.slice(i, end).map(muAlbumTile).join(""));
    i = end;
    muBindTiles(grid);
    muHydrateArt(grid);
    if (i < albums.length) requestAnimationFrame(paint);
  };
  paint();
}

const MU_PAGE = 80;
let muMoreObs = null;

async function muAlbums(el) {
  const sort = localStorage.getItem("tbase.music.sort") || "artist";
  const src = muSrcQs();
  const key = `${muLibFilter()}|${sort}`;
  const paint = (st, append) => {
    const scan = MU.st && MU.st.scan;
    const n = st.total != null ? st.total : (st.albums || []).length;
    if (!append) {
      el.innerHTML = `<div class="mu-bar-top"><div class="seg" id="mu-sort">${[["artist", "Artist"], ["title", "Title"], ["year", "Year"], ["added", "Recently added"]].map(([k, l]) => `<button data-s="${k}" class="${sort === k ? "on" : ""}">${l}</button>`).join("")}</div><span class="muted small">${n} albums</span></div>
      ${n ? `<div class="mu-grid" id="mu-grid"></div><div id="mu-more" class="mu-more" hidden></div>` : `<div class="empty-state">${scan && scan.running ? "Scanning the library…" : "No albums yet. Use Manage to add a folder or a share, then scan."}</div>`}`;
      $$("#mu-sort [data-s]", el).forEach((b) => b.onclick = () => { localStorage.setItem("tbase.music.sort", b.dataset.s); MU.data.albums = null; muBody(); });
    }
    const grid = $("#mu-grid", el);
    if (grid) {
      const have = grid.querySelectorAll(".mu-tile").length;
      const batch = (st.albums || []).slice(have);
      if (batch.length) muFillGrid(grid, batch);
    }
    muWatchMore(el, st);
  };
  const cached = MU.data.albums && MU.data.albums.key === key ? MU.data.albums : null;
  if (cached && cached.albums) {
    paint(cached, false);
    if (cached.complete) return;
  }
  if (cached && cached.albums && cached.albums.length) return; // more loads via sentinel
  const r = await get(`/music/albums?sort=${sort}&limit=${MU_PAGE}&offset=0${src ? `&${src}` : ""}`);
  if (MU.tab !== "albums" || MU.detail || MU.q) return;
  const albums = r.albums || [];
  const total = r.total != null ? r.total : albums.length;
  MU.data.albums = { key, albums, total, complete: albums.length >= total };
  paint(MU.data.albums, false);
}

async function muLoadMoreAlbums() {
  const st = MU.data.albums;
  if (!st || st.loading || st.complete || MU.tab !== "albums" || MU.detail || MU.q) return;
  st.loading = true;
  const sort = localStorage.getItem("tbase.music.sort") || "artist";
  const src = muSrcQs();
  try {
    const r = await get(`/music/albums?sort=${sort}&limit=${MU_PAGE}&offset=${st.albums.length}${src ? `&${src}` : ""}`);
    if (MU.data.albums !== st) return;
    const more = r.albums || [];
    st.albums = st.albums.concat(more);
    st.total = r.total != null ? r.total : st.total;
    st.complete = st.albums.length >= (st.total || 0) || more.length < MU_PAGE;
    const el = $("#view-music") || $("#main");
    const grid = $("#mu-grid", el) || $("#mu-grid");
    if (grid && more.length) muFillGrid(grid, more);
    const root = grid && grid.parentElement;
    if (root) muWatchMore(root, st);
  } catch (e) { /* keep what is on screen */ }
  st.loading = false;
}

function muWatchMore(el, st) {
  const sen = $("#mu-more", el) || $("#mu-more");
  if (!sen) return;
  if (st.complete) { sen.hidden = true; if (muMoreObs) muMoreObs.unobserve(sen); return; }
  sen.hidden = false;
  if (muMoreObs) muMoreObs.disconnect();
  muMoreObs = new IntersectionObserver((ents) => {
    if (ents.some((e) => e.isIntersecting)) muLoadMoreAlbums();
  }, { root: $("#main"), rootMargin: "800px" });
  muMoreObs.observe(sen);
}

function muTrackRows(tracks, opts = {}) {
  return tracks.map((t, i) => `<div class="mu-row" data-i="${i}" data-track="${t.id}" tabindex="0" role="button" aria-label="Play ${esc(t.title)}">
      ${opts.art ? muArt(t.art, t.album, "sm") : `<span class="mu-no">${t.no || i + 1}</span>`}
      <div class="grow"><div class="mu-t1">${esc(t.title)}</div>${opts.artist || opts.art || (opts.albumArtist && t.artist !== opts.albumArtist) ? `<div class="mu-t2">${esc(t.artist)}${opts.art ? ` · ${esc(t.album)}` : ""}</div>` : ""}</div>
      ${muAvail(t.availability)}<span class="mu-dur mono">${muTime(t.duration)}</span>
      <button class="btn ghost mu-more" data-more="${t.id}" aria-label="More for ${esc(t.title)}" title="Play next, add to queue or playlist">⋯</button>
    </div>`).join("");
}
function muBindTrackRows(el, tracks, playBody) {
  $$(".mu-row[data-track]", el).forEach((row) => {
    row.onclick = () => muPlay(playBody(+row.dataset.i), false);
    row.onkeydown = (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); row.click(); } };
  });
  $$("[data-more]", el).forEach((b) => { const t = tracks.find((x) => String(x.id) === b.dataset.more); b.onclick = (e) => muMenu(e, "track", t.id, t.title); });
}

async function muAlbum(el, id) {
  const r = await get(`/music/albums/${id}`);
  const a = r.album;
  el.innerHTML = `${muBack(MU.tab === "artists" ? "Artists" : MU.q ? "Search" : "Albums")}
    <div class="mu-hero">${muArt(a.art, a.title, "lg")}
      <div class="mu-hero-txt"><h2>${esc(a.title)}</h2>
        <button class="mu-link" data-artist="${a.artist_id}">${esc(a.artist)}</button>
        <div class="muted small">${[a.genre, a.year || "", `${a.tracks} songs, ${muTotal(a.duration)}`].filter(Boolean).map(esc).join(" · ")}</div>
        <div>${a.format ? `<span class="badge" title="As stored; PipeWire plays at 48 kHz">${esc(a.format)}</span>` : ""}${muOneEdition(a)}${muMbLink(a.mbid)}${muAvail(a.availability)}${muMatchBadge(a)}${muLocations(a.locations)}</div>
        ${(a.editions && a.editions.length > 1) ? `<div class="mu-editions"><span class="muted small">Edition:</span> ${a.editions.map((e) => {
          const lab = muEditionLabel(e) || "Edition";
          const selected = (r.tracks && r.tracks[0] && r.tracks[0].album_id) || id;
          const on = String(e.id) === String(selected);
          return `<button class="btn ghost${on ? " on" : ""}" data-edition="${e.id}" title="Edition: ${esc(lab)}" aria-pressed="${on}">${esc(lab)}</button>`;
        }).join("")}</div>` : ""}
        <div class="mu-actions"><button class="btn primary" id="mu-a-play">${muIcon("play")}<span>Play</span></button><button class="btn ghost" id="mu-a-shuf">Shuffle</button><button class="btn ghost" id="mu-a-next">Play next</button><button class="btn ghost" id="mu-a-q">Add to queue</button><button class="btn ghost" id="mu-a-pl">Add to playlist</button>${a.availability && a.availability !== "local" ? `<button class="btn ghost" id="mu-a-copy">Copy to this unit</button>` : ""}${a.match_kind === "title" ? `<button class="btn ghost" id="mu-a-unmerge">Unmerge</button>` : ""}<button class="btn ghost" id="mu-a-pin">Pin</button><button class="btn ghost" id="mu-a-unpin">Unpin</button><button class="btn ghost" id="mu-a-verify">Verify</button>${a.availability === "local" || a.availability === "cached" ? `<button class="btn ghost" id="mu-a-uncache">Remove local copy</button>` : ""}</div>
      </div></div>
    <div class="mu-list">${muTrackRows(r.tracks, { albumArtist: a.artist })}</div>`;
  muBindBack(el);
  $("[data-artist]", el).onclick = () => muOpen("artist", a.artist_id);
  $$("[data-edition]", el).forEach((b) => b.onclick = () => muOpen("album", b.dataset.edition));
  const playId = (r.tracks && r.tracks[0] && r.tracks[0].album_id) || a.id;
  $("#mu-a-play").onclick = () => muPlay({ kind: "album", id: playId }, false);
  $("#mu-a-shuf").onclick = () => muPlay({ kind: "album", id: playId, shuffle: true }, "Shuffling");
  $("#mu-a-next").onclick = () => muPlay({ kind: "album", id: playId, mode: "next" });
  $("#mu-a-q").onclick = () => muPlay({ kind: "album", id: playId, mode: "append" });
  $("#mu-a-pl").onclick = () => muAddToPlaylist([{ kind: "album", id: playId }]);
  const copyBtn = $("#mu-a-copy", el);
  if (copyBtn) copyBtn.onclick = async () => { try { const c = await post(`/music/albums/${a.id}/copy`, {}); toast(c.copied ? `Copied ${c.copied} ${c.copied === 1 ? "file" : "files"}` : (c.errors && c.errors[0]) || "Already local"); } catch (e) { fail(e); } };
  $("#mu-a-pin", el).onclick = async () => { try { await post(`/music/albums/${a.id}/pin`, {}); toast("Pinned (won’t be evicted)"); } catch (e) { fail(e); } };
  const unpin = $("#mu-a-unpin", el);
  if (unpin) unpin.onclick = async () => { try { await api("DELETE", `/music/albums/${a.id}/pin`); toast("Unpinned (may be evicted when space is needed)"); } catch (e) { fail(e); } };
  const ver = $("#mu-a-verify", el);
  if (ver) ver.onclick = async () => {
    ver.disabled = true; const was = ver.textContent; ver.textContent = "Verifying…";
    try {
      const v = await post(`/music/albums/${a.id}/verify`, {});
      const parts = [];
      if (v.ok) parts.push(`${v.ok} verified`);
      if (v.mismatch) parts.push(`${v.mismatch} did not match`);
      if (v.no_checksum) parts.push(`${v.no_checksum} with no checksum (not checked)`);
      if (v.missing) parts.push(`${v.missing} missing`);
      const msg = parts.length ? parts.join(" · ") : "No files to check";
      toast(`Verify: ${msg}`, !!(v.mismatch || v.missing));
    } catch (e) { fail(e); }
    ver.disabled = false; ver.textContent = was;
  };
  const unmerge = $("#mu-a-unmerge", el);
  if (unmerge) unmerge.onclick = async () => {
    if (!(await ask("Unmerge this album?", "Copies matched only by title will be listed separately. This is remembered on this unit and is not written to any library.", "Unmerge"))) return;
    try { await post(`/music/albums/${a.id}/unmerge`, {}); toast("Unmerging… the album list will refresh when the index is ready"); setTimeout(muBody, 800); } catch (e) { fail(e); }
  };
  const un = $("#mu-a-uncache", el);
  if (un) un.onclick = async () => { if (!(await ask("Remove the local copy?", "The copy on this unit is deleted. The library itself is not changed.", "Remove"))) return; try { const v = await post(`/music/albums/${a.id}/uncache`, {}); toast(v.removed ? `Removed ${v.removed} local ${v.removed === 1 ? "file" : "files"}` : "No local copy"); muBody(); } catch (e) { fail(e); } };
  muBindTrackRows(el, r.tracks, (i) => ({ kind: "album", id: a.id, start: i }));
}

async function muArtists(el) {
  const src = muSrcQs();
  const r = await get(`/music/artists${src ? `?${src}` : ""}`);
  if (MU.tab !== "artists" || MU.detail || MU.q) return;
  el.innerHTML = r.artists.length ? `<div class="mu-list">${r.artists.map((a) => `<div class="mu-row" data-artist="${a.id}" tabindex="0" role="button">${muArt(a.art, a.name, "sm round")}<div class="grow"><div class="mu-t1">${esc(a.name)}</div><div class="mu-t2">${a.albums} album${a.albums === 1 ? "" : "s"} · ${a.tracks} songs</div></div><span class="muted">›</span></div>`).join("")}</div>` : `<div class="empty-state">No artists yet.</div>`;
  $$("[data-artist]", el).forEach((row) => { row.onclick = () => muOpen("artist", row.dataset.artist); row.onkeydown = (e) => { if (e.key === "Enter") row.click(); }; });
}

async function muArtist(el, id) {
  const r = await get(`/music/artists/${id}`);
  const a = r.artist;
  el.innerHTML = `${muBack("Artists")}
    <div class="mu-hero">${muArt(a.art, a.name, "lg round")}<div class="mu-hero-txt"><h2>${esc(a.name)}</h2><div class="muted small">${r.albums.length} albums · ${a.tracks} songs</div>
      <div class="mu-actions"><button class="btn primary" id="mu-ar-play">${muIcon("play")}<span>Play</span></button><button class="btn ghost" id="mu-ar-shuf">Shuffle</button></div></div></div>
    <h3 class="mu-h">Albums</h3><div class="mu-grid">${r.albums.map(muAlbumTile).join("")}</div>
    ${r.tracks.length ? `<h3 class="mu-h">Appears on</h3><div class="mu-list">${muTrackRows(r.tracks, { art: true })}</div>` : ""}`;
  muBindBack(el);
  muBindTiles(el);
  $("#mu-ar-play").onclick = () => muPlay({ kind: "artist", id: a.id }, false);
  $("#mu-ar-shuf").onclick = () => muPlay({ kind: "artist", id: a.id, shuffle: true }, "Shuffling");
  muBindTrackRows(el, r.tracks, (i) => ({ kind: "tracks", ids: r.tracks.map((t) => t.id), start: i }));
}

function muSongsSig(r) {
  return `${r.total || 0}:${(r.tracks || []).map((t) => `${t.id}:${t.art || ""}`).join(",")}`;
}
async function muSongs(el) {
  const src = muSrcQs();
  const key = muLibFilter();
  const paint = (r) => {
    const sig = muSongsSig(r);
    if (el.dataset.songs === sig && el.querySelector(".mu-list, .empty-state")) { muMarkPlaying(); return; }
    el.dataset.songs = sig;
    el.innerHTML = `<div class="mu-bar-top"><button class="btn ghost" id="mu-s-shuf">Shuffle all</button><span class="muted small">${r.total} songs</span></div>
    ${r.tracks.length ? `<div class="mu-list">${muTrackRows(r.tracks, { art: true })}</div>` : `<div class="empty-state">No songs yet.</div>`}`;
    const ids = r.tracks.map((t) => t.id);
    const sh = $("#mu-s-shuf", el); if (sh) sh.onclick = () => muPlay({ kind: "tracks", ids, shuffle: true }, "Shuffling all songs");
    muBindTrackRows(el, r.tracks, (i) => ({ kind: "tracks", ids, start: i }));
    muMarkPlaying();
  };
  const cached = MU.data.songs && MU.data.songs.key === key ? MU.data.songs.r : null;
  if (cached) { paint(cached); return; }
  const r = await get(`/music/tracks?limit=5000${src ? `&${src}` : ""}`);
  if (MU.tab !== "songs" || MU.detail || MU.q) return;
  MU.data.songs = { key, r };
  paint(r);
}

async function muPlaylists(el) {
  const r = await get("/music/playlists");
  if (MU.tab !== "playlists" || MU.detail || MU.q) return;
  el.innerHTML = `<div class="mu-bar-top"><button class="btn primary" id="mu-pl-new">New playlist</button><span class="muted small">${r.playlists.length} playlists</span></div>
    ${r.playlists.length ? `<div class="mu-grid">${r.playlists.map((p) => `<div class="mu-tile" data-pl="${p.id}" tabindex="0" role="button"><div class="mu-cover">${muArt(p.art, p.name)}<button class="mu-tile-play" data-play-pl="${p.id}" aria-label="Play ${esc(p.name)}">${muIcon("play")}</button></div><div class="mu-t1">${esc(p.name)}</div><div class="mu-t2">${p.count} items${p.duration ? ` · ${muTotal(p.duration)}` : ""}</div></div>`).join("")}</div>`
      : `<div class="empty-state">No playlists yet. Make one here, or use “Add to playlist” on an album or song.</div>`}`;
  $("#mu-pl-new", el).onclick = async () => {
    const name = await askText("New playlist", "Name", "", "Create");
    if (!name) return;
    try { const p = await post("/music/playlists", { name }); muOpen("playlist", p.id); } catch (e) { fail(e); }
  };
  $$("[data-pl]", el).forEach((t) => { t.onclick = () => muOpen("playlist", t.dataset.pl); t.onkeydown = (e) => { if (e.key === "Enter") t.click(); }; });
  $$("[data-play-pl]", el).forEach((b) => b.onclick = (e) => { e.stopPropagation(); muPlay({ kind: "playlist", id: b.dataset.playPl }); });
}

async function muPlaylist(el, id) {
  const r = await get(`/music/playlists/${id}`);
  const p = r.playlist;
  el.innerHTML = `${muBack("Playlists")}
    <div class="mu-hero">${muArt(p.art, p.name, "lg")}<div class="mu-hero-txt"><h2>${esc(p.name)}</h2><div class="muted small">${p.count} items${p.duration ? ` · ${muTotal(p.duration)}` : ""}</div>
      <div class="mu-actions"><button class="btn primary" id="mu-p-play" ${p.count ? "" : "disabled"}>${muIcon("play")}<span>Play</span></button><button class="btn ghost" id="mu-p-shuf" ${p.count ? "" : "disabled"}>Shuffle</button><button class="btn ghost" id="mu-p-ren">Rename</button><button class="btn ghost" id="mu-p-del">Delete</button></div></div></div>
    <div class="mu-list">${r.items.map((it, i) => `<div class="mu-row ${it.missing ? "missing" : ""}" data-i="${i}" tabindex="0" role="button">
        ${it.kind === "track" ? muArt(it.art, it.subtitle, "sm") : `<div class="mu-art sm mu-glyph" aria-hidden="true"><span>${it.kind === "take" ? "●" : "≋"}</span></div>`}
        <div class="grow"><div class="mu-t1">${esc(it.title || it.url || "")}</div><div class="mu-t2">${it.missing ? "missing from the library" : esc(it.subtitle)}</div></div>
        <span class="mu-dur mono">${it.duration ? muTime(it.duration) : ""}</span>
        <button class="btn ghost mu-more" data-up="${i}" aria-label="Move up" ${i ? "" : "disabled"}>↑</button>
        <button class="btn ghost mu-more" data-rm="${it.pos}" aria-label="Remove ${esc(it.title)}">✕</button></div>`).join("") || `<div class="empty-state">Empty. Add albums, songs, recordings or radio with “Add to playlist”.</div>`}</div>`;
  muBindBack(el);
  $("#mu-p-play", el).onclick = () => muPlay({ kind: "playlist", id: p.id }, false);
  $("#mu-p-shuf", el).onclick = () => muPlay({ kind: "playlist", id: p.id, shuffle: true }, "Shuffling");
  $("#mu-p-ren", el).onclick = async () => { const n = await askText("Rename playlist", "Name", p.name, "Rename"); if (n) { try { await put(`/music/playlists/${p.id}`, { name: n }); muBody(); } catch (e) { fail(e); } } };
  $("#mu-p-del", el).onclick = async () => { if (await ask(`Delete “${esc(p.name)}”?`, "The songs stay in the library.", "Delete")) { try { await api("DELETE", `/music/playlists/${p.id}`); MU.detail = null; muBody(); } catch (e) { fail(e); } } };
  $$(".mu-row[data-i]", el).forEach((row) => row.onclick = (e) => { if (e.target.closest("button")) return; muPlay({ kind: "playlist", id: p.id, start: +row.dataset.i }, false); });
  $$("[data-rm]", el).forEach((b) => b.onclick = async (e) => { e.stopPropagation(); try { await api("DELETE", `/music/playlists/${p.id}/items/${b.dataset.rm}`); muBody(); } catch (er) { fail(er); } });
  $$("[data-up]", el).forEach((b) => b.onclick = async (e) => { e.stopPropagation(); const i = +b.dataset.up; try { await post(`/music/playlists/${p.id}/move`, { from: i, to: i - 1 }); muBody(); } catch (er) { fail(er); } });
}

async function muTakes(el) {
  const r = await get("/music/takes");
  if (MU.tab !== "recordings" || MU.detail || MU.q) return;
  const groups = {};
  r.takes.forEach((t) => (groups[t.session] = groups[t.session] || []).push(t));
  el.innerHTML = `<div class="mu-note muted small">Takes recorded on this unit (${esc(r.location)}). They stay separate from published music.</div><div id="mu-take-player"></div>
    ${Object.keys(groups).length ? Object.entries(groups).map(([s, ts]) => `<h3 class="mu-h">${esc(s)}</h3><div class="mu-list">${ts.map((t) => `<div class="mu-row" data-take="${esc(t.id)}" tabindex="0" role="button">
        <div class="mu-art sm mu-glyph" aria-hidden="true"><span>●</span></div>
        <div class="grow"><div class="mu-t1">${esc(t.title)}</div><div class="mu-t2">${esc([t.scene, t.source, t.sample_rate ? `${t.sample_rate / 1000} kHz` : "", t.filed ? "filed" : "on this unit"].filter(Boolean).join(" · "))}</div></div>
        ${muAvail(t.availability)}<span class="mu-dur mono">${muTime(t.duration)}</span>
        <button class="btn ghost mu-more" data-browser="${esc(t.id)}" title="Play in this browser" aria-label="Play ${esc(t.title)} in this browser">${muIcon("phones")}</button>
        <button class="btn ghost mu-more" data-tmore="${esc(t.id)}" aria-label="More for ${esc(t.title)}">⋯</button></div>`).join("")}</div>`).join("") : `<div class="empty-state">No recordings yet. Use Record to make a take.</div>`}`;
  $$("[data-take]", el).forEach((row) => row.onclick = (e) => { if (e.target.closest("button")) return; muPlay({ kind: "take", id: row.dataset.take }, false); });
  $$("[data-browser]", el).forEach((b) => b.onclick = (e) => { e.stopPropagation(); playRecording(b.dataset.browser, $("#mu-take-player")); });
  $$("[data-tmore]", el).forEach((b) => b.onclick = (e) => { const t = r.takes.find((x) => x.id === b.dataset.tmore); muMenu(e, "take", t.id, t.title); });
  muTrashPanel(el);
}

async function muSearch(el) {
  const q = MU.q;
  const r = await get(`/music/search?q=${encodeURIComponent(q)}&limit=24${muSrcQs() ? `&${muSrcQs()}` : ""}`);
  if (MU.q !== q) return;
  const n = r.albums.length + r.artists.length + r.tracks.length + r.takes.length + r.streams.length;
  el.innerHTML = !n ? `<div class="empty-state">Nothing matches “${esc(q)}”.</div>` : `
    ${r.artists.length ? `<h3 class="mu-h">Artists</h3><div class="mu-list">${r.artists.map((a) => `<div class="mu-row" data-artist="${a.id}" tabindex="0" role="button">${muArt(a.art, a.name, "sm round")}<div class="grow"><div class="mu-t1">${esc(a.name)}</div><div class="mu-t2">${a.albums} albums</div></div></div>`).join("")}</div>` : ""}
    ${r.albums.length ? `<h3 class="mu-h">Albums</h3><div class="mu-grid">${r.albums.map(muAlbumTile).join("")}</div>` : ""}
    ${r.tracks.length ? `<h3 class="mu-h">Songs</h3><div class="mu-list" id="mu-s-tracks">${muTrackRows(r.tracks, { art: true })}</div>` : ""}
    ${r.takes.length ? `<h3 class="mu-h">Recordings</h3><div class="mu-list">${r.takes.map((t) => `<div class="mu-row" data-take="${esc(t.id)}" tabindex="0" role="button"><div class="mu-art sm mu-glyph"><span>●</span></div><div class="grow"><div class="mu-t1">${esc(t.title)}</div><div class="mu-t2">${esc(t.session)} · ${esc(t.scene)}</div></div><span class="mu-dur mono">${muTime(t.duration)}</span></div>`).join("")}</div>` : ""}
    ${r.streams.length ? `<h3 class="mu-h">Radio</h3><div class="mu-list">${r.streams.map((s) => `<div class="mu-row" data-stream="${s.id}" tabindex="0" role="button"><div class="mu-art sm mu-glyph"><span>≋</span></div><div class="grow"><div class="mu-t1">${esc(s.name)}</div></div></div>`).join("")}</div>` : ""}`;
  $$("[data-artist]", el).forEach((row) => row.onclick = () => { MU.q = ""; $("#mu-q").value = ""; MU.tab = "artists"; muOpen("artist", row.dataset.artist); });
  $$("[data-album]", el).forEach((t) => { t.onclick = () => { MU.q = ""; $("#mu-q").value = ""; MU.tab = "albums"; muOpen("album", t.dataset.album); }; });
  $$("[data-play-album]", el).forEach((b) => b.onclick = (e) => { e.stopPropagation(); muPlay({ kind: "album", id: b.dataset.playAlbum }); });
  const tl = $("#mu-s-tracks", el); if (tl) muBindTrackRows(tl, r.tracks, (i) => ({ kind: "tracks", ids: r.tracks.map((t) => t.id), start: i }));
  $$("[data-take]", el).forEach((row) => row.onclick = () => muPlay({ kind: "take", id: row.dataset.take }, false));
  $$("[data-stream]", el).forEach((row) => row.onclick = () => muPlay({ kind: "stream", id: row.dataset.stream }, false));
}

// ------------------------------------------------------------------ library sources
function muScanAgo(ts) {
  if (!ts) return "—";
  const s = Math.max(0, Math.floor(Date.now() / 1000 - Number(ts)));
  if (s < 5) return "just now";
  if (s < 60) return s + "s ago";
  if (s < 3600) return Math.floor(s / 60) + "m ago";
  return Math.floor(s / 3600) + "h ago";
}
function muScanBlock(sc, forId) {
  if (!sc) return "";
  if (forId && sc.running && sc.source_id && sc.source_id !== forId) return "";
  if (!sc.running && (forId || (!sc.last && !sc.error))) return "";
  const seen = +sc.files || 0, tot = +sc.files_total || 0;
  const counts = tot ? `${seen.toLocaleString()} / ${tot.toLocaleString()} files` : `${seen.toLocaleString()} files`;
  const bits = [`<div class="mu-scan-live" data-scan-for="${esc(forId || "")}">`];
  if (sc.running) {
    bits.push(`<div class="mu-scan-line${sc.stalled ? " stalled" : ""}">`);
    bits.push(`<div><strong>${esc(sc.phase || "Scanning…")}</strong> · ${counts}`);
    if (sc.albums_found) bits.push(` · ${(+sc.albums_found).toLocaleString()} albums`);
    if (sc.rate) bits.push(` · ${esc(String(sc.rate))}/s`);
    bits.push(`</div>`);
    if (sc.folder) bits.push(`<div class="mu-t2 mu-scan-folder">${esc(sc.folder)}</div>`);
    bits.push(`<div class="mu-t2">Started ${esc(muScanAgo(sc.started))}; last progress ${esc(muScanAgo(sc.last_progress))}</div>`);
    if (sc.stalled) bits.push(`<div class="badge caution">No progress for ${esc(String(sc.stalled_for || 30))}s — may be stuck</div>`);
    if (+sc.errors) bits.push(` <button type="button" class="btn ghost small" data-scan-errs="${esc(sc.source_id || forId || "")}">${(+sc.errors).toLocaleString()} errors</button>`);
    if (sc.queued) bits.push(`<div class="mu-t2">A follow-up scan is queued after this one.</div>`);
    bits.push(`</div>`);
  } else if (sc.last && !forId) {
    const L = sc.last;
    bits.push(`<div class="mu-t2">Last scan: ${L.albums || 0} albums, ${L.tracks || 0} songs in ${Number(L.seconds || 0).toFixed(1)} s</div>`);
  } else if (sc.error && !forId) {
    bits.push(`<div class="badge caution">${esc(sc.error)}</div>`);
  }
  bits.push(`<div class="mu-scan-issues hidden"></div></div>`);
  return bits.join("");
}
function muPaintScanLive(sc) {
  $$(".mu-scan-live").forEach((el) => {
    const wrap = document.createElement("div");
    wrap.innerHTML = muScanBlock(sc, el.dataset.scanFor || "");
    const next = wrap.firstElementChild;
    if (next) el.replaceWith(next);
  });
}
async function muShowScanIssues(btn) {
  const src = btn.dataset.scanErrs || "";
  const host = btn.closest(".mu-scan-live, .mu-lib-card, .card") || btn.parentElement;
  let box = host && host.querySelector(".mu-scan-issues");
  if (!box) {
    box = document.createElement("div");
    box.className = "mu-scan-issues";
    btn.after(box);
  }
  try {
    const r = await get("/music/scan/issues" + (src ? `?source=${encodeURIComponent(src)}&limit=40` : "?limit=40"));
    const issues = r.issues || [];
    if (!issues.length) { box.innerHTML = `<div class="mu-t2">No scan issues recorded yet.</div>`; box.classList.remove("hidden"); return; }
    box.innerHTML = `<details open class="mu-scan-iss"><summary>${issues.length} issue${issues.length === 1 ? "" : "s"}</summary><ul>${issues.map((i) => `<li><strong>${esc(i.kind)}</strong> ${esc(i.detail || "")}<div class="mu-t2">${esc(i.path || "")}</div></li>`).join("")}</ul></details>`;
    box.classList.remove("hidden");
  } catch (e) { fail(e); }
}
function muBindScan(root) {
  const scope = root || document;
  const cxl = $("#mu-scan-cancel", scope) || $("#mu-scan-cancel");
  if (cxl) cxl.onclick = async () => { try { await post("/music/scan/cancel", {}); toast("Cancelling the scan"); setTimeout(muSources, 300); } catch (e) { fail(e); } };
  $$("[data-scan-errs]", scope).forEach((b) => { b.onclick = (ev) => { ev.preventDefault(); ev.stopPropagation(); muShowScanIssues(b); }; });
}

async function muSources() {
  const el = $("#mu-sources");
  if (!el) return;
  let r, lib = {};
  try { r = await get("/music/sources"); } catch (e) { el.innerHTML = `<div class="card">${esc(e.message)}</div>`; return; }
  try { lib = await get("/music/libraries"); } catch (e) { lib = { error: e.message }; }
  const sc = (MU.st && MU.st.scan) || {};
  const counts = (MU.st && MU.st.library) || {};
  const cache = lib.cache || {};
  const estGiB = (n) => (Number(n) / (1024 * 1024 * 1024)).toFixed(2);
  const budgetVal = cache.budget_bytes != null ? estGiB(cache.budget_bytes) : "";
  const libRows = (lib.libraries || []).filter((s) => (s.kind === "library" || s.kind === "smb" || s.kind === "folder" || s.kind === "usb" || s.library_id) && s.collection !== "recordings" && s.kind !== "urls");
  const otherSrc = (r.sources || []).filter((s) => s.kind === "urls" || s.collection === "recordings");
  el.innerHTML = `<div class="card mu-src"><div class="card-head"><h3>Libraries</h3><div class="spacer"></div>
      <button class="btn ghost small" id="mu-scan" ${sc.running ? "disabled" : ""}>${sc.running ? "Scanning…" : "Scan now"}</button>${sc.running ? `<button class="btn ghost small" id="mu-scan-cancel">Cancel scan</button>` : ""}
      <button class="btn small" id="mu-lib-open-add">+ Add library</button>
      <button class="btn ghost small" id="mu-lib-help">Using libraries</button>
      <button class="btn ghost small" id="mu-lib-compare">Compare</button></div>
    <div class="muted small">${counts.albums ?? "–"} albums · ${counts.tracks ?? "–"} songs · ${counts.takes ?? "–"} recordings · ${counts.streams ?? "–"} streams${sc.last && !sc.running ? ` · last scan ${Number(sc.last.seconds || 0).toFixed(1)} s` : ""}${sc.error ? ` · <span class="badge caution">${esc(sc.error)}</span>` : ""}</div>
    ${muScanBlock(sc, "")}
    <div class="muted small">A library is identified by its library.yaml id, never by a host or address. Addresses are hints only.</div>
    ${lib.error ? `<div class="badge caution">${esc(lib.error)}</div>` : ""}
    <div class="mu-lib-list">${libRows.map(muLibRow).join("") || `<div class="muted">No libraries yet. Use + Add library to add a folder, a USB drive, or an SMB share.</div>`}</div>
    ${otherSrc.length ? `<details class="mu-other-src"><summary>Other sources</summary>
      <div class="tbl-scroll"><table class="tbl"><thead><tr><th>Source</th><th>Kind</th><th>Path</th><th class="num">Files</th><th>State</th></tr></thead><tbody>
      ${otherSrc.map((s) => `<tr><td>${esc(s.name || s.id)}</td><td class="small">${esc(s.kind === "urls" ? "Radio" : "Recordings")}</td><td class="mono small">${esc(s.path || "")}</td><td class="num">${s.files == null ? "" : Number(s.files).toLocaleString()}</td><td>${s.state === "ok" ? `<span class="badge ok">ok</span>` : `<span class="badge">${esc(s.state || (s.present ? "ok" : "offline"))}</span>`}</td></tr>`).join("")}
      </tbody></table></div></details>` : ""}
    ${muJobsHtml(lib.jobs)}
    </div>

    <div class="card mu-src"><div class="card-head"><h3>Cache</h3></div>
    <div class="muted small">Initial estimate from free space: <strong>${estGiB(cache.estimate_bytes || 0)} GiB</strong>${cache.on_library_drive ? " (10% of free space on the library drive)" : " (10% of free space on this unit, capped at 2 GiB)"}. Used ${estGiB(cache.used_bytes || 0)} GiB${cache.pinned ? ` · ${cache.pinned} pinned` : ""}.</div>
    <div class="mu-cache-row"><label>Budget (GiB) <input class="input" id="mu-cache-budget" type="number" min="0" step="0.1" value="${budgetVal}"></label>
      <button class="btn small" id="mu-cache-save">Save budget</button>
      <button class="btn ghost small" id="mu-cache-evict">Free unpinned</button></div>
    ${cache.budget_set ? "" : `<div class="muted small">The estimate is shown as the starting budget until you save a value.</div>`}</div>

    <div class="card mu-src"><div class="card-head"><h3>Edits-back outbox</h3><div class="spacer"></div><button class="btn small" id="mu-outbox-new">Create proposal</button></div>
    <div class="muted small">Proposal bundles for the Librarian, written under ${esc(lib.outbox_dir || "/var/lib/trillium-base/outbox")}. This unit never writes into a library tree.</div>
    ${(lib.outbox || []).length ? `<div class="tbl-scroll"><table class="tbl"><thead><tr><th>Bundle</th><th>Reports</th><th>Playlists</th></tr></thead><tbody>
      ${lib.outbox.map((b) => `<tr><td class="mono small">${esc(b.name)}</td><td class="num">${b.reports ?? 0}</td><td class="num">${b.playlists ?? 0}</td></tr>`).join("")}
    </tbody></table></div>` : `<div class="muted small">No bundles yet.</div>`}</div>`;
  $("#mu-scan", el).onclick = async () => { try { const r = await post("/music/scan", {}); toast(r && r.queued && !r.started ? "Scan queued after the one in progress" : "Scanning the library"); setTimeout(muSources, 400); } catch (e) { fail(e); } };
  muBindScan(el);
  muBindLibPanel(el, lib);
  $("#mu-cache-save", el).onclick = async () => {
    const gib = parseFloat($("#mu-cache-budget", el).value);
    if (!(gib >= 0)) { toast("Enter a budget in GiB"); return; }
    try { await api("PUT", "/music/cache", { budget_bytes: Math.round(gib * 1024 * 1024 * 1024) }); toast("Cache budget saved"); setTimeout(muSources, 200); } catch (e) { fail(e); }
  };
  $("#mu-cache-evict", el).onclick = async () => {
    try { const ev = await post("/music/cache/evict", {}); toast(`Freed ${ev.evicted || 0} unpinned ${ev.evicted === 1 ? "copy" : "copies"}`); setTimeout(muSources, 200); } catch (e) { fail(e); }
  };
  $("#mu-outbox-new", el).onclick = async () => {
    try { const b = await post("/music/outbox", { notes: "from the console" }); toast(`Wrote proposal ${b.name || ""}`); setTimeout(muSources, 200); } catch (e) { fail(e); }
  };
}



function muWhen(ts) {
  if (!ts) return "";
  try { return new Date(Number(ts) * 1000).toLocaleString(); } catch (e) { return ""; }
}
function muBytes(n) {
  if (n == null || n === "") return "";
  const x = Number(n);
  if (!(x >= 0)) return "";
  if (x >= 1024 * 1024 * 1024) return `${(x / (1024 * 1024 * 1024)).toFixed(1)} GiB free`;
  if (x >= 1024 * 1024) return `${(x / (1024 * 1024)).toFixed(0)} MiB free`;
  return `${x} bytes free`;
}
function muLibRow(s) {
  const online = s.online ? `<span class="badge ok">${esc(s.state_label || "Online")}</span>` : `<span class="badge off">${esc(s.state_label || "Offline")}</span>`;
  const cred = s.kind === "smb" && s.credentials === false ? ` <span class="badge caution">no credentials</span>` : "";
  const last = s.last_scan ? ` · last scan ${esc(muWhen(s.last_scan))}` : "";
  const space = muBytes(s.free_bytes);
  const ident = s.library_id ? `<div class="muted small mono">${esc(s.library_id)}</div>` : "";
  return `<div class="mu-lib-card" data-lib="${esc(s.id)}">
    <div class="mu-t1">${esc(s.display_name || s.name || s.id)}</div>
    ${ident}<div class="mu-t2 muted small">${esc(s.description || "")}</div>
    <div class="mu-lib-meta">${online}${cred}
      <span class="badge">${esc(s.kind_label || s.kind)}</span>
      <span class="badge">${esc(s.role_label || s.role || "—")}</span>
      <span class="muted small">${s.albums ?? 0} albums · ${s.tracks ?? 0} tracks${last}${space ? ` · ${esc(space)}` : ""}</span>
    </div>
    ${s.error ? `<div class="badge caution">${esc(s.error)}</div>` : ""}
    ${MU.st && MU.st.scan ? muScanBlock(MU.st.scan, s.id) : ""}
    <div class="mu-lib-actions">
      <button class="btn small" data-browse="${esc(s.id)}">Browse</button>
      <div class="mu-lib-more">
        <button type="button" class="btn ghost small mu-more" data-lib-menu="${esc(s.id)}" aria-label="More actions" aria-haspopup="true">⋯</button>
        <div class="mu-menu hidden" role="menu">
          <button type="button" role="menuitem" data-rescan="${esc(s.id)}">Rescan</button>
          ${s.kind === "smb" && s.enabled === false ? `<button type="button" role="menuitem" data-reconnect="${esc(s.id)}">Reconnect</button>` : `<button type="button" role="menuitem" data-disconnect="${esc(s.id)}">Disconnect</button>`}
          <button type="button" role="menuitem" data-edit="${esc(s.id)}">Edit</button>
          <button type="button" role="menuitem" class="danger" data-remove="${esc(s.id)}">Remove</button>
        </div>
      </div>
    </div>
  </div>`;
}
function muJobsHtml(jobs) {
  const list = (jobs || []);
  if (!list.length) return `<div class="mu-jobs muted small">No file jobs running.</div>`;
  return `<div class="mu-jobs"><h3 class="mu-h">File jobs</h3>${list.map((j) => `<div class="mu-row"><div class="grow"><div class="mu-t1">${esc(j.label || j.kind)}</div><div class="mu-t2">${esc(j.state)}${j.total ? ` · ${j.done || 0}/${j.total}` : ""}${j.message ? ` · ${esc(j.message)}` : ""}</div></div>${j.state === "running" || j.state === "queued" ? `<button class="btn ghost small" data-job-cancel="${j.id}">Cancel</button>` : ""}</div>`).join("")}</div>`;
}
function muFillDiscover(el, found, usb, cached) {
  const hosts = [];
  const seen = new Set();
  const add = (d) => {
    const host = (d && (d.host || "")).replace(/\.$/, "");
    if (!host || seen.has(host.toLowerCase())) return;
    // Only network finds belong in the host picker — never a hard-wired address.
    if (d.service === "usb") return;
    seen.add(host.toLowerCase());
    const label = [d.name, host].filter(Boolean).join(" — ");
    hosts.push({ host, label });
  };
  (found || []).forEach(add);
  (cached || []).forEach(add);
  const sel = $("#mu-lib-hostpick", el);
  if (sel) {
    const cur = sel.value;
    sel.innerHTML = `<option value="">Choose a discovered host…</option>` + hosts.map((h) => `<option value="${esc(h.host)}">${esc(h.label)}</option>`).join("");
    if (cur) sel.value = cur;
  }
  const usel = $("#mu-lib-usbpick", el);
  if (usel) {
    const vols = usb || [];
    usel.innerHTML = `<option value="">Choose a USB volume…</option>` + vols.map((u) => `<option value="${esc(u.path || "")}">${esc(u.name || u.path)}</option>`).join("");
  }
  const box = $("#mu-discovered", el);
  if (box) {
    const n = (found || []).length;
    box.textContent = n ? `${n} found on the network (hints only; nothing was added). Choose a host above.` : "No hosts discovered yet. Use Look on the network, or type a hostname.";
  }
}
function muLibKindToggle(el) {
  const kindEl = $("#mu-lib-kind", el);
  if (!kindEl) return;
  const smb = kindEl.value === "smb";
  const net = $("#mu-lib-net", el); if (net) net.style.display = smb ? "" : "none";
  const fields = $("#mu-lib-smb-fields", el); if (fields) fields.style.display = smb ? "" : "none";
  const auth = $("#mu-lib-auth", el); if (auth) auth.style.display = smb ? "" : "none";
  const path = $("#mu-lib-path-row", el); if (path) path.style.display = smb ? "none" : "";
}
function muLibBody(el) {
  const kind = $("#mu-lib-kind", el).value;
  const hostpick = ($("#mu-lib-hostpick", el).value || "").trim();
  const host = ($("#mu-lib-host", el).value || "").trim() || hostpick;
  const pathpick = ($("#mu-lib-usbpick", el).value || "").trim();
  const path = ($("#mu-lib-path", el).value || "").trim() || pathpick;
  return {
    kind: kind === "usb" ? "usb" : kind,
    host,
    share: ($("#mu-lib-share", el).value || "").trim(),
    subpath: ($("#mu-lib-sub", el).value || "").trim(),
    path,
    name: ($("#mu-lib-name", el).value || "").trim(),
    username: ($("#mu-lib-user", el).value || "").trim(),
    password: ($("#mu-lib-pass", el).value || "")
  };
}
function muLibErr(e) {
  const m = (e && e.message) || String(e);
  return m.replace(/^(auth|share|host|smbver|other):/, "");
}
function muLibMsg(el, text, ok) {
  const box = $("#mu-lib-msg", el);
  if (!box) return;
  box.textContent = text || "";
  box.classList.toggle("ok", !!ok);
  box.classList.toggle("err", !ok && !!text);
}
function muLibFormHtml() {
  return `<form class="mu-lib-form" id="mu-lib-form" autocomplete="off">
      <div class="mu-wiz-step" data-step="1">
        <p class="muted small">What kind of library are you adding?</p>
        <label>Kind
          <select id="mu-lib-kind">
            <option value="smb">SMB share</option>
            <option value="folder">Local folder</option>
            <option value="usb">USB drive</option>
          </select>
        </label>
      </div>
      <div class="mu-wiz-step" data-step="2">
        <div class="mu-lib-row" id="mu-lib-net">
          <label>Host on the network
            <select id="mu-lib-hostpick"><option value="">Choose a discovered host…</option></select>
          </label>
          <label>Or type a hostname
            <input class="input" id="mu-lib-host" placeholder="fileserver.local" autocomplete="off">
          </label>
        </div>
        <div class="mu-lib-row" id="mu-lib-path-row">
          <label>Folder or USB path
            <select id="mu-lib-usbpick"><option value="">Choose a USB volume…</option></select>
          </label>
          <label>Or type a path
            <input class="input" id="mu-lib-path" placeholder="/path/to/library" autocomplete="off">
          </label>
        </div>
        <div id="mu-discovered" class="muted small"></div>
        <button class="btn ghost small" type="button" id="mu-discover">Look on the network</button>
      </div>
      <div class="mu-wiz-step" data-step="3">
        <div class="mu-lib-row" id="mu-lib-smb-fields">
          <label>Share <input class="input" id="mu-lib-share" placeholder="Media" autocomplete="off"></label>
          <label>Path on the share <input class="input" id="mu-lib-sub" placeholder="Music (optional)" autocomplete="off"></label>
        </div>
      </div>
      <div class="mu-wiz-step" data-step="4">
        <p class="muted small">Username and password are sent once over this signed-in session and stored root-only on the unit, never shown again.</p>
        <div class="mu-lib-row" id="mu-lib-auth">
          <label>Username <input class="input" id="mu-lib-user" autocomplete="username"></label>
          <label>Password <input class="input" id="mu-lib-pass" type="password" autocomplete="off" spellcheck="false"></label>
        </div>
      </div>
      <div class="mu-wiz-step" data-step="5">
        <label>Display name (optional) <input class="input" id="mu-lib-name" placeholder="Living-room music" autocomplete="off"></label>
        <div class="mu-lib-row">
          <button class="btn" type="button" id="mu-lib-test">Test connection</button>
          <button class="btn primary" type="submit" id="mu-lib-add">Add</button>
        </div>
        <div id="mu-lib-msg" class="mu-lib-msg muted small"></div>
      </div>
    </form>`;
}
function muLibWizardSteps(kind) {
  return kind === "smb" ? [1, 2, 3, 4, 5] : [1, 2, 5];
}
function muLibWizardShow(d, step) {
  const kind = ($("#mu-lib-kind", d) && $("#mu-lib-kind", d).value) || "smb";
  const steps = muLibWizardSteps(kind);
  if (!steps.includes(step)) step = steps[0];
  d.dataset.step = String(step);
  const i = steps.indexOf(step);
  $$(".mu-wiz-step", d).forEach((s) => { s.style.display = +s.dataset.step === step ? "" : "none"; });
  const back = $("#mu-wiz-back", d), next = $("#mu-wiz-next", d);
  if (back) back.disabled = i <= 0;
  if (next) next.style.display = i >= steps.length - 1 ? "none" : "";
  const prog = $("#mu-wiz-prog", d);
  if (prog) prog.textContent = `Step ${i + 1} of ${steps.length}`;
  // Keep unused field groups hidden so muLibKindToggle does not un-hide them on the wrong step.
  muLibKindToggle(d);
  if (kind !== "smb") {
    const net = $("#mu-lib-net", d); if (net) net.style.display = "none";
    const smb = $("#mu-lib-smb-fields", d); if (smb) smb.style.display = "none";
    const auth = $("#mu-lib-auth", d); if (auth) auth.style.display = "none";
    const path = $("#mu-lib-path-row", d); if (path && step === 2) path.style.display = "";
  } else {
    const path = $("#mu-lib-path-row", d); if (path) path.style.display = "none";
  }
}
function muOpenAddLibrary(lib) {
  const d = document.createElement("dialog");
  d.className = "dlg mu-lib-dlg";
  d.innerHTML = `<h3>Add a library</h3>
    <p class="muted small" id="mu-wiz-prog">Step 1 of 5</p>
    <div class="dlg-body">${muLibFormHtml()}</div>
    <div class="row" style="justify-content:flex-end;margin-top:14px">
      <button class="btn ghost" type="button" data-x="cancel">Cancel</button>
      <button class="btn ghost" type="button" id="mu-wiz-back">Back</button>
      <button class="btn" type="button" id="mu-wiz-next">Next</button>
    </div>`;
  document.body.appendChild(d);
  const close = () => { d.close(); d.remove(); };
  $('[data-x="cancel"]', d).onclick = close;
  d.addEventListener("cancel", close);
  muBindLibForm(d, lib);
  $("#mu-wiz-back", d).onclick = () => {
    const kind = $("#mu-lib-kind", d).value;
    const steps = muLibWizardSteps(kind);
    const i = Math.max(0, steps.indexOf(+d.dataset.step || 1) - 1);
    muLibWizardShow(d, steps[i]);
  };
  $("#mu-wiz-next", d).onclick = () => {
    const kind = $("#mu-lib-kind", d).value;
    const step = +d.dataset.step || 1;
    const body = muLibBody(d);
    if (kind === "smb" && step === 2 && !body.host) { toast("Choose a discovered host, or type a hostname"); return; }
    if (kind === "smb" && step === 3 && !body.share) { toast("Enter the share name"); return; }
    if (kind === "smb" && step === 4 && (!body.username || !body.password)) { toast("Username and password are required"); return; }
    if (kind !== "smb" && step === 2 && !body.path) { toast("Choose a volume, or type a folder path"); return; }
    const steps = muLibWizardSteps(kind);
    const i = steps.indexOf(step);
    muLibWizardShow(d, steps[Math.min(steps.length - 1, i + 1)]);
  };
  $("#mu-lib-kind", d).addEventListener("change", () => muLibWizardShow(d, 1));
  muLibWizardShow(d, 1);
  get("/music/discover").then((dnet) => muFillDiscover(d, dnet.found, dnet.usb, dnet.cached)).catch(() => {});
  d._onAdded = close;
  d.showModal();
  $("#mu-lib-kind", d).focus();
}
function muBindLibForm(el, lib) {
  muFillDiscover(el, lib && lib.discovered, lib && lib.usb, lib && lib.discovered);
  const kind = $("#mu-lib-kind", el);
  if (kind) kind.onchange = () => {
    const dlg = el.closest ? (el.closest("dialog") || el) : el;
    if (dlg && dlg.classList && dlg.classList.contains("mu-lib-dlg")) muLibWizardShow(dlg, 1);
    else muLibKindToggle(el);
  };
  if ($("#mu-lib-hostpick", el)) $("#mu-lib-hostpick", el).onchange = () => { if ($("#mu-lib-hostpick", el).value) $("#mu-lib-host", el).value = $("#mu-lib-hostpick", el).value; };
  if ($("#mu-lib-usbpick", el)) $("#mu-lib-usbpick", el).onchange = () => { if ($("#mu-lib-usbpick", el).value) $("#mu-lib-path", el).value = $("#mu-lib-usbpick", el).value; };
  const disc = $("#mu-discover", el);
  if (disc) disc.onclick = async () => {
    try {
      const d = await get("/music/discover");
      const n = (d.found || []).length;
      toast(n ? `Found ${n} on the network (hints only; nothing was added)` : "Nothing new on the network");
      muFillDiscover(el, d.found, d.usb, d.cached);
    } catch (e) { fail(e); }
  };
  const test = $("#mu-lib-test", el);
  if (test) test.onclick = async () => {
    const body = muLibBody(el);
    muLibMsg(el, "Testing…", true);
    try {
      const r = await post("/music/libraries/test", body);
      const n = r.entries != null ? `${r.entries} entries` : "ok";
      muLibMsg(el, r.has_library_yaml ? `Connection worked. ${n}. Found library.yaml${r.library_id ? ` (${r.library_id})` : ""}.` : `Connection worked. ${n}.`, true);
    } catch (e) {
      muLibMsg(el, muLibErr(e), false);
    } finally {
      const pass = $("#mu-lib-pass", el);
      if (pass) pass.setAttribute("autocomplete", "off");
    }
  };
  const form = $("#mu-lib-form", el);
  if (form) form.onsubmit = async (ev) => {
    ev.preventDefault();
    const body = muLibBody(el);
    if (body.kind === "smb" && (!body.host || !body.share)) { muLibMsg(el, "SMB needs a host and a share name.", false); return; }
    if (body.kind === "smb" && (!body.username || !body.password)) { muLibMsg(el, "Username and password are required to save an SMB library.", false); return; }
    if (body.kind !== "smb" && !body.path) { muLibMsg(el, "A path is needed.", false); return; }
    muLibMsg(el, "Saving…", true);
    try {
      const r = await post("/music/libraries", body);
      const pass = $("#mu-lib-pass", el);
      if (pass) pass.value = "";
      if (r.ok) {
        muLibMsg(el, "Library saved. Scanning…", true);
        toast("Library saved; scanning");
        const dlg = el.closest ? el.closest("dialog") : null;
        if (dlg && typeof dlg._onAdded === "function") dlg._onAdded();
        setTimeout(muSources, 500);
      } else {
        muLibMsg(el, r.error || "Saved, but the mount is not up yet.", false);
        setTimeout(muSources, 800);
      }
    } catch (e) {
      muLibMsg(el, muLibErr(e), false);
    }
  };
}
function muBindLibPanel(el, lib) {
  const addBtn = $("#mu-lib-open-add", el);
  if (addBtn) addBtn.onclick = () => muOpenAddLibrary(lib);
  const help = $("#mu-lib-help", el);
  if (help) help.onclick = () => { MU.detail = { type: "libhelp" }; muTabsSync(); muBody(); $("#main").scrollTop = 0; };
  const cmp = $("#mu-lib-compare", el);
  if (cmp) cmp.onclick = () => { MU.detail = { type: "compare" }; muTabsSync(); muBody(); $("#main").scrollTop = 0; };
  $$("[data-lib-menu]", el).forEach((b) => {
    b.onclick = (ev) => {
      ev.stopPropagation();
      const menu = b.parentElement && b.parentElement.querySelector(".mu-menu");
      const open = menu && !menu.classList.contains("hidden");
      $$(".mu-menu", el).forEach((m) => m.classList.add("hidden"));
      if (menu && !open) menu.classList.remove("hidden");
    };
  });
  $$(".mu-menu", el).forEach((m) => m.addEventListener("click", (ev) => ev.stopPropagation()));
  if (!document._muLibMenuClose) {
    document._muLibMenuClose = true;
    document.addEventListener("click", () => $$(".mu-menu").forEach((m) => m.classList.add("hidden")));
  }
  $$("[data-browse]", el).forEach((b) => b.onclick = () => {
    MU.sourcesOpen = false;
    const panel = $("#mu-sources"); if (panel) panel.classList.add("hidden");
    const btn = $("#mu-src-btn"); if (btn) btn.setAttribute("aria-expanded", "false");
    localStorage.setItem("tbase.music.lib", b.dataset.browse);
    muOpen("library", b.dataset.browse);
  });
  $$("[data-rescan]", el).forEach((b) => b.onclick = async () => {
    try { await post(`/music/libraries/${b.dataset.rescan}/rescan`, {}); toast("Scanning…"); muPollScan(); } catch (e) { fail(e); }
  });
  $$("[data-disconnect]", el).forEach((b) => b.onclick = async () => {
    if (!(await ask("Disconnect this library?", "It stays in the list and can be reconnected. Local copies are kept.", "Disconnect"))) return;
    try { await post(`/music/libraries/${b.dataset.disconnect}/disconnect`, {}); toast("Disconnected"); muSources(); } catch (e) { fail(e); }
  });
  $$("[data-reconnect]", el).forEach((b) => b.onclick = async () => {
    try { const r = await post(`/music/libraries/${b.dataset.reconnect}/reconnect`, {}); toast(r.ok ? "Reconnected; scanning" : (r.error || "Could not reconnect")); muSources(); } catch (e) { fail(e); }
  });
  $$("[data-edit]", el).forEach((b) => b.onclick = () => muLibEdit(el, lib, b.dataset.edit));
  $$("[data-remove]", el).forEach((b) => b.onclick = async () => {
    const s = (lib.libraries || []).find((x) => x.id === b.dataset.remove);
    const name = (s && (s.display_name || s.name)) || b.dataset.remove;
    if (!(await ask(`Remove “${name}” from this unit?`, "The library itself is not deleted. Local copies on this unit are kept unless you also confirm the next step.", "Remove"))) return;
    const del = await ask("Also remove cached copies on this unit?", "Only copies stored in the cache are deleted. The original library is never written to.", "Remove copies");
    try {
      await api("DELETE", `/music/libraries/${b.dataset.remove}`, { confirm: "remove", delete_local: !!del });
      toast("Library removed");
      muSources();
    } catch (e) { fail(e); }
  });
  $$("[data-job-cancel]", el).forEach((b) => b.onclick = async () => {
    try { await post(`/music/jobs/${b.dataset.jobCancel}/cancel`, {}); muSources(); } catch (e) { fail(e); }
  });
}

function muPollScan() {
  let n = 0;
  const tick = async () => {
    n += 1;
    try { await muSources(); } catch (e) {}
    const sc = (MU.st && MU.st.scan) || {};
    if (sc.running && n < 40) setTimeout(tick, 1000);
  };
  setTimeout(tick, 600);
}
async function muLibEdit(el, lib, id) {
  const s = (lib.libraries || []).find((x) => x.id === id);
  if (!s) return;
  const name = await askText("Edit library", "Display name", s.display_name || s.name || "", "Save");
  if (name == null) return;
  try {
    await api("PATCH", `/music/libraries/${id}`, { name });
    toast("Saved");
    muSources();
  } catch (e) { fail(e); }
}

async function muLibrary(el, id) {
  const r = await get(`/music/libraries/${id}/albums`);
  const meta = await get(`/music/libraries/${id}`).catch(() => ({ id }));
  const name = meta.display_name || meta.name || id;
  el.innerHTML = `${muBack("Libraries")}
    <div class="mu-hero-txt"><h2>${esc(name)}</h2>
      <div class="muted small">${esc(meta.description || "")}${meta.library_id ? ` · ${esc(meta.library_id)}` : ""}</div>
      <div class="mu-lib-meta">${meta.online ? `<span class="badge ok">${esc(meta.state_label || "Online")}</span>` : `<span class="badge off">${esc(meta.state_label || "Offline")}</span>`}
        <span class="muted small">${(r.albums || []).length} albums</span></div>
    </div>
    ${(r.albums || []).length ? `<div class="mu-list">${r.albums.map((a) => `<div class="mu-row" data-album="${a.id}" tabindex="0" role="button">
      ${muArt(a.art, a.title, "sm")}
      <div class="grow"><div class="mu-t1">${esc(a.title)}</div><div class="mu-t2">${esc(a.artist)}${a.tracks ? ` · ${a.tracks} tracks` : ""}</div></div>
      ${muAvail(a.availability)}<span class="muted">›</span></div>`).join("")}</div>` : `<div class="empty-state">No albums in this library yet. Scan it from Libraries, or check that the share is mounted.</div>`}`;
  muBindBack(el);
  $$("[data-back]", el).forEach((b) => b.onclick = () => {
    MU.detail = null;
    MU.sourcesOpen = true;
    const panel = $("#mu-sources"); if (panel) { panel.classList.remove("hidden"); }
    const btn = $("#mu-src-btn"); if (btn) btn.setAttribute("aria-expanded", "true");
    muTabsSync(); muBody(); muSources();
  });
  $$("[data-album]", el).forEach((row) => { row.onclick = () => muOpen("album", row.dataset.album); row.onkeydown = (e) => { if (e.key === "Enter") row.click(); }; });
}

async function muLibHelp(el) {
  el.innerHTML = `${muBack("Libraries")}
    <div class="mu-help">
      <h2>Using libraries</h2>
      <p>Trillium Base is a branch, not a second master. It can play and cache music from one or more libraries. It never writes into a master library; corrections go to the edits-back outbox.</p>
      <h3>Add an SMB share</h3>
      <ol>
        <li>Open Music, then Library, and click <strong>+ Add library</strong>.</li>
        <li>Choose <strong>SMB share</strong>, then pick a host from the list (or type a hostname). Addresses are hints only.</li>
        <li>Enter the share name (for example Media) and, if the music lives in a subfolder, the path on the share.</li>
        <li>Enter the read-only username and password. The password is sent once over this signed-in session and stored root-only on the unit. It is never shown again, never logged, and never kept in the library config file.</li>
        <li>Click <strong>Test connection</strong>, then <strong>Add</strong>. A scan starts automatically. The share is mounted read-only at <span class="mono">/mnt/net/&lt;id&gt;</span> and will remount after a reboot or a brief NAS outage.</li>
      </ol>
      <h3>Folders and USB</h3>
      <p>A local folder or a plugged-in USB volume can be added the same way, without a password, from the same <strong>+ Add library</strong> window. If the folder contains a <span class="mono">library.yaml</span> it is treated as a Librarian library.</p>
      <h3>Browse, copy, compare</h3>
      <p>Browse opens the albums in that library. Edit, disconnect, or remove a library from the ⋯ menu on its card. Copy to this unit keeps a verified local copy; Pin keeps it from being evicted; Verify checks sha256. Compare two libraries to see what is only in one, in both, or different, then extract copies to the local cache or write a merge proposal to the outbox — never directly to the master.</p>
      <h3>Remove</h3>
      <p>Remove takes the library off this unit. Local cache copies are kept unless you confirm deleting them. The original files on the share or folder are never deleted.</p>
    </div>`;
  muBindBack(el);
  $$("[data-back]", el).forEach((b) => b.onclick = () => {
    MU.detail = null;
    MU.sourcesOpen = true;
    const panel = $("#mu-sources"); if (panel) panel.classList.remove("hidden");
    const btn = $("#mu-src-btn"); if (btn) btn.setAttribute("aria-expanded", "true");
    muTabsSync(); muBody(); muSources();
  });
}

async function muCompare(el) {
  const lib = await get("/music/libraries");
  const libs = lib.libraries || [];
  const opts = libs.map((s) => `<option value="${esc(s.id)}">${esc(s.display_name || s.name || s.id)}</option>`).join("");
  el.innerHTML = `${muBack("Libraries")}
    <h2>Compare libraries</h2>
    <div class="mu-lib-row"><label>Library A <select id="mu-cmp-a">${opts}</select></label>
      <label>Library B <select id="mu-cmp-b">${opts}</select></label>
      <button class="btn primary" id="mu-cmp-go">Compare</button></div>
    <div id="mu-cmp-out"></div>`;
  muBindBack(el);
  $$("[data-back]", el).forEach((b) => b.onclick = () => {
    MU.detail = null; MU.sourcesOpen = true;
    const panel = $("#mu-sources"); if (panel) panel.classList.remove("hidden");
    muTabsSync(); muBody(); muSources();
  });
  if (libs.length >= 2) { $("#mu-cmp-a").value = libs[0].id; $("#mu-cmp-b").value = libs[1].id; }
  $("#mu-cmp-go").onclick = async () => {
    const a = $("#mu-cmp-a").value, b = $("#mu-cmp-b").value;
    const out = $("#mu-cmp-out");
    out.textContent = "Comparing…";
    try {
      const r = await get(`/music/compare?a=${encodeURIComponent(a)}&b=${encodeURIComponent(b)}`);
      const col = (title, items, side) => `<div><h3 class="mu-h">${esc(title)} (${items.length})</h3>
        <div class="mu-cmp-list">${items.map((it) => `<label class="mu-row"><input type="checkbox" data-side="${side}" data-title="${esc(it.title)}" data-artist="${esc(it.artist)}" data-album-id="${esc(it.album_id || "")}" data-mbid="${esc(it.mbid || "")}" data-rel="${side === "b" ? it.release_b : it.release_a}"> <div class="grow"><div class="mu-t1">${esc(it.title)}</div><div class="mu-t2">${esc(it.artist)}</div></div></label>`).join("") || `<div class="muted small">None.</div>`}</div></div>`;
      out.innerHTML = `<div class="mu-cmp-cols">${col("Only in A", r.only_a || [], "a")}${col("Only in B", r.only_b || [], "b")}${col("In both", r.both || [], "both")}${col("Differ (checksum or files)", r.differ || [], "differ")}</div>
        <div class="mu-lib-actions" style="margin-top:12px">
          <button class="btn" id="mu-cmp-extract">Copy selected to this unit</button>
          <button class="btn ghost" id="mu-cmp-merge">Create merge proposal</button>
        </div>`;
      $("#mu-cmp-extract").onclick = async () => {
        const ids = $$("#mu-cmp-out input:checked").map((x) => Number(x.dataset.rel)).filter((n) => n);
        if (!ids.length) { toast("Select at least one album"); return; }
        try { await post("/music/compare/extract", { dest: "local-cache", album_ids: ids }); toast("Copy jobs queued"); } catch (e) { fail(e); }
      };
      $("#mu-cmp-merge").onclick = async () => {
        const items = $$("#mu-cmp-out input:checked").map((x) => ({ side: x.dataset.side, title: x.dataset.title, artist: x.dataset.artist, album_id: x.dataset.albumId, mbid: x.dataset.mbid }));
        if (!items.length) { toast("Select at least one album"); return; }
        try { const bndl = await post("/music/compare/merge", { a, b, items, notes: `merge proposal ${a} vs ${b}` }); toast(`Wrote proposal ${bndl.name || ""}`); } catch (e) { fail(e); }
      };
    } catch (e) { out.textContent = e.message || String(e); }
  };
}

// ------------------------------------------------------------------ now playing + queue
function muBar() {
  muUpdateHead();
  const el = $("#mu-bar");
  if (!el) return;
  const st = MU.st, p = (st && st.player) || { connected: false, state: "stop" };
  const cur = p.current || null;
  const playing = p.state === "play";
  const dur = p.duration || (cur && cur.duration) || 0;
  const vmax = (st && st.volume_max) || 100;
  if (!el.dataset.built) {
    el.dataset.built = "1";
    el.innerHTML = `<div class="mu-np">${muArt("", "", "sm")}<div class="mu-np-txt"><div class="mu-t1" id="mu-np-t"></div><div class="mu-t2" id="mu-np-s"></div></div></div>
      <div class="mu-transport">
        <div class="mu-btns">
          <button class="mu-ib" data-c="random" aria-label="Shuffle" aria-pressed="false" title="Shuffle">${muIcon("shuffle")}</button>
          <button class="mu-ib" data-c="prev" aria-label="Previous" title="Previous">${muIcon("prev")}</button>
          <button class="mu-ib mu-main" data-c="toggle" aria-label="Play" title="Play / pause">${muIcon("play")}</button>
          <button class="mu-ib" data-c="next" aria-label="Next" title="Next">${muIcon("next")}</button>
          <button class="mu-ib" data-c="repeat" aria-label="Repeat" aria-pressed="false" title="Repeat">${muIcon("repeat")}</button>
        </div>
        <div class="mu-seek"><span class="mono" id="mu-el">0:00</span><input type="range" id="mu-seek" min="0" max="1" step="1" value="0" aria-label="Position"><span class="mono" id="mu-du">0:00</span></div>
      </div>
      <div class="mu-right">
        <button class="mu-out" id="mu-out" title="Where music plays" aria-label="Output">${muIcon("speaker")}<span class="mu-out-l" id="mu-out-l"></span></button>
        <span class="mu-fmt muted small" id="mu-fmt"></span>
        <button class="mu-ib" id="mu-qbtn" aria-label="Queue" aria-expanded="${MU.queueOpen}" title="Queue">${muIcon("queue")}</button>
      </div>`;
    $$("[data-c]", el).forEach((b) => b.onclick = () => {
      const c = b.dataset.c, pl = MU.st && MU.st.player || {};
      if (c === "random") muCtl("random", pl.random ? 0 : 1);
      else if (c === "repeat") muCtl("repeat", pl.repeat ? 0 : 1);
      else muCtl(c);
    });
    const sk = $("#mu-seek", el);
    sk.addEventListener("input", () => { MU.seeking = true; $("#mu-el").textContent = muTime(+sk.value); });
    sk.addEventListener("change", () => { MU.seeking = false; muCtl("seek", +sk.value); });
    $("#mu-out", el).onclick = () => muOutputs();
    $("#mu-qbtn", el).onclick = () => { MU.queueOpen = !MU.queueOpen; $("#mu-queue").classList.toggle("hidden", !MU.queueOpen); $("#mu-qbtn").setAttribute("aria-expanded", MU.queueOpen); if (MU.queueOpen) muQueue(); };
    const np = $(".mu-np", el);
    np.setAttribute("role", "button");
    np.tabIndex = 0;
    np.title = "Now playing";
    np.setAttribute("aria-label", "Open now playing");
    np.onclick = () => muNowOpen();
    np.onkeydown = (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); muNowOpen(); } };
  }
  el.classList.toggle("off", !p.connected);
  const art = $(".mu-np .mu-art", el);
  const key = (cur && cur.art) || "";
  if (art.dataset.art !== key) {
    const glyph = cur && cur.kind === "stream" ? "≋" : cur && cur.kind === "take" ? "●" : "♪";
    const box = document.createElement("div");
    box.innerHTML = muArt(key, glyph, "sm");
    const na = box.firstElementChild;
    art.replaceWith(na);
    muHydrateArt(na);
  }
  $("#mu-np-t").textContent = !p.connected ? "Player not running" : cur ? cur.title : "Nothing playing";
  $("#mu-np-s").textContent = !p.connected ? (p.error || "") : cur ? (cur.live ? `On air: ${cur.live}` : cur.subtitle) : "Choose an album, song, recording or station";
  const main = $('[data-c="toggle"]', el);
  if (main.dataset.s !== String(playing)) { main.dataset.s = String(playing); main.innerHTML = muIcon(playing ? "pause" : "play"); }
  main.setAttribute("aria-label", playing ? "Pause" : "Play");
  $('[data-c="random"]', el).setAttribute("aria-pressed", !!p.random);
  $('[data-c="repeat"]', el).setAttribute("aria-pressed", !!p.repeat);
  const sk = $("#mu-seek", el);
  const live = cur && cur.stream;
  sk.disabled = !cur || live || !dur;
  if (!MU.seeking) {
    const el2 = (p.elapsed || 0) + (playing ? (performance.now() - MU.stAt) / 1000 : 0);
    sk.max = Math.max(1, Math.floor(dur)); sk.value = Math.min(Math.floor(el2), sk.max);
    $("#mu-el").textContent = muTime(el2);
    $("#mu-du").textContent = live ? "live" : muTime(dur);
    sk.style.setProperty("--pct", dur ? `${Math.min(100, (el2 / dur) * 100)}%` : "0%");
  }
  $("#mu-fmt").textContent = p.audio ? muFmt(p.audio, muGraphRate(p, st.graph_rate)) : "";
  const o = st && st.outputs;
  const ol = muOutLabel(o);
  if ($("#mu-out-l").textContent !== ol) $("#mu-out-l").textContent = ol;
  const warn = o && ((o.missing || []).length || (o.unclaimed_cards || []).length || (o.outputs || []).some((x) => (x.used && !x.active) || (x.session && x.session.state === "stalled")));
  $("#mu-out").classList.toggle("warn", !!warn);
  $("#mu-out").title = `Music plays on: ${ol}${p.output_path ? `\n${p.output_path}` : ""}`;
  if (MU.nowOpen) muNowPaint();
  const rec = st && st.recovered;
  if (rec && rec.at && rec.at !== MU.recSeen) { if (MU.recSeen !== undefined) toast(`Player was stuck; ${rec.what}`); MU.recSeen = rec.at; }
  else if (MU.recSeen === undefined) MU.recSeen = rec && rec.at || 0;
}
function muFmt(audio, graph) {
  const [sr, bits] = audio.split(":");
  const k = (+sr / 1000).toString().replace(/\.0$/, "");
  const b = bits === "f" ? "float" : bits ? `${bits}-bit` : "";
  return `${k} kHz ${b}${+sr !== graph ? ` → ${graph / 1000} kHz` : ""}`;
}
// Now Playing format line: codec, then the numbers, e.g. "FLAC · 44.1 kHz 16-bit → 48 kHz"
// or "MP3 320 kbps · 44.1 kHz → 48 kHz" (bit depth means nothing for lossy files).
const MU_LOSSY = new Set(["MP3", "AAC", "Vorbis", "Opus"]);
// In bit-perfect mode (Settings › Audio) the graph follows the file: no "→", and the line
// ends with "bit-perfect", or "native rate" when the DAC level includes a software trim.
function muGraphRate(p, graph) {
  const bp = p && p.bit_perfect;
  return bp && bp.active && bp.rate ? bp.rate : graph;
}
function muNowFmt(p, cur, graph) {
  if (!p.audio) return "";
  const codec = (cur && cur.codec) || "";
  const lossy = MU_LOSSY.has(codec);
  const g = muGraphRate(p, graph);
  const num = lossy ? muFmt(p.audio.split(":")[0] + "::", g).replace(/ +→/, " →").trim() : muFmt(p.audio, g);
  const kbps = lossy && cur && cur.bitrate > 0 ? ` ${cur.bitrate} kbps` : "";
  const bp = p.bit_perfect;
  const tag = bp && bp.active ? (bp.exact ? "bit-perfect" : "native rate") : "";
  return [codec + kbps, num.trim(), tag].filter(Boolean).join(" · ");
}
function muMarkPlaying() {
  const cur = MU.st && MU.st.player && MU.st.player.current;
  const sel = [];
  if (cur && cur.ref != null && cur.ref !== "") {
    const ref = CSS.escape(String(cur.ref));
    if (cur.kind === "track") sel.push(`.mu-row[data-track="${ref}"]`);
    if (cur.kind === "take") sel.push(`.mu-row[data-take="${ref}"]`);
    if (cur.kind === "stream") sel.push(`.mu-row[data-stream="${ref}"]`);
  }
  const want = new Set(sel.length ? $$(sel.join(",")) : []);
  $$(".mu-row.now").forEach((r) => { if (!want.has(r)) r.classList.remove("now"); });
  want.forEach((r) => r.classList.add("now"));
}
// ------------------------------------------------------------------ now playing (overlay; existing views are unchanged)
function muNowOpen() {
  MU.nowOpen = true;
  let d = $("#mu-now");
  if (!d) {
    d = document.createElement("div");
    d.id = "mu-now";
    d.className = "mu-now hidden";
    d.setAttribute("role", "dialog");
    d.setAttribute("aria-label", "Now playing");
    document.body.appendChild(d);
    document.addEventListener("keydown", (e) => { if (e.key === "Escape" && MU.nowOpen) muNowClose(); });
  }
  d.classList.remove("hidden");
  muNowPaint();
  muNowQueue();
}
// Radio cover art: the cover the stream announces, then the station's logo, both through the
// unit's own cache (/radio/art; short timeouts, kept for offline use). Any failure keeps the
// initials placeholder; nothing here waits on the network before the page paints.
function muStreamArt(cur) {
  const out = [];
  if (cur.art_url) out.push(cur.art_url);
  const st = typeof raAll === "function" && typeof raSameUrl === "function" ? raAll().find((x) => x.url && cur.url && raSameUrl(x.url, cur.url)) : null;
  if (st && st.logo) out.push(st.logo);
  return out;
}
async function muStreamArtLoad(wrap, urls, key) {
  for (const u of urls) {
    let url = null;
    try {
      const r = await fetch(`${API}/radio/art?u=${encodeURIComponent(u)}`, { headers: { Authorization: "Bearer " + S.token }, cache: "force-cache" });
      if (r.ok) url = URL.createObjectURL(await r.blob());
    } catch (e) { url = null; }
    if (wrap.dataset.key !== key) return;
    if (!url) continue;
    const el = $(".mu-art", wrap);
    if (!el) return;
    const img = document.createElement("img");
    img.alt = ""; img.decoding = "async";
    img.onload = () => el.classList.add("has-img", "settled");
    img.onerror = () => img.remove();
    img.src = url;
    el.appendChild(img);
    return;
  }
}
function muNowClose() {
  MU.nowOpen = false;
  const d = $("#mu-now");
  if (d) d.classList.add("hidden");
}
function muNowPaint() {
  const d = $("#mu-now");
  if (!d || !MU.nowOpen) return;
  const st = MU.st || {};
  const p = st.player || { connected: false, state: "stop" };
  const cur = p.current || null;
  const playing = p.state === "play";
  const dur = p.duration || (cur && cur.duration) || 0;
  const vmax = st.volume_max || 100;
  if (!d.dataset.built) {
    d.dataset.built = "1";
    d.innerHTML = `<div class="mu-now-in">
      <div class="mu-now-top"><button class="btn ghost" id="mu-now-close">Close</button></div>
      <div class="mu-now-hero">
        <div id="mu-now-artwrap">${muArt("", "", "lg")}</div>
        <div class="mu-now-meta">
          <h2 class="mu-now-t" id="mu-now-t"></h2>
          <p class="mu-t2" id="mu-now-s"></p>
          <p class="muted small" id="mu-now-live"></p>
          <p class="mono small" id="mu-now-fmt"></p>
          <div id="mu-now-links" class="mu-now-links"></div>
        </div>
      </div>
      <div class="mu-now-ctrl">
        <div class="mu-seek"><span class="mono" id="mu-now-el">0:00</span><input type="range" id="mu-now-seek" min="0" max="1" step="1" value="0" aria-label="Position"><span class="mono" id="mu-now-du">0:00</span></div>
        <div class="mu-now-row">
        <span></span>
        <div class="mu-btns">
          <button class="mu-ib" data-nc="random" aria-label="Shuffle" aria-pressed="false">${muIcon("shuffle")}</button>
          <button class="mu-ib" data-nc="prev" aria-label="Previous">${muIcon("prev")}</button>
          <button class="mu-ib mu-main" data-nc="toggle" aria-label="Play">${muIcon("play")}</button>
          <button class="mu-ib" data-nc="next" aria-label="Next">${muIcon("next")}</button>
          <button class="mu-ib" data-nc="repeat" aria-label="Repeat" aria-pressed="false">${muIcon("repeat")}</button>
        </div>
        <button class="mu-out" id="mu-now-out" type="button">${muIcon("speaker")}<span class="mu-out-l" id="mu-now-out-l"></span></button>
        </div>
      </div>
      <div class="mu-now-q" id="mu-now-q"></div>
    </div>`;
    $("#mu-now-close", d).onclick = () => muNowClose();
    $("#mu-now-out", d).onclick = () => muOutputs();
    $$("[data-nc]", d).forEach((b) => b.onclick = () => muCtl(b.dataset.nc));
    const sk = $("#mu-now-seek", d);
    sk.addEventListener("input", () => { MU.seeking = true; $("#mu-now-el").textContent = muTime(sk.value); sk.style.setProperty("--pct", `${(sk.value / (sk.max || 1)) * 100}%`); });
    sk.addEventListener("change", () => { muCtl("seek", +sk.value); MU.seeking = false; });
  }
  const artWrap = $("#mu-now-artwrap", d);
  const artKey = (cur && cur.art) || "";
  const remote = !artKey && cur && cur.stream ? muStreamArt(cur) : [];
  const wantKey = artKey || (remote.length ? `r:${remote.join("|")}` : "");
  if (artWrap.dataset.key !== wantKey) {
    artWrap.dataset.key = wantKey;
    artWrap.innerHTML = muArt(artKey, (cur && cur.title) || "", "lg");
    if (artKey) muHydrateArt(artWrap);
    else if (remote.length) muStreamArtLoad(artWrap, remote, wantKey);
  }
  $("#mu-now-t").textContent = !p.connected ? "Player not running" : cur ? cur.title : "Nothing playing";
  $("#mu-now-s").textContent = !p.connected ? (p.error || "") : cur ? [cur.subtitle || "", cur.year > 0 ? String(cur.year) : ""].filter(Boolean).join(" · ") : "Choose an album, song, recording or station";
  const live = $("#mu-now-live");
  if (cur && cur.live) { live.textContent = `On air: ${cur.live}`; live.hidden = false; } else { live.textContent = ""; live.hidden = true; }
  const fmt = $("#mu-now-fmt");
  fmt.textContent = muNowFmt(p, cur, st.graph_rate);
  const bpx = p.bit_perfect || {};
  fmt.title = bpx.active ? (bpx.exact ? "Bit-perfect: the file's samples reach the DAC unchanged." : "Played at the file's own rate with no resampling; the DAC level includes a small software trim, so samples are scaled slightly.") : (bpx.mode ? `Bit-perfect mode is on but waiting: ${bpx.reason || ""}` : "");
  const links = $("#mu-now-links");
  const albumId = cur && cur.album_id && cur.album_id !== "0" ? cur.album_id : "";
  if (links.dataset.album !== albumId) {
    links.dataset.album = albumId;
    links.innerHTML = albumId ? `<button class="btn ghost small" id="mu-now-album">Open album</button>` : "";
    const ab = $("#mu-now-album", links);
    if (ab) ab.onclick = () => { muNowClose(); MU.tab = "albums"; muOpen("album", albumId); };
  }
  const ol = muOutLabel(st.outputs);
  $("#mu-now-out-l").textContent = ol;
  $("#mu-now-out").title = `Music plays on: ${ol}`;
  const main = $('[data-nc="toggle"]', d);
  if (main.dataset.s !== String(playing)) { main.dataset.s = String(playing); main.innerHTML = muIcon(playing ? "pause" : "play"); }
  main.setAttribute("aria-label", playing ? "Pause" : "Play");
  $('[data-nc="random"]', d).setAttribute("aria-pressed", !!p.random);
  $('[data-nc="repeat"]', d).setAttribute("aria-pressed", !!p.repeat);
  const sk = $("#mu-now-seek", d);
  const isLive = cur && cur.stream;
  sk.disabled = !cur || isLive || !dur;
  if (!MU.seeking) {
    const el2 = (p.elapsed || 0) + (playing ? (performance.now() - MU.stAt) / 1000 : 0);
    sk.max = Math.max(1, Math.floor(dur)); sk.value = Math.min(Math.floor(el2), sk.max);
    $("#mu-now-el").textContent = muTime(el2);
    $("#mu-now-du").textContent = isLive ? "live" : muTime(dur);
    sk.style.setProperty("--pct", dur ? `${Math.min(100, (el2 / dur) * 100)}%` : "0%");
  }
  muNowPaintQueue();
}
async function muNowQueue() {
  try { MU.nowQueue = ((await get("/music/queue")).queue) || []; } catch (e) { MU.nowQueue = []; }
  muNowPaintQueue();
}
function muNowPaintQueue() {
  const el = $("#mu-now-q");
  if (!el) return;
  const q = MU.nowQueue || [];
  const pos = MU.st && MU.st.player ? MU.st.player.pos : -1;
  const played = q.filter((x) => x.pos >= 0 && x.pos < pos);
  const up = q.filter((x) => x.pos > pos);
  const sig = `${pos}|${q.map((x) => `${x.pos}:${x.kind}:${x.ref || ""}:${x.art || ""}:${x.title || ""}`).join(";")}`;
  if (el.dataset.qsig === sig) {
    $$(".mu-row[data-nqpos]", el).forEach((r) => r.classList.toggle("now", +r.dataset.nqpos === pos));
    return;
  }
  el.dataset.qsig = sig;
  const row = (item, tag) => `<div class="mu-row ${item.pos === pos ? "now" : ""}" data-nqpos="${item.pos}" tabindex="0" role="button">
      ${item.kind === "track" ? muArt(item.art, item.title, "sm") : `<div class="mu-art sm mu-glyph"><span>${item.kind === "take" ? "●" : "≋"}</span></div>`}
      <div class="grow"><div class="mu-t1">${esc(item.title)}</div><div class="mu-t2">${esc(item.live || item.subtitle)}${tag ? ` · ${tag}` : ""}</div></div>
      ${item.pos > pos ? `<button class="btn ghost mu-more" data-nqup="${item.pos}" aria-label="Move up">↑</button>` : ""}
      ${item.pos !== pos ? `<button class="btn ghost mu-more" data-nqrm="${item.pos}" aria-label="Remove ${esc(item.title)}">✕</button>` : ""}
    </div>`;
  el.innerHTML = `<div class="mu-now-qh"><h3>Up next</h3><div class="spacer"></div>${q.length ? `<button class="btn ghost small" id="mu-now-qclear">Clear queue</button>` : ""}</div>
    ${up.length ? up.map((x) => row(x, "")).join("") : `<div class="empty-state">Nothing queued after this track.</div>`}
    ${played.length ? `<h3 class="mu-now-qh2">Played</h3>${played.map((x) => row(x, "played")).join("")}` : ""}`;
  const clr = $("#mu-now-qclear", el);
  if (clr) clr.onclick = async () => { try { await api("DELETE", "/music/queue"); muNowQueue(); muPollNow(); } catch (e) { fail(e); } };
  $$("[data-nqpos]", el).forEach((r) => r.onclick = async (e) => { if (e.target.closest("button")) return; try { await post(`/music/queue/${r.dataset.nqpos}/play`, {}); muPollNow(); } catch (er) { fail(er); } });
  $$("[data-nqrm]", el).forEach((b) => b.onclick = async () => { try { await api("DELETE", `/music/queue/${b.dataset.nqrm}`); muNowQueue(); muPollNow(); } catch (er) { fail(er); } });
  $$("[data-nqup]", el).forEach((b) => b.onclick = async () => { const i = +b.dataset.nqup; try { await post("/music/queue/move", { from: i, to: i - 1 }); muNowQueue(); } catch (er) { fail(er); } });
  muHydrateArt(el);
}

async function muQueue() {
  const el = $("#mu-queue");
  if (!el) return;
  let r = { queue: [] };
  try { r = await get("/music/queue"); } catch (e) { el.innerHTML = `<div class="card">${esc(e.message)}</div>`; return; }
  const pos = MU.st && MU.st.player ? MU.st.player.pos : -1;
  el.innerHTML = `<div class="mu-q-head"><h3>Queue</h3><div class="spacer"></div><button class="btn ghost small" id="mu-q-clear" ${r.queue.length ? "" : "disabled"}>Clear</button><button class="btn ghost small" id="mu-q-close" aria-label="Close queue">✕</button></div>
    <div class="mu-list">${r.queue.map((q) => `<div class="mu-row ${q.pos === pos ? "now" : ""}" data-qpos="${q.pos}" tabindex="0" role="button">
      ${q.kind === "track" ? muArt(q.art, q.title, "sm") : `<div class="mu-art sm mu-glyph"><span>${q.kind === "take" ? "●" : "≋"}</span></div>`}
      <div class="grow"><div class="mu-t1">${esc(q.title)}</div><div class="mu-t2">${esc(q.live || q.subtitle)}</div></div>
      <button class="btn ghost mu-more" data-qup="${q.pos}" aria-label="Move up" ${q.pos ? "" : "disabled"}>↑</button>
      <button class="btn ghost mu-more" data-qrm="${q.pos}" aria-label="Remove ${esc(q.title)}">✕</button></div>`).join("") || `<div class="empty-state">The queue is empty.</div>`}</div>`;
  $("#mu-q-close", el).onclick = () => { MU.queueOpen = false; el.classList.add("hidden"); const b = $("#mu-qbtn"); if (b) b.setAttribute("aria-expanded", "false"); };
  $("#mu-q-clear", el).onclick = async () => { try { await api("DELETE", "/music/queue"); muQueue(); muPollNow(); } catch (e) { fail(e); } };
  $$("[data-qpos]", el).forEach((row) => row.onclick = async (e) => { if (e.target.closest("button")) return; try { await post(`/music/queue/${row.dataset.qpos}/play`, {}); muPollNow(); } catch (er) { fail(er); } });
  $$("[data-qrm]", el).forEach((b) => b.onclick = async () => { try { await api("DELETE", `/music/queue/${b.dataset.qrm}`); muQueue(); muPollNow(); } catch (er) { fail(er); } });
  $$("[data-qup]", el).forEach((b) => b.onclick = async () => { const i = +b.dataset.qup; try { await post("/music/queue/move", { from: i, to: i - 1 }); muQueue(); } catch (er) { fail(er); } });
  muHydrateArt(el);
}

let muInFlight = false, muLastKey = "";
function muAfterPlayer() {
  const st = MU.st || {};
  const cur = st.player && st.player.current;
  const pl = st.player || {};
  const key = `${cur ? `${cur.kind}:${cur.ref || ""}:${cur.songid || ""}` : "none"}|${pl.length}|${pl.pos}`;
  if (key !== muLastKey) { muLastKey = key; muMarkPlaying(); if (MU.queueOpen) muQueue(); if (MU.nowOpen) muNowQueue(); }
}
// The server pushes the player state over the WebSocket when it changes (and every 5 s).
function muOnPush(d) {
  if (!MU.st || !d.player) return;
  MU.st.player = d.player; MU.stAt = performance.now(); MU.pushAt = MU.stAt;
  if (d.volume_max) MU.st.volume_max = d.volume_max;
  if (typeof raOnPush === "function") raOnPush(d);
  if (!MU_BAR_VIEWS.includes(S.view) || !$("#mu-bar")) return;
  muAfterPlayer();
  muBar();
}
async function muPollNow() {
  if (muInFlight) return;
  muInFlight = true;
  const t0 = performance.now();
  try {
    const st = await get("/music/status");
    // A pushed player frame newer than this read wins (it is the fresher state).
    if (MU.st && MU.pushAt && MU.pushAt > t0) st.player = MU.st.player;
    else MU.stAt = performance.now();
    MU.st = st;
    muAfterPlayer();
    if (st.scan) {
      const live = $$(".mu-scan-live");
      if (live.length && st.scan.running) { muPaintScanLive(st.scan); muBindScan(document); }
      else if (MU.sourcesOpen && (st.scan.running || st.scan.finished !== (MU.lastScanDone || 0))) { MU.lastScanDone = st.scan.finished; muSources(); }
    }
  } catch (e) { /* keep the last state */ }
  muInFlight = false;
  muBar();
}
function muStartPoll() {
  clearInterval(MU.poll);
  muPollNow();
  let n = 0;
  MU.poll = setInterval(() => {
    if (!MU_BAR_VIEWS.includes(S.view) || !$("#mu-bar")) { clearInterval(MU.poll); muNowClose(); return; }
    // With player pushes arriving, the full status (library, scan, outputs) is read every
    // 5 s, or every second while a scan runs; without them, as before.
    const pushed = MU.pushAt && performance.now() - MU.pushAt < 7000;
    const scanning = MU.st && MU.st.scan && MU.st.scan.running;
    const due = pushed && !scanning ? n % 10 === 0 : (n % 4 === 0 || document.visibilityState === "visible" && n % 2 === 0);
    ++n;
    if (due) muPollNow(); else muBar();
  }, 500);
}

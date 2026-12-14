// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Trillium Console: Output chain page (#eq). A per-speaker filter chain (up to 20 bands per
// channel, delay, polarity, trim) and the measurement tools that get it ready for a
// calibrated microphone. Everything goes through /api/v1/eq/*. Nothing here changes a
// volume: the chain is off until you turn it on, and the trim is yours. Loaded before
// app.js; uses its helpers (get, post, put, api, ask, toast, fail, head, esc, $, $$).
"use strict";

const EQ = { calData: {}, calView: "", calCmp: false, calRaw: false, calSerial: "", calFile: null, calOrient: "0deg", calFetching: false, calFetchMsg: null, st: null, sel: "", draft: null, mic: null, job: null, meas: [], overlay: null, poll: 0, jobPoll: 0, busy: false, tick: 0 };
const EQ_RATE = 48000;
const EQ_TYPES = [["peak", "Bell"], ["lowshelf", "Low shelf"], ["highshelf", "High shelf"], ["lowpass", "Low pass"], ["highpass", "High pass"], ["notch", "Notch"], ["allpass", "All pass"]];
const eqNoGain = (t) => ["lowpass", "highpass", "notch", "allpass"].includes(t);

// ---- the same RBJ biquads tbased computes (eqdsp::coef), for the live curve while a field is edited
function eqCoef(t, freq, q, gain) {
  const f = Math.min(Math.max(freq / (EQ_RATE / 2), 0), 1);
  if (f <= 0 || f >= 1) return [1, 0, 0, 0, 0];
  q = q > 0 ? q : Math.SQRT1_2;
  const a = Math.pow(10, gain / 40), w0 = Math.PI * f, al = Math.sin(w0) / (2 * q), k = Math.cos(w0);
  let b0, b1, b2, a0, a1, a2;
  switch (t) {
    case "lowpass": [b0, b1, b2, a0, a1, a2] = [(1 - k) / 2, 1 - k, (1 - k) / 2, 1 + al, -2 * k, 1 - al]; break;
    case "highpass": [b0, b1, b2, a0, a1, a2] = [(1 + k) / 2, -(1 + k), (1 + k) / 2, 1 + al, -2 * k, 1 - al]; break;
    case "notch": [b0, b1, b2, a0, a1, a2] = [1, -2 * k, 1, 1 + al, -2 * k, 1 - al]; break;
    case "allpass": [b0, b1, b2, a0, a1, a2] = [1 - al, -2 * k, 1 + al, 1 + al, -2 * k, 1 - al]; break;
    case "lowshelf": { const k2 = 2 * Math.sqrt(a) * al, ap = a + 1, am = a - 1; [b0, b1, b2, a0, a1, a2] = [a * (ap - am * k + k2), 2 * a * (am - ap * k), a * (ap - am * k - k2), ap + am * k + k2, -2 * (am + ap * k), ap + am * k - k2]; break; }
    case "highshelf": { const k2 = 2 * Math.sqrt(a) * al, ap = a + 1, am = a - 1; [b0, b1, b2, a0, a1, a2] = [a * (ap + am * k + k2), -2 * a * (am + ap * k), a * (ap + am * k - k2), ap - am * k + k2, 2 * (am - ap * k), ap - am * k - k2]; break; }
    default: [b0, b1, b2, a0, a1, a2] = [1 + al * a, -2 * k, 1 - al * a, 1 + al / a, -2 * k, 1 - al / a];
  }
  return [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0];
}
function eqDb(c, f) {
  const w = 2 * Math.PI * f / EQ_RATE, c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
  const nr = c[0] + c[1] * c1 + c[2] * c2, ni = -(c[1] * s1 + c[2] * s2), dr = 1 + c[3] * c1 + c[4] * c2, di = -(c[3] * s1 + c[4] * s2);
  return 10 * Math.log10(Math.max((nr * nr + ni * ni) / Math.max(dr * dr + di * di, 1e-300), 1e-300));
}
const eqGrid = Array.from({ length: 160 }, (_, i) => 20 * Math.pow(1000, i / 159));
function eqCurve(bands, ch, trim) {
  const cs = (bands || []).filter((b) => b.on && (b.ch === "both" || b.ch === ch)).map((b) => eqCoef(b.type, b.freq, b.q, eqNoGain(b.type) ? 0 : b.gain_db));
  return eqGrid.map((f) => cs.reduce((s, c) => s + eqDb(c, f), 0) + (trim || 0));
}

// ---- plot
function eqPlot(chain, overlay) {
  const W = 760, H = 250, L = 40, R = 10, T = 10, B = 24;
  const l = eqCurve(chain.bands, "left", chain.trim_db), r = eqCurve(chain.bands, "right", chain.trim_db);
  let ov = null;
  if (overlay && overlay.freq && overlay.db) {
    const pts = overlay.freq.map((f, i) => [f, overlay.db[i]]).filter((p) => p[0] >= 20 && p[0] <= 20000);
    const mid = pts.filter((p) => p[0] >= 500 && p[0] <= 2000).map((p) => p[1]).sort((a, b) => a - b);
    const off = mid.length ? mid[Math.floor(mid.length / 2)] : 0;
    ov = pts.map((p) => [p[0], p[1] - off]);
  }
  let lo = Math.min(...l, ...r, ...(ov ? ov.map((p) => p[1]) : [0])), hi = Math.max(...l, ...r, ...(ov ? ov.map((p) => p[1]) : [0]));
  const span = Math.max(12, Math.ceil((Math.max(hi, -lo, 6)) / 6) * 6);
  const ymax = Math.max(hi, 0) > span ? Math.ceil(hi / 6) * 6 : span, ymin = Math.min(lo, 0) < -span ? Math.floor(lo / 6) * 6 : -span;
  const X = (f) => L + (Math.log10(f / 20) / 3) * (W - L - R), Y = (d) => T + (1 - (d - ymin) / (ymax - ymin)) * (H - T - B);
  const path = (xs, ys) => xs.map((f, i) => `${i ? "L" : "M"}${X(f).toFixed(1)},${Y(Math.min(ymax, Math.max(ymin, ys[i]))).toFixed(1)}`).join("");
  const fl = [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000];
  const step = (ymax - ymin) > 36 ? 12 : 6;
  let grid = "";
  for (let d = Math.ceil(ymin / step) * step; d <= ymax; d += step) grid += `<line x1="${L}" x2="${W - R}" y1="${Y(d)}" y2="${Y(d)}" class="${d === 0 ? "zero" : ""}"/><text x="${L - 6}" y="${Y(d) + 4}" text-anchor="end">${d > 0 ? "+" : ""}${d}</text>`;
  for (const f of fl) grid += `<line x1="${X(f)}" x2="${X(f)}" y1="${T}" y2="${H - B}"/><text x="${X(f)}" y="${H - 8}" text-anchor="middle">${f >= 1000 ? f / 1000 + "k" : f}</text>`;
  const same = JSON.stringify(l) === JSON.stringify(r);
  return `<svg class="eq-plot" viewBox="0 0 ${W} ${H}" role="img" aria-label="Frequency response of the Output chain, 20 hertz to 20 kilohertz">
    <g class="eq-grid">${grid}</g>
    ${ov ? `<path class="eq-ov" d="${path(ov.map((p) => p[0]), ov.map((p) => p[1]))}"/>` : ""}
    <path class="eq-r" d="${path(eqGrid, r)}"/>
    <path class="eq-l" d="${path(eqGrid, l)}"/>
  </svg>
  <div class="eq-legend small muted"><span class="k l"></span>${same ? "left and right" : "left"}${same ? "" : ` <span class="k r"></span>right`}${ov ? ` <span class="k o"></span>measurement (level-matched at 0.5–2 kHz)` : ""}</div>`;
}

// ---- page
async function renderEq() {
  $("#main").innerHTML = `<div class="eq">
    ${head("Output chain", "A filter chain on a speaker's output: EQ bands, delay, polarity and trim. It is off until you turn it on. Nothing on this page changes a volume or a speaker level.")}
    <div id="eq-banner"></div>
    <div id="eq-speakers" class="eq-speakers"></div>
    <div id="eq-editor"></div>
    <div id="eq-tap"></div>
    <div id="eq-meas"></div>
  </div>`;
  await eqLoad(true);
  clearInterval(EQ.poll);
  EQ.poll = setInterval(() => {
    if (S.view !== "eq" || !$("#eq-speakers")) { clearInterval(EQ.poll); clearInterval(EQ.jobPoll); return; }
    if (document.visibilityState === "visible" && !EQ.busy && !($("#eq-editor") && $("#eq-editor").contains(document.activeElement))) eqLoad(false);
  }, 4000);
}

async function eqLoad(first) {
  try {
    const [st, mic, job, meas] = await Promise.all([get("/eq"), get("/eq/mic").catch(() => EQ.mic), get("/eq/measure").catch(() => EQ.job), get("/eq/measurements").catch(() => ({ measurements: EQ.meas }))]);
    const oldSel = EQ.sel;
    EQ.st = st; EQ.mic = mic; EQ.job = job; EQ.meas = meas.measurements || [];
    if (!EQ.sel || !st.chains.find((c) => c.id === EQ.sel)) EQ.sel = st.chains.length ? st.chains[0].id : "";
    const ch = st.chains.find((c) => c.id === EQ.sel);
    if (first || oldSel !== EQ.sel || !EQ.draft || EQ.draft.id !== EQ.sel) EQ.draft = ch ? JSON.parse(JSON.stringify(ch)) : null;
    else if (ch) { EQ.draft.state = ch.state; EQ.draft.error = ch.error; }
    eqPaint(first);
  } catch (e) { if (first) fail(e); }
}

function eqState(c) {
  const m = { live: ["ok", "on"], starting: ["gated", "starting…"], error: ["caution", "stopped"], off: ["off", "off"] };
  return m[c.state] || ["off", c.state || "off"];
}

function eqPaint(full) {
  const st = EQ.st; if (!st || !$("#eq-speakers")) return;
  $("#eq-banner").innerHTML = `<div class="risk ${st.processed ? "caution" : ""}">${st.processed
    ? `<b>!</b> A chain is in the audio path now. What you hear is processed; the bit-perfect check shows it as processed. Turn the chain off to go back to the direct path.`
    : `Every output is on its direct path. A chain only joins the path when you turn it on, and turning it off sends the sound straight back.`}</div>`;
  const spk = st.speakers.map((s) => {
    const c = s.chain ? st.chains.find((x) => x.id === s.chain) : null;
    const [cls, lbl] = c ? eqState(c) : ["off", "no chain"];
    return `<div class="card eq-spk ${c && c.id === EQ.sel ? "sel" : ""}">
      <div class="card-head"><h3>${esc(s.label || s.name)}</h3><span class="spacer"></span><span class="badge ${cls}">${esc(lbl)}</span></div>
      <div class="muted small">${esc(s.kind || "")}${s.chosen ? " · chosen for Music" : ""}</div>
      <div class="row" style="margin-top:8px">${c ? `<button class="btn small ${c.id === EQ.sel ? "" : "ghost"}" data-eq-open="${esc(c.id)}">${c.id === EQ.sel ? "Editing" : "Edit"}</button>` : `<button class="btn small ghost" data-eq-new="${esc(s.key)}" data-label="${esc(s.label || s.name)}" ${st.chains.length >= st.limits.max_chains ? "disabled" : ""}>Set up a chain</button>`}</div>
    </div>`;
  }).join("");
  $("#eq-speakers").innerHTML = spk || `<div class="card muted">No speakers are present right now. AirPlay speakers and the DAC show up here when they are.</div>`;
  $$("[data-eq-open]").forEach((b) => b.onclick = () => { EQ.sel = b.dataset.eqOpen; const c = EQ.st.chains.find((x) => x.id === EQ.sel); EQ.draft = JSON.parse(JSON.stringify(c)); eqPaint(true); });
  $$("[data-eq-new]").forEach((b) => b.onclick = () => eqNew(b.dataset.eqNew, b.dataset.label));
  if (full || !$("#eq-editor").firstChild) { eqPaintEditor(); }
  else if (EQ.draft) { const bd = $("#eq-state"); if (bd) { const [cls, lbl] = eqState(EQ.draft); bd.className = `badge ${cls}`; bd.textContent = lbl; } }
  eqPaintTap(); eqPaintMeas();
}

async function eqNew(key, label) {
  let id = (label || key).toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 20) || "chain";
  const used = new Set(EQ.st.chains.map((c) => c.id)); let n = id, i = 2; while (used.has(n)) n = `${id.slice(0, 20)}-${i++}`;
  try { await put(`/eq/outputs/${n}`, { output: key, label: label || n, enabled: false, bands: [], delay_ms: 0, invert: false, trim_db: 0 }); EQ.sel = n; EQ.draft = null; await eqLoad(true); toast("Chain set up, and it is off"); } catch (e) { fail(e); }
}

function eqBandRow(b, i, lim) {
  const opts = EQ_TYPES.map(([v, l]) => `<option value="${v}" ${b.type === v ? "selected" : ""}>${l}</option>`).join("");
  const ng = eqNoGain(b.type);
  return `<tr data-i="${i}" class="${b.on ? "" : "off"}">
    <td><label class="switch"><input type="checkbox" data-f="on" ${b.on ? "checked" : ""} aria-label="Band ${i + 1} on"><span></span></label></td>
    <td><select data-f="type" aria-label="Band ${i + 1} type">${opts}</select></td>
    <td><input class="input mono" data-f="freq" type="number" min="${lim.freq[0]}" max="${lim.freq[1]}" step="1" value="${+b.freq.toFixed(1)}" aria-label="Band ${i + 1} frequency in hertz"></td>
    <td><input class="input mono" data-f="q" type="number" min="${lim.q[0]}" max="${lim.q[1]}" step="0.05" value="${+b.q.toFixed(3)}" aria-label="Band ${i + 1} Q"></td>
    <td><input class="input mono" data-f="gain_db" type="number" min="${lim.gain_db[0]}" max="${lim.gain_db[1]}" step="0.1" value="${+b.gain_db.toFixed(2)}" ${ng ? "disabled" : ""} aria-label="Band ${i + 1} gain in decibels"></td>
    <td><select data-f="ch" aria-label="Band ${i + 1} channel">${[["both", "L+R"], ["left", "Left"], ["right", "Right"]].map(([v, l]) => `<option value="${v}" ${b.ch === v ? "selected" : ""}>${l}</option>`).join("")}</select></td>
    <td><button class="btn ghost small" data-del="${i}" aria-label="Delete band ${i + 1}">×</button></td></tr>`;
}

function eqPaintEditor() {
  const el = $("#eq-editor"), c = EQ.draft, st = EQ.st;
  if (!c) { el.innerHTML = `<div class="card muted">Choose “Set up a chain” on a speaker above. It starts flat and off.</div>`; return; }
  const lim = st.limits, [cls, lbl] = eqState(c);
  const samples = Math.round(c.delay_ms / 1000 * EQ_RATE), cm = (c.delay_ms / 1000 * 343 * 100);
  el.innerHTML = `<div class="card eq-card">
    <div class="card-head"><h3>${esc(c.label || c.id)}</h3><span class="badge ${cls}" id="eq-state">${esc(lbl)}</span><span class="spacer"></span>
      <label class="switch"><input type="checkbox" id="eq-on" ${c.enabled ? "checked" : ""} aria-label="Output chain on"><span></span></label></div>
    ${c.error ? `<div class="risk caution"><b>!</b> ${esc(c.error)}</div>` : ""}
    <div id="eq-plot">${eqPlot(c, EQ.overlay)}</div>
    <div class="tbl-scroll eq-bands"><table><thead><tr><th>On</th><th>Type</th><th>Hz</th><th>Q</th><th>dB</th><th>Channel</th><th></th></tr></thead><tbody id="eq-rows">${c.bands.map((b, i) => eqBandRow(b, i, lim)).join("") || `<tr><td colspan="7" class="empty muted">Flat: no bands yet.</td></tr>`}</tbody></table></div>
    <div class="row" style="margin-top:8px"><button class="btn small" id="eq-add" ${c.bands.length >= lim.max_bands ? "disabled" : ""}>Add a band</button><span class="muted small">${c.bands.length} of ${lim.max_bands} bands</span></div>
    <div class="eq-fields">
      <div class="field"><label for="eq-delay">Delay (ms)</label><input class="input mono" id="eq-delay" type="number" min="0" max="${lim.max_delay_ms}" step="0.01" value="${+c.delay_ms.toFixed(3)}"><span class="muted small" id="eq-delay-note">${samples} samples · ${cm.toFixed(0)} cm of air</span></div>
      <div class="field"><label>Polarity</label><label class="row tight"><span class="switch"><input type="checkbox" id="eq-inv" ${c.invert ? "checked" : ""}><span></span></span><span class="small">Invert</span></label></div>
      <div class="field"><label for="eq-trim">Trim (dB)</label><input class="input mono" id="eq-trim" type="number" min="${lim.trim_db[0]}" max="${lim.trim_db[1]}" step="0.1" value="${+c.trim_db.toFixed(2)}"><span class="muted small">Yours to set. It is a gain in the chain, not a volume.</span></div>
    </div>
    <div class="muted small eq-note">Edits apply when you finish a field. PipeWire restarts a filter when its settings change, so a change while music plays can click once. Change settings with playback paused.</div>
    <div class="row" style="margin-top:10px;flex-wrap:wrap">
      <button class="btn ghost small" id="eq-check">Check</button>
      <button class="btn ghost small" id="eq-import">Import…</button>
      <button class="btn ghost small" id="eq-export">Export</button>
      <button class="btn ghost small" id="eq-flat">Reset to flat</button>
      <span class="spacer"></span>
      <button class="btn ghost small" id="eq-del">Remove this chain</button>
    </div>
    <div id="eq-check-out"></div>
  </div>`;
  eqBindEditor();
}

function eqReadRows() {
  const bands = [];
  $$("#eq-rows tr[data-i]").forEach((tr) => {
    const g = (f) => $(`[data-f=${f}]`, tr);
    bands.push({ type: g("type").value, freq: parseFloat(g("freq").value), q: parseFloat(g("q").value), gain_db: eqNoGain(g("type").value) ? 0 : parseFloat(g("gain_db").value) || 0, ch: g("ch").value, on: g("on").checked });
  });
  return bands;
}

function eqRepaintPlot() { const p = $("#eq-plot"); if (p && EQ.draft) p.innerHTML = eqPlot(EQ.draft, EQ.overlay); }

async function eqSave(note) {
  const c = EQ.draft; if (!c) return;
  EQ.busy = true;
  try {
    const r = await put(`/eq/outputs/${encodeURIComponent(c.id)}`, { output: c.output, label: c.label, enabled: c.enabled, bands: c.bands, delay_ms: c.delay_ms, invert: c.invert, trim_db: c.trim_db });
    EQ.draft = JSON.parse(JSON.stringify(r));
    const i = EQ.st.chains.findIndex((x) => x.id === r.id); if (i >= 0) EQ.st.chains[i] = r;
    if (note) toast(note);
    return r;
  } catch (e) {
    fail(e);
    await eqLoad(true);
  } finally { EQ.busy = false; }
}

function eqBindEditor() {
  const c = EQ.draft;
  const readAll = () => {
    c.bands = eqReadRows();
    c.delay_ms = parseFloat($("#eq-delay").value) || 0; c.invert = $("#eq-inv").checked; c.trim_db = parseFloat($("#eq-trim").value) || 0;
    const s = Math.round(c.delay_ms / 1000 * EQ_RATE); $("#eq-delay-note").textContent = `${s} samples · ${(c.delay_ms / 1000 * 343 * 100).toFixed(0)} cm of air`;
  };
  const committed = async () => { readAll(); eqRepaintPlot(); const r = await eqSave(); if (r) eqPaintEditor(); };
  $$("#eq-rows [data-f], #eq-delay, #eq-inv, #eq-trim").forEach((i) => { i.addEventListener("input", () => { if (i.tagName === "INPUT" && i.type === "number") { readAll(); eqRepaintPlot(); } }); i.addEventListener("change", committed); });
  $$("[data-del]").forEach((b) => b.onclick = async () => { readAll(); c.bands.splice(+b.dataset.del, 1); const r = await eqSave(); if (r) eqPaintEditor(); });
  $("#eq-add").onclick = async () => { readAll(); c.bands.push({ type: "peak", freq: 1000, q: 1, gain_db: 0, ch: "both", on: true }); const r = await eqSave(); if (r) { eqPaintEditor(); const last = $$("#eq-rows tr[data-i]").pop(); if (last) $("[data-f=freq]", last).focus(); } };
  $("#eq-on").onchange = async (e) => {
    const on = e.target.checked;
    if (on && !(await ask("Turn this Output chain on?", `The sound for ${esc(c.label || c.id)} will go through the chain from now on. If music is playing it may click once as the path changes. The speaker's own volume is not touched. Turning it off puts the direct path back.`, "Turn on"))) { e.target.checked = false; return; }
    EQ.busy = true;
    try { const r = await post(`/eq/outputs/${encodeURIComponent(c.id)}/enabled`, { on }); EQ.draft = JSON.parse(JSON.stringify(r)); toast(on ? "Chain on" : "Chain off, direct path restored"); } catch (er) { fail(er); }
    EQ.busy = false; await eqLoad(true);
  };
  $("#eq-flat").onclick = async () => {
    if (!(await ask("Reset to flat?", "Removes every band, the delay, the polarity flip and the trim. If the chain is on, it keeps running as a straight pass-through.", "Reset"))) return;
    try { EQ.draft = await post(`/eq/outputs/${encodeURIComponent(c.id)}/flat`, {}); toast("Flat"); eqPaintEditor(); } catch (e) { fail(e); }
  };
  $("#eq-del").onclick = async () => {
    if (!(await ask("Remove this chain?", "The settings are deleted and the speaker goes back to its direct path.", "Remove"))) return;
    try { await api("DELETE", `/eq/outputs/${encodeURIComponent(c.id)}`); EQ.sel = ""; EQ.draft = null; toast("Chain removed"); await eqLoad(true); } catch (e) { fail(e); }
  };
  $("#eq-check").onclick = async () => {
    try {
      const r = await post(`/eq/outputs/${encodeURIComponent(c.id)}/check`, {});
      $("#eq-check-out").innerHTML = `<ul class="eq-checks">${r.checks.map((k) => `<li class="${k.ok ? "ok" : "bad"}"><b>${k.ok ? "✓" : "✗"}</b> ${esc(k.name)}<span class="muted small"> ${esc(k.detail || "")}</span></li>`).join("")}</ul>`;
    } catch (e) { fail(e); }
  };
  $("#eq-export").onclick = async () => {
    try { const r = await get(`/eq/outputs/${encodeURIComponent(c.id)}/export`); await eqText("Export", "This is the Equalizer APO text format, which REW and AutoEq read too.", r.text, "Close", true); } catch (e) { fail(e); }
  };
  $("#eq-import").onclick = async () => {
    const r = await eqText("Import bands", "Paste Equalizer APO, AutoEq or REW filter text (lines like “Filter 1: ON PK Fc 105 Hz Gain -3.2 dB Q 1.41”). A Preamp line is shown but never applied.", "", "Import", false, true);
    if (!r || !r.text.trim()) return;
    try {
      const x = await post(`/eq/outputs/${encodeURIComponent(c.id)}/import`, { text: r.text, replace: r.replace });
      EQ.draft = JSON.parse(JSON.stringify(x)); eqPaintEditor();
      toast(`Imported ${x.imported} band${x.imported === 1 ? "" : "s"}${x.preamp_note ? ". " + x.preamp_note : ""}`);
    } catch (e) { fail(e); }
  };
}

// A small dialog with a text area: for export (read-only, with Copy) and import (with Replace / Add).
function eqText(title, body, value, ok, readonly, choose) {
  return new Promise((resolve) => {
    const d = document.createElement("dialog"); d.className = "dlg";
    d.innerHTML = `<h3>${esc(title)}</h3><div class="dlg-body"><p>${esc(body)}</p></div>
      <textarea class="input mono eq-text" id="eq-ta" rows="10" aria-label="${esc(title)}" ${readonly ? "readonly" : ""}>${esc(value)}</textarea>
      ${choose ? `<div class="row small" style="margin-top:8px"><label class="row tight"><input type="radio" name="eq-rep" value="1" checked> Replace the bands</label><label class="row tight"><input type="radio" name="eq-rep" value="0"> Add to them</label></div>` : ""}
      <div class="row" style="justify-content:flex-end;margin-top:14px">${readonly ? `<button class="btn ghost" data-x="copy">Copy</button>` : `<button class="btn ghost" data-x="cancel">Cancel</button>`}<button class="btn primary" data-x="ok">${esc(ok)}</button></div>`;
    document.body.appendChild(d);
    const done = (v) => { d.close(); d.remove(); resolve(v); };
    $('[data-x="ok"]', d).onclick = () => done(readonly ? null : { text: $("#eq-ta", d).value, replace: !choose || $('[name="eq-rep"]:checked', d).value === "1" });
    const cp = $('[data-x="copy"]', d); if (cp) cp.onclick = async () => { $("#eq-ta", d).select(); try { await navigator.clipboard.writeText($("#eq-ta", d).value); toast("Copied"); } catch (e) { document.execCommand("copy"); } };
    const cx = $('[data-x="cancel"]', d); if (cx) cx.onclick = () => done(null);
    d.addEventListener("cancel", () => done(null));
    d.showModal(); $("#eq-ta", d).focus();
  });
}

// ---- recorder tap
function eqPaintTap() {
  const st = EQ.st, el = $("#eq-tap"); if (!el || !st) return;
  el.innerHTML = `<div class="card">
    <div class="card-head"><h3>What a take records</h3></div>
    <div class="row"><div class="seg" id="eq-tapseg">${[["source", "Before the chain (the player's own audio)"], ["heard", "After the chain (what you hear)"]].map(([k, l]) => `<button data-tap="${k}" class="${st.tap === k ? "on" : ""}">${l}</button>`).join("")}</div></div>
    <div class="muted small" style="margin-top:6px">The default is before the chain, so a recording is the same with or without an Output chain. “After” records the processed sound for the speaker the player is on. It cannot be changed while a take is recording. Each take notes which one it used.</div>
  </div>`;
  $$("[data-tap]").forEach((b) => b.onclick = async () => { try { await put("/eq/tap", { tap: b.dataset.tap }); EQ.st.tap = b.dataset.tap; eqPaintTap(); toast(b.dataset.tap === "heard" ? "Takes record after the chain" : "Takes record before the chain"); } catch (e) { fail(e); } });
}

// ---- measurement
function eqPaintMeas() {
  const st = EQ.st, m = EQ.mic, el = $("#eq-meas"); if (!el || !st || !m) return;
  if (el.contains(document.activeElement) && document.activeElement.tagName !== "BUTTON") return; // do not repaint under a form being filled in
  const um = (m.mics || []).find((x) => x.umik);
  const cals = m.calibrations || [];
  const j = EQ.job || {};
  const running = j.state === "running";
  const prev = { out: $("#em-out") && $("#em-out").value, ch: $("#em-ch") && $("#em-ch").value, mic: $("#em-mic") && $("#em-mic").value, cal: $("#em-cal") && $("#em-cal").value, pos: $("#em-pos") && $("#em-pos").value, lvl: $("#em-lvl") && $("#em-lvl").value, thr: $("#em-thr") && $("#em-thr").checked };
  const outs = [...st.chains.map((c) => [c.id, `${c.label || c.id} (chain)`]), ...st.speakers.filter((s) => !s.chain).map((s) => [s.name, s.label || s.name])];
  const sel = (v, def) => (prev[v] !== undefined && prev[v] !== null && prev[v] !== "" ? prev[v] : def);
  const recent = running || (j.started_unix && Date.now() / 1000 - j.started_unix < 600);
  const jobHtml = j.state && j.state !== "idle" && recent ? `<div class="risk ${j.state === "error" ? "caution" : ""}" style="margin-top:10px">${
    running ? `<span><b>●</b> Measuring: ${esc(j.phase || "preparing")}… ${j.seconds ? j.seconds.toFixed(0) + " s" : ""} <button class="btn ghost small" id="em-cancel">Cancel</button></span>`
      : j.state === "done" ? `<span>Done. The result is saved below.</span>`
        : j.state === "cancelled" ? `<span>Cancelled.</span>` : `<span><b>!</b> ${esc(j.error || "stopped")}</span>`}</div>` : "";
  const rawEl = $(".eq-cal-raw"), rawTop = rawEl ? rawEl.scrollTop : 0;
  if (EQ.calView && !cals.some((c) => c.id === EQ.calView)) EQ.calView = "";
  const calRows = cals.map((c) => `<tr class="${EQ.calView === c.id ? "sel" : ""}"><td class="mono">${esc(c.id)}</td><td>${esc(c.serial ? eqSerial(c.serial) : "—")}</td><td>${c.orientation === "90deg" ? "90° (ceiling)" : "0° (on axis)"}</td><td>${eqSens(c.sens_db)}</td><td>${c.points} pts, ${eqHz(c.lo_hz)} – ${eqHz(c.hi_hz)}</td><td class="nowrap"><button class="btn ghost small" data-cal-view="${esc(c.id)}" aria-expanded="${EQ.calView === c.id}">${EQ.calView === c.id ? "Close" : "Review"}</button> <button class="btn ghost small" data-cal-del="${esc(c.id)}" aria-label="Remove calibration ${esc(c.id)}">Remove</button></td></tr>`).join("");
  const measRows = EQ.meas.map((x) => `<tr><td>${esc(x.label)}<div class="muted small">${esc(x.created)}${x.position ? " · " + esc(x.position) : ""}${x.through_chain ? " · through the chain" : ""}</div></td><td>${x.snr_db !== undefined && x.snr_db !== null ? x.snr_db.toFixed(0) + " dB SNR" : ""}${x.warnings && x.warnings.length ? `<div class="muted small">${x.warnings.map(esc).join("; ")}</div>` : ""}</td><td>${x.calibration ? `<span class="badge ok">calibrated</span>` : `<span class="badge caution">no calibration</span>`}</td><td class="nowrap"><button class="btn ghost small" data-m-show="${esc(x.id)}">${EQ.overlayId === x.id ? "Hide" : "Show"}</button> <button class="btn ghost small" data-m-del="${esc(x.id)}" aria-label="Delete measurement ${esc(x.label)}">Delete</button></td></tr>`).join("");
  el.innerHTML = `<div class="card eq-meas">
    <div class="card-head"><h3>Measure a speaker</h3><span class="spacer"></span><span class="badge ${um ? "ok" : "off"}">${um ? "UMIK-1 found" : "no UMIK-1"}</span></div>
    <div class="muted small">${um ? esc(um.label) : "Plug in the miniDSP UMIK-1 and it shows up here. Until then you can set everything else up."} ${esc(m.note || "")}</div>
    <div class="lbl" style="margin:14px 0 4px">Microphone calibration</div>
    <div class="muted small">Each UMIK-1 has its own correction file, made by miniDSP for its serial number (printed on the mic and its box, like 722-1506). Fetch it by serial, or import a file you already have. The 0° file is for the mic pointing at a speaker, the 90° file for the mic pointing at the ceiling.</div>
    <div class="eq-cal-get">
      <div class="eq-cal-box">
        <div class="lbl">Fetch a UMIK-1 file by serial</div>
        <div class="row tight"><input class="input mono" id="em-serial" inputmode="numeric" maxlength="9" placeholder="722-1506" aria-label="UMIK-1 serial number" value="${esc(EQ.calSerial)}"><button class="btn small" id="em-fetch" ${EQ.calFetching ? "disabled" : ""}>${EQ.calFetching ? "Fetching…" : "Fetch"}</button></div>
        <div class="small eq-cal-msg ${EQ.calFetchMsg && !EQ.calFetchMsg.ok ? "bad" : "muted"}" role="status">${EQ.calFetchMsg ? (EQ.calFetchMsg.ok ? "" : "<b>!</b> ") + esc(EQ.calFetchMsg.text) : "Downloads the 0° and 90° files from miniDSP. Needs the internet; not used in offline mode."}</div>
      </div>
      <div class="eq-cal-box">
        <div class="lbl">Import a calibration file</div>
        <div class="row tight" style="flex-wrap:wrap"><label class="btn ghost small" for="em-calfile">Choose file…</label><input type="file" id="em-calfile" accept=".txt,.cal,text/plain" hidden><select id="em-orient" aria-label="Angle of the file"><option value="0deg" ${EQ.calOrient === "0deg" ? "selected" : ""}>0° (on axis)</option><option value="90deg" ${EQ.calOrient === "90deg" ? "selected" : ""}>90° (ceiling)</option></select><button class="btn small" id="em-import" ${EQ.calFile ? "" : "disabled"}>Import</button></div>
        <div class="muted small">${EQ.calFile ? "Chosen: <span class=\"mono\">" + esc(EQ.calFile.name) + "</span>. Check the angle, then Import." : "Works without the internet: a .txt file from miniDSP, copied from a computer or USB stick."}</div>
      </div>
    </div>
    ${cals.length ? `<table><thead><tr><th>File</th><th>Serial</th><th>Angle</th><th>Sensitivity</th><th>Contents</th><th></th></tr></thead><tbody>${calRows}</tbody></table>` : `<div class="risk"><span>No calibration yet. A measurement without one is shown as uncalibrated.</span></div>`}
    <div id="em-calview"></div>
    <div class="lbl" style="margin:16px 0 4px">Sweep</div>
    <div class="eq-form">
      <div class="field"><label for="em-out">Speaker</label><select id="em-out">${outs.map(([v, l]) => `<option value="${esc(v)}" ${sel("out", EQ.sel) === v ? "selected" : ""}>${esc(l)}</option>`).join("") || `<option value="">none present</option>`}</select></div>
      <div class="field"><label for="em-ch">Channel</label><select id="em-ch">${[["left", "Left"], ["right", "Right"], ["both", "Both"]].map(([v, l]) => `<option value="${v}" ${sel("ch", "left") === v ? "selected" : ""}>${l}</option>`).join("")}</select></div>
      <div class="field"><label for="em-mic">Microphone</label><select id="em-mic">${(m.mics || []).map((x) => `<option value="${esc(x.name)}" ${sel("mic", um ? um.name : "") === x.name ? "selected" : ""}>${esc(x.label)}${x.umik ? "" : " (not for response)"}</option>`).join("") || `<option value="">none found</option>`}</select></div>
      <div class="field"><label for="em-cal">Calibration</label><select id="em-cal"><option value="">None</option>${cals.map((c) => `<option value="${esc(c.id)}" ${sel("cal", cals.length === 1 ? cals[0].id : "") === c.id ? "selected" : ""}>${esc(c.id)}</option>`).join("")}</select></div>
      <div class="field"><label for="em-pos">Position (a note)</label><input class="input" id="em-pos" value="${esc(sel("pos", ""))}" placeholder="e.g. listening seat"></div>
      <div class="field"><label for="em-lvl">Sweep level (dBFS in the file)</label><input class="input mono" id="em-lvl" type="number" min="-50" max="-12" step="1" value="${esc(sel("lvl", "-24"))}"></div>
    </div>
    <div class="row" style="margin-top:6px"><label class="row tight small"><input type="checkbox" id="em-thr" ${prev.thr ? "checked" : ""}> Play through the Output chain (to check a correction; the chain must be on)</label></div>
    <div class="row" style="margin-top:10px"><button class="btn primary" id="em-go" ${running || !outs.length || !(m.mics || []).length ? "disabled" : ""}>Measure</button><span class="muted small">About 11 seconds. Music and Spoken must be stopped.</span></div>
    ${jobHtml}
    <div class="lbl" style="margin:16px 0 4px">Saved measurements</div>
    ${EQ.meas.length ? `<table><tbody>${measRows}</tbody></table>` : `<div class="muted small">None yet. A measurement is saved after each sweep and can be drawn over the curve above.</div>`}
    <div class="muted small" style="margin-top:8px">Correction suggestions, a guided multi-position flow and per-speaker results come in later stages; this stage captures and shows the response.</div>
  </div>`;
  $("#em-serial").oninput = (e) => { EQ.calSerial = e.target.value; };
  $("#em-serial").onkeydown = (e) => { if (e.key === "Enter") { e.preventDefault(); eqCalFetch(); } };
  $("#em-fetch").onclick = eqCalFetch;
  $("#em-orient").onchange = (e) => { EQ.calOrient = e.target.value; };
  $("#em-calfile").onchange = (e) => {
    const f = e.target.files[0]; EQ.calFile = f || null;
    if (f) EQ.calOrient = /90/.test(f.name) ? "90deg" : "0deg";
    eqBlur(); eqPaintMeas();
  };
  $("#em-import").onclick = async () => {
    const f = EQ.calFile; if (!f) return;
    try {
      const r = await post("/eq/calibration", { text: await f.text(), orientation: EQ.calOrient });
      EQ.calFile = null; toast(`Calibration ${r.id || ""} imported`);
      EQ.mic = await get("/eq/mic"); delete EQ.calData[r.id]; EQ.calView = r.id; await eqCalLoad(r.id);
    } catch (er) { fail(er); }
    eqBlur(); eqPaintMeas();
  };
  $$("[data-cal-view]").forEach((b) => b.onclick = async () => {
    const id = b.dataset.calView;
    if (EQ.calView === id) { EQ.calView = ""; eqPaintMeas(); return; }
    EQ.calView = id; eqPaintMeas();
    try { await eqCalLoad(id); } catch (e) { fail(e); EQ.calView = ""; }
    eqPaintMeas();
  });
  $$("[data-cal-del]").forEach((b) => b.onclick = async () => { if (!(await ask("Remove this calibration file?", "The measurements already saved keep their result. You can fetch or import the file again.", "Remove"))) return; try { const id = b.dataset.calDel; await api("DELETE", `/eq/calibration/${encodeURIComponent(id)}`); delete EQ.calData[id]; if (EQ.calView === id) EQ.calView = ""; EQ.mic = await get("/eq/mic"); eqPaintMeas(); } catch (e) { fail(e); } });
  eqCalView();
  const rawNew = $(".eq-cal-raw"); if (rawNew) rawNew.scrollTop = rawTop;
  $$("[data-m-del]").forEach((b) => b.onclick = async () => { if (!(await ask("Delete this measurement?", "It is removed from the Base.", "Delete"))) return; try { await api("DELETE", `/eq/measurements/${encodeURIComponent(b.dataset.mDel)}`); if (EQ.overlayId === b.dataset.mDel) { EQ.overlay = null; EQ.overlayId = ""; eqRepaintPlot(); } await eqLoad(false); } catch (e) { fail(e); } });
  $$("[data-m-show]").forEach((b) => b.onclick = async () => {
    if (EQ.overlayId === b.dataset.mShow) { EQ.overlay = null; EQ.overlayId = ""; } else { try { EQ.overlay = await get(`/eq/measurements/${encodeURIComponent(b.dataset.mShow)}`); EQ.overlayId = b.dataset.mShow; } catch (e) { fail(e); return; } }
    eqRepaintPlot(); eqPaintMeas();
  });
  const cancel = $("#em-cancel"); if (cancel) cancel.onclick = async () => { try { await post("/eq/measure/cancel", {}); } catch (e) { fail(e); } };
  $("#em-go").onclick = async () => {
    const out = $("#em-out").value, lvl = parseFloat($("#em-lvl").value);
    const label = $("#em-out").selectedOptions[0] ? $("#em-out").selectedOptions[0].textContent : out;
    if (!(await ask("Play the sweep?", `A sweep of about 11 seconds will play on ${esc(label)} (${esc($("#em-ch").value)}) at ${lvl} dBFS in the file. How loud it is depends on the speaker's own volume, which you set: nothing here changes it. If you are unsure, set the volume low first. Stop music before you start.`, "Play the sweep"))) return;
    try {
      EQ.job = await post("/eq/measure", { output: out, mic: $("#em-mic").value, channel: $("#em-ch").value, calibration: $("#em-cal").value, position: $("#em-pos").value.trim(), level_dbfs: lvl, through_chain: $("#em-thr").checked, confirm: true });
      eqPaintMeas(); eqJobPoll();
    } catch (e) { fail(e); }
  };
  if (running) eqJobPoll();
}

// ---- microphone calibration: fetch by serial, review
function eqBlur() { const a = document.activeElement; if (a && a.blur) a.blur(); }
function eqSerial(s) { return /^\d{7}$/.test(s) ? `${s.slice(0, 3)}-${s.slice(3)}` : s; }
function eqSens(v) { return v === null || v === undefined ? "—" : `${v > 0 ? "+" : ""}${v.toFixed(3)} dB`; }
function eqHz(f) { return f >= 1000 ? `${+(f / 1000).toFixed(f % 1000 ? 1 : 0)} kHz` : `${+f.toFixed(f < 100 && f % 1 ? 1 : 0)} Hz`; }
async function eqCalLoad(id) { if (!EQ.calData[id]) EQ.calData[id] = await get(`/eq/calibration/${encodeURIComponent(id)}`); return EQ.calData[id]; }
async function eqCalFetch() {
  const d = (EQ.calSerial || "").replace(/[\s-]/g, "");
  if (!/^\d{7}$/.test(d)) { EQ.calFetchMsg = { ok: false, text: "A UMIK-1 serial number is 7 digits, like 722-1506 (printed on the mic and its box)." }; eqBlur(); eqPaintMeas(); return; }
  EQ.calFetching = true; EQ.calFetchMsg = { ok: true, text: `Downloading the files for ${eqSerial(d)} from miniDSP…` }; eqBlur(); eqPaintMeas();
  try {
    const r = await post("/eq/calibration/fetch", { serial: d });
    const ids = (r.imported || []).map((x) => x.id);
    ids.forEach((i) => delete EQ.calData[i]);
    EQ.calFetchMsg = { ok: true, text: `Imported ${ids.join(" and ")} from miniDSP.` + ((r.warnings || []).length ? " " + r.warnings.join("; ") : "") };
    EQ.mic = await get("/eq/mic");
    if (ids[0]) { EQ.calView = ids[0]; await eqCalLoad(ids[0]); }
  } catch (e) { EQ.calFetchMsg = { ok: false, text: (e && e.message) || String(e) }; }
  EQ.calFetching = false; eqPaintMeas();
}
function eqCalTwin(c) { return c && c.serial ? `${c.serial.toLowerCase()}-${c.orientation === "90deg" ? "0deg" : "90deg"}` : ""; }
function eqCalPlot(c, twin) {
  const W = 760, H = 220, L = 40, R = 10, T = 10, B = 24;
  const pts = (x) => x.points.filter((p) => p[0] >= 20 && p[0] <= 20000);
  const a = pts(c), b = twin ? pts(twin) : null;
  const m = Math.max(3, ...[...a, ...(b || [])].map((p) => Math.abs(p[1])));
  const step = m > 12 ? 6 : m > 6 ? 3 : 1, span = Math.ceil(m / step) * step + (m % step === 0 ? step : 0);
  const ymin = -span, ymax = span;
  const X = (f) => L + (Math.log10(f / 20) / 3) * (W - L - R), Y = (d) => T + (1 - (d - ymin) / (ymax - ymin)) * (H - T - B);
  const path = (ps) => ps.map((p, i) => `${i ? "L" : "M"}${X(p[0]).toFixed(1)},${Y(p[1]).toFixed(1)}`).join("");
  let grid = "";
  for (let d = ymin; d <= ymax; d += step) grid += `<line x1="${L}" x2="${W - R}" y1="${Y(d)}" y2="${Y(d)}" class="${d === 0 ? "zero" : ""}"/><text x="${L - 6}" y="${Y(d) + 4}" text-anchor="end">${d > 0 ? "+" : ""}${d}</text>`;
  for (const f of [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000]) grid += `<line x1="${X(f)}" x2="${X(f)}" y1="${T}" y2="${H - B}"/><text x="${X(f)}" y="${H - 8}" text-anchor="middle">${f >= 1000 ? f / 1000 + "k" : f}</text>`;
  const an = (x) => (x.orientation === "90deg" ? "90°" : "0°");
  return `<svg class="eq-plot" viewBox="0 0 ${W} ${H}" role="img" aria-label="Calibration curve of ${esc(c.id)}, 20 hertz to 20 kilohertz, decibels">
    <g class="eq-grid">${grid}</g>
    ${b ? `<path class="eq-r" d="${path(b)}"/>` : ""}
    <path class="eq-l" d="${path(a)}"/>
  </svg>
  <div class="eq-legend small muted"><span class="k l"></span>${an(c)} file (the mic's own deviation, dB)${b ? ` <span class="k r"></span>${an(twin)} file` : ""}</div>`;
}
function eqCalView() {
  const el = $("#em-calview"); if (!el) return;
  const id = EQ.calView, c = id && EQ.calData[id];
  if (!id) { el.innerHTML = ""; return; }
  if (!c) { el.innerHTML = `<div class="muted small" style="margin-top:8px">Loading ${esc(id)}…</div>`; return; }
  const twinId = eqCalTwin(c), twinOk = (EQ.mic.calibrations || []).some((x) => x.id === twinId);
  const twin = EQ.calCmp && twinOk ? EQ.calData[twinId] : null;
  const stat = (k, v) => `<div><span class="lbl">${k}</span><b>${v}</b></div>`;
  const rows = c.points.map((p) => `<tr><td>${p[0].toFixed(3)}</td><td>${p[1] > 0 ? "+" : ""}${p[1].toFixed(3)}</td></tr>`).join("");
  el.innerHTML = `<div class="eq-cal-view">
    <div class="card-head"><h4>Review ${esc(c.id)}</h4><span class="spacer"></span>${twinOk ? `<label class="row tight small"><input type="checkbox" id="em-cmp" ${EQ.calCmp ? "checked" : ""}> Compare with the ${c.angle === 90 ? "0°" : "90°"} file</label>` : ""}</div>
    <div class="eq-cal-stats">
      ${stat("Serial", esc(c.serial ? eqSerial(c.serial) : "not in the file"))}
      ${stat("Angle", c.angle === 90 ? "90° (ceiling)" : "0° (on axis)")}
      ${stat("Sensitivity", eqSens(c.sensitivity_db))}
      ${stat("Range", `${eqHz(c.min_hz)} – ${eqHz(c.max_hz)}`)}
      ${stat("Correction", `${c.min_db > 0 ? "+" : ""}${c.min_db.toFixed(2)} to ${c.max_db > 0 ? "+" : ""}${c.max_db.toFixed(2)} dB`)}
      ${stat("Points", c.point_count)}
    </div>
    ${eqCalPlot(c, twin)}
    <details id="em-raw" ${EQ.calRaw ? "open" : ""}><summary class="small">Raw data: ${c.point_count} points</summary><div class="eq-cal-raw"><table class="mono small"><thead><tr><th>Frequency (Hz)</th><th>Correction (dB)</th></tr></thead><tbody>${rows}</tbody></table></div></details>
    ${(c.header || []).length ? `<div class="muted small mono" style="margin-top:6px">File header: ${c.header.map(esc).join(" ")}</div>` : ""}
    <div class="muted small" style="margin-top:6px">This curve describes the microphone itself. Trillium Base subtracts it from every measurement made with this file; it changes nothing in what you hear.</div>
  </div>`;
  const cmp = $("#em-cmp");
  if (cmp) cmp.onchange = async () => { EQ.calCmp = cmp.checked; if (EQ.calCmp) { try { await eqCalLoad(twinId); } catch (e) { fail(e); EQ.calCmp = false; } } eqBlur(); eqCalView(); };
  const raw = $("#em-raw"); if (raw) raw.ontoggle = () => { EQ.calRaw = raw.open; };
}

function eqJobPoll() {
  clearInterval(EQ.jobPoll);
  EQ.jobPoll = setInterval(async () => {
    if (S.view !== "eq" || !$("#eq-meas")) { clearInterval(EQ.jobPoll); return; }
    try {
      const j = await get("/eq/measure"); const was = EQ.job && EQ.job.state;
      EQ.job = j;
      if (j.state !== "running") { clearInterval(EQ.jobPoll); const meas = await get("/eq/measurements").catch(() => null); if (meas) EQ.meas = meas.measurements || []; if (was === "running") toast(j.state === "done" ? "Measurement saved" : j.state === "cancelled" ? "Measurement cancelled" : `Measurement stopped: ${j.error || ""}`, j.state === "error"); }
      eqPaintMeas();
    } catch (e) { /* next tick */ }
  }, 1000);
}

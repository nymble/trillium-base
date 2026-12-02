// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Trillium Console: Firmware page. Boards on USB with their installed and latest
// firmware, Upgrade / Restore with a confirmation, live progress, images and backups.
// Everything goes through /api/v1/firmware/* (the tbase-firmware crate); nothing here
// writes a board's flash without the confirm dialog. Loaded before app.js; uses its helpers.
"use strict";

const FW = { data: null, sig: "", poll: 0, busy: false };

const fwStatus = (st) => {
  const s = st || {};
  switch (s.state) {
    case "current": return ["ok", `Up to date`];
    case "update_available": return ["gated", `Update available`];
    case "newer_than_available": return ["info", `Newer than the images here`];
    case "no_image": return ["off", `No image fetched yet`];
    default: return ["off", `Version unknown`];
  }
};
const fwTime = (secs) => secs ? new Date(secs * 1000).toLocaleString([], { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }) : "";

async function renderFirmware() {
  $("#main").innerHTML = `<div class="fw">
    ${head("Firmware", "Update the boards plugged into this Base. Nothing is written without your confirmation, and the current firmware is backed up first.", `<button class="btn ghost small" id="fw-refresh" type="button">Check for updates</button>`)}
    <div id="fw-job"></div>
    <div id="fw-boards" class="fw-boards"><div class="card fw-empty">Looking for boards…</div></div>
    <div id="fw-store"></div>
  </div>`;
  $("#fw-refresh").onclick = async () => {
    const b = $("#fw-refresh"); b.disabled = true;
    try { FW.data = await get("/firmware/boards?refresh=1"); FW.sig = ""; fwPaint(); toast(FW.data.release && FW.data.release.tag ? `Latest published release: ${FW.data.release.tag}` : "Checked"); } catch (e) { fail(e); }
    b.disabled = false;
  };
  FW.sig = "";
  await fwLoad();
  clearInterval(FW.poll);
  let n = 0;
  FW.poll = setInterval(() => {
    if (S.view !== "firmware" || !$("#fw-boards")) { clearInterval(FW.poll); return; }
    const running = FW.data && FW.data.job && FW.data.job.running;
    if (running) fwJob(); else if (++n % 4 === 0 && document.visibilityState === "visible") fwLoad();
  }, 1000);
}

async function fwLoad() {
  try { FW.data = await get("/firmware/boards"); fwPaint(); } catch (e) { $("#fw-boards").innerHTML = `<div class="card fw-empty">${esc(e.message || e)}</div>`; }
}

async function fwJob() {
  try {
    const j = await get("/firmware/job");
    const was = FW.data.job && FW.data.job.running;
    FW.data.job = j;
    fwPaintJob();
    if (was && j && !j.running) {
      if (j.error) toast(`Firmware: stopped. ${j.error}`, true);
      else if (j.outcome) toast(j.outcome.ok ? `Firmware ${j.outcome.after} is running` : "Finished with problems: see the steps", !j.outcome.ok);
      fwLoad();
    }
  } catch (e) { /* next tick */ }
}

function fwPaint() {
  const d = FW.data || {};
  const sig = JSON.stringify([d.boards, d.images, d.backups, d.release, d.gh]);
  fwPaintJob();
  if (sig === FW.sig) return;
  FW.sig = sig;
  const boards = d.boards || [];
  $("#fw-boards").innerHTML = boards.length ? boards.map(fwBoardCard).join("") : `<div class="card fw-empty">No Trillium board on USB. Plug one in and it appears here with its firmware version.</div>`;
  $$("[data-fw-up]").forEach((b) => b.onclick = () => fwStart({ port: b.dataset.port, image: b.dataset.fwUp }));
  $$("[data-fw-pick]").forEach((b) => b.onclick = () => fwPick(b.dataset.port));
  $$("[data-fw-restore]").forEach((b) => b.onclick = () => fwStart({ port: b.dataset.port, restore: true, backup: b.dataset.fwRestore }));
  $("#fw-store").innerHTML = fwStore(d);
  fwBindStore();
}

function fwBoardCard(f) {
  const [cls, label] = fwStatus(f.status);
  const busy = FW.data.job && FW.data.job.running;
  const backups = (FW.data.backups || []).filter((b) => b.restorable && b.meta.board === f.board);
  const imgs = (FW.data.images || []).filter((i) => i.report.ok && i.board === f.board);
  let actions = "";
  if (f.flashable) {
    const up = f.status && f.status.state === "update_available" && f.latest_image;
    actions = `<div class="row">
      ${up ? `<button class="btn primary small" data-fw-up="${esc(f.latest_image)}" data-port="${esc(f.port)}" ${busy ? "disabled" : ""}>Upgrade to ${esc(f.latest)}</button>` : ""}
      ${imgs.length ? `<button class="btn ghost small" data-fw-pick data-port="${esc(f.port)}" ${busy ? "disabled" : ""}>Install an image…</button>` : ""}
      ${backups.length ? `<button class="btn ghost small" data-fw-restore="${esc(backups[0].id)}" data-port="${esc(f.port)}" ${busy ? "disabled" : ""} title="Backup ${esc(backups[0].id)}">Restore previous${backups[0].meta.version ? " (" + esc(backups[0].meta.version) + ")" : ""}</button>` : ""}
    </div>`;
  }
  const why = !f.flashable
    ? `<div class="fw-why"><span class="badge off">read-only</span> ${esc(f.reason || "")}</div>`
    : f.mode === "bootloader"
      ? `<div class="fw-why"><span class="badge caution">bootloader</span> In its UF2 bootloader now: installing writes straight to it.</div>`
      : !f.can_enter_bootloader
        ? `<div class="fw-why"><span class="badge caution">manual step</span> ${esc(f.manual_bootloader)}</div>`
        : "";
  return `<div class="card fw-board">
    <div class="card-head"><h3>${esc(f.label)}</h3><span class="spacer"></span><span class="badge ${f.flashable ? cls : "off"}">${esc(f.flashable ? label : "read-only")}</span></div>
    <div class="fw-id">USB ${esc(f.port)} · ${esc(f.usb_id)} · ${esc(f.product || "—")}${f.manufacturer ? " · " + esc(f.manufacturer) : ""}${f.serial ? " · " + esc(f.serial) : ""}</div>
    <div class="fw-ver">
      <div><div class="k">Installed</div><div class="v">${esc(f.installed || "—")}</div></div>
      <div><div class="k">Latest here</div><div class="v">${esc(f.latest || "—")}</div></div>
    </div>
    ${why}${actions}
  </div>`;
}

function fwPaintJob() {
  const el = $("#fw-job");
  if (!el) return;
  const j = FW.data && FW.data.job;
  if (!j || !j.id) { el.innerHTML = ""; return; }
  const p = j.plan || {};
  const state = j.running ? `<span class="badge gated">${esc(j.step)}…</span>` : j.error ? `<span class="badge caution">stopped</span>` : j.outcome && j.outcome.ok ? `<span class="badge ok">done</span>` : `<span class="badge caution">check</span>`;
  const lines = (j.log || []).map((l) => `<li><span class="t">${esc(new Date(l[0] * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" }))}</span><span class="s">${esc(l[1])}</span><span>${esc(l[2])}</span></li>`).join("");
  const result = j.running ? `<div class="muted small" style="margin-top:8px">Keep the board plugged in. This takes under a minute.</div>`
    : j.error ? `<div class="fw-why">${esc(j.error)}</div>`
    : j.outcome ? `<div class="fw-why">${j.outcome.ok ? "Running" : "Board reports"} <span class="mono">${esc(j.outcome.after || "?")}</span> (was <span class="mono">${esc(j.outcome.before || "?")}</span>). Backup <span class="mono">${esc(j.outcome.backup || "—")}</span>.</div>` : "";
  el.innerHTML = `<div class="card"><div class="card-head"><h3>${j.kind === "restore" ? "Restore" : "Update"}: ${esc(p.label || "")} on USB ${esc(p.port || "")}</h3><span class="spacer"></span>${state}</div>
    <div class="muted small">${esc(p.installed || "?")} → ${esc(p.image_version || "?")} · ${esc(p.image || "")}${j.finished ? " · finished " + esc(fwTime(j.finished)) : ""}</div>
    <ul class="fw-steps">${lines}</ul>${result}</div>`;
}

async function fwPick(port) {
  const imgs = (FW.data.images || []).filter((i) => i.report.ok);
  const body = `<p>Choose a stored image for the board on USB ${esc(port)}.</p><select class="input" id="fw-pick-sel" style="width:100%">${imgs.map((i) => `<option value="${esc(i.name)}">${esc(i.version || "?")} · ${esc(i.name)}</option>`).join("")}</select>
    <label class="row small" style="margin-top:10px"><input type="checkbox" id="fw-pick-down"> Allow installing an older version</label>`;
  const p = dialog({ title: "Install an image", body, ok: "Next" });
  const sel = $("#fw-pick-sel"), down = $("#fw-pick-down");
  let pick = null;
  if (sel) sel.onchange = () => { pick = sel.value; };
  const v = await p;
  if (v === null) return;
  fwStart({ port, image: pick || (imgs[0] && imgs[0].name) || "", allow_downgrade: !!(down && down.checked) });
}

async function fwStart(req) {
  if (FW.busy) return;
  FW.busy = true;
  try {
    const plan = await post("/firmware/plan", req);
    const steps = (plan.steps || []).map((s) => `<li>${esc(s)}</li>`).join("");
    const notes = (plan.warnings || []).map((w) => `<div class="note">${esc(w)}</div>`).join("");
    const what = req.restore ? "Restore" : "Install";
    const body = `<div class="fw-plan"><p><b>${esc(plan.label)}</b> on USB <span class="mono">${esc(plan.port)}</span>: <span class="mono">${esc(plan.installed || "?")}</span> → <span class="mono">${esc(plan.image_version || "?")}</span>${plan.downgrade ? " (older)" : ""}</p>
      <p class="muted small mono">${esc(plan.image)} · sha256 ${esc(plan.sha256.slice(0, 16))}…</p><ol>${steps}</ol>${notes}
      <p style="margin-top:10px">This writes the board's flash. Type <b>${what.toLowerCase()}</b> to go ahead.</p></div>`;
    const ok = await dialog({ title: `${what} firmware?`, body, typed: what.toLowerCase(), ok: what });
    if (ok === null) return;
    FW.data.job = await post("/firmware/flash", { ...req, confirm: plan.confirm_code });
    fwPaintJob();
    FW.sig = ""; fwPaint();
  } catch (e) { fail(e); } finally { FW.busy = false; }
}

function fwStore(d) {
  const imgs = (d.images || []).map((i) => `<tr><td class="mono">${esc(i.name)}</td><td class="mono">${esc(i.version || "?")}</td><td>${i.report.ok ? '<span class="badge ok">valid</span>' : `<span class="badge caution">refused</span> <span class="muted small">${esc(i.report.problem || "")}</span>`}</td><td class="muted small">${esc((i.manifest && i.manifest.source) || "")}${i.manifest && i.manifest.added ? " · " + esc(fwTime(i.manifest.added)) : ""}</td></tr>`).join("");
  const bks = (d.backups || []).map((b) => `<tr><td class="mono">${esc(b.id)}</td><td class="mono">${esc(b.meta.version || "?")}</td><td>${b.restorable ? '<span class="badge ok">restorable</span>' : `<span class="badge off">${esc(b.problem || "not restorable")}</span>`}</td><td class="muted small">${esc(b.meta.replaced_by ? "replaced by " + b.meta.replaced_by : b.meta.note || "")}</td></tr>`).join("");
  const rel = d.release && d.release.tag ? `${esc(d.release.tag)}${d.release.asset ? " · " + esc(d.release.asset.name) : ""}` : "not checked";
  const allow = (d.allow_list || []).map((b) => `<tr><td>${esc(b.label)}</td><td class="mono small">${esc((b.usb_ids || []).join(", "))}${b.bootloader_usb_ids && b.bootloader_usb_ids.length ? " · boot " + esc(b.bootloader_usb_ids.join(", ")) : ""}</td><td>${b.flashable ? '<span class="badge ok">flashable</span>' : '<span class="badge off">read-only</span>'}</td><td class="muted small">${esc(b.board_id || b.note || "")}</td></tr>`).join("");
  return `<div class="card">
      <div class="card-head"><h3>Images on the Base</h3><span class="spacer"></span><span class="muted small">Latest release: ${rel}</span></div>
      ${imgs ? `<div class="tbl-scroll"><table><thead><tr><th>Image</th><th>Version</th><th>Check</th><th>Source</th></tr></thead><tbody>${imgs}</tbody></table></div>` : '<div class="muted">No images yet.</div>'}
      <div class="row" style="margin-top:10px">
        <button class="btn small ghost" id="fw-get-ci" ${d.gh ? "" : "disabled"} title="${d.gh ? "Latest successful CI build on main" : "Needs the GitHub CLI on the Base; run scripts/fetch-firmware.sh on the Mac instead"}">Get latest CI build</button>
        <button class="btn small ghost" id="fw-get-rel">Get latest release</button>
        <label class="btn small ghost">Upload a .uf2…<input type="file" accept=".uf2" id="fw-upload" hidden></label>
      </div>
      <div class="muted small" style="margin-top:8px">Every image is checked before it is kept: application window only, the board's chip family, never a bootloader image.${d.gh ? "" : " CI builds: <span class=\"mono\">scripts/fetch-firmware.sh</span> on a machine with <span class=\"mono\">gh</span> copies the latest build here."}</div>
    </div>
    <div class="card">
      <div class="card-head"><h3>Backups</h3></div>
      ${bks ? `<div class="tbl-scroll"><table><thead><tr><th>Backup</th><th>Was running</th><th>Restore</th><th></th></tr></thead><tbody>${bks}</tbody></table></div>` : '<div class="muted">None yet. One is taken automatically before every update.</div>'}
    </div>
    <details class="card"><summary class="muted">Allowed boards and command line</summary>
      <div class="tbl-scroll" style="margin-top:8px"><table><thead><tr><th>Board</th><th>USB ids</th><th></th><th>Bootloader Board-ID</th></tr></thead><tbody>${allow}</tbody></table></div>
      <div class="muted small" style="margin-top:8px">Allow-list: <span class="mono">${esc((d.config && d.config.path) || "")}</span>${d.config && d.config.custom ? "" : " (not present: built-in list)"}${d.config && d.config.crosscheck ? ` · second check with <span class="mono">${esc(d.config.crosscheck)}</span>` : ""}.</div>
      <pre class="mono small" style="margin-top:8px;white-space:pre-wrap">trillium-base firmware list
trillium-base firmware fetch --file FILE.uf2 --version X.Y.Z
trillium-base firmware flash latest --dry-run
trillium-base firmware flash latest --yes
trillium-base firmware restore --yes</pre>
    </details>`;
}

function fwBindStore() {
  const ci = $("#fw-get-ci"), rel = $("#fw-get-rel"), up = $("#fw-upload");
  const fetchFrom = async (b, source) => { b.disabled = true; try { const i = await post("/firmware/fetch", { source }); toast(`Stored ${i.name} (${i.version || "version unknown"})`); FW.sig = ""; await fwLoad(); } catch (e) { fail(e); } b.disabled = false; };
  if (ci) ci.onclick = () => fetchFrom(ci, "ci");
  if (rel) rel.onclick = () => fetchFrom(rel, "release");
  if (up) up.onchange = async () => {
    const file = up.files[0]; if (!file) return;
    try {
      const r = await fetch(`${API}/firmware/upload?name=${encodeURIComponent(file.name)}`, { method: "POST", headers: { "Authorization": "Bearer " + S.token, "Content-Type": "application/octet-stream" }, body: await file.arrayBuffer() });
      const j = await r.json(); if (!r.ok) throw new Error(j.error || r.statusText);
      toast(`Stored ${j.name} (${j.version || "version unknown"})`); FW.sig = ""; await fwLoad();
    } catch (e) { fail(e); }
  };
}

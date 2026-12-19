// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
// Pods: curated sets of films, books and spoken word (pod schema v0.3.1). A console app: it is
// loaded by the console's app registry (manifest etc/trillium/apps.d/pods.toml) and talks only
// to its own read-only API under /pods. It never fills, evicts, downloads or writes anything.
(() => {
"use strict";

const PODS = { list: null, detail: {}, today: "" };
const VIEWS = { list: "List", shelf: "Shelf", "poster-wall": "Poster wall", "series-browser": "Series browser", "stills-gallery": "Stills gallery", grid: "Grid", table: "Table" };
const LAYOUTS = [["", "As hinted"], ["list", "List"], ["sections", "Sections"], ["topics", "Topics"]];
const enc = encodeURIComponent;
const E = (s) => esc(s);
const day = (t) => (t ? String(t).slice(0, 10) : "");
const sz = (b) => b == null ? "" : b >= 1073741824 ? (b / 1073741824).toFixed(1) + " GB" : b >= 1048576 ? Math.round(b / 1048576) + " MB" : Math.round(b / 1024) + " KB";
const words = (s) => (s ? String(s).replace(/-/g, " ") : "");
const badge = (text, cls = "", title = "") => text ? `<span class="badge ${cls}"${title ? ` title="${E(title)}"` : ""}>${E(text)}</span>` : "";
const q = () => (PODS.today ? "?today=" + enc(PODS.today) : "");

// ------------------------------------------------------------------ badges
const STATE_CLS = { verified: "ok", present: "ok", partial: "caution", linked: "info", wanted: "off" };
const HELD = { yes: "held locally", "cold-only": "held on cold storage only", no: "not held locally" };
function stateBadges(c) {
  let h = badge(c.state ? words(c.state) : "no state", STATE_CLS[c.state] || "");
  if (c.held) h += badge(HELD[c.held] || "held: " + c.held, c.held === "no" ? "off" : "");
  if (c.availability) h += badge(c.availability, "info pods-ia");
  if (c.reference) h += badge("reference", "", "Listed here; its home is another pod");
  return h;
}
const ARCHIVE_CLS = { backed_up: "ok", recheck_due: "caution", copy_changed: "clip", not_yet_rechecked: "caution", not_linked: "" };
function archiveBadge(a) {
  if (!a || a.status === "not_linked") return "";
  const when = a.checked_at ? " · checked " + day(a.checked_at) : "";
  return badge((a.label || words(a.status)) + when, ARCHIVE_CLS[a.status] || "",
    `archive.org${a.identifier ? " " + a.identifier : ""}: counts as a backup while the checksums match and it was re-checked within ${a.reverify_days} days`);
}
function keepBadge(c) {
  const src = c.keep_source && c.keep_source !== "default" ? " (from " + c.keep_source + ")" : " (default)";
  let h = badge("keep: " + c.keep, c.keep === "pinned" ? "gated" : "", "Effective keep" + src);
  if (c.normal_without_local_copy) h += badge("no local copy is normal", "ok", "keep is none and the archive.org copy counts as the backup");
  return h;
}

// ------------------------------------------------------------------ narrative, topics
function narrative(list) {
  if (!list || !list.length) return "";
  return list.map((n) => `<figure class="pods-narr${n.preferred ? " pref" : ""}">
    <figcaption><span class="badge caution">narrative, not fact</span> ${E(n.title || n.source)}${n.preferred && list.length > 1 ? ' <span class="muted small">· preferred source</span>' : ""}</figcaption>
    <blockquote>${E(n.excerpt)}</blockquote>
    <div class="pods-attr">${n.url ? `<a href="${E(n.url)}" target="_blank" rel="noopener noreferrer">${E(n.attribution)}</a>` : E(n.attribution)}${n.licence ? ` <span class="muted">· ${E(n.licence)}</span>` : ""}</div>
  </figure>`).join("");
}
const topics = (list) => (list || []).map((t) => badge(t.label, t.local ? "info" : "", t.id + (t.local ? " (local topic)" : ""))).join(" ");

// ------------------------------------------------------------------ components
function fillPlan(p) {
  if (!p) return "";
  const rows = p.files.map((f) => `<tr><td class="mono">${E(f.name)}</td><td>${E(f.role || "")}</td><td>${E(f.select)}${f.best_quality ? " · best quality" : ""}</td><td class="num">${E(sz(f.size))}</td><td class="mono">${E(f.maps_to || "")}</td></tr>`).join("");
  return `<details class="pods-fill"><summary>Fill plan preview (read-only): ${p.files.length} file${p.files.length === 1 ? "" : "s"}, ${E(sz(p.default_bytes))} by default${p.optional_bytes ? ", " + E(sz(p.optional_bytes)) + " optional" : ""}</summary>
    <div class="pods-fill-meta muted small">policy ${E(p.fill_policy || "not set")} · sources ${E((p.sources || []).join(", ") || "none")} · rights ${E(p.rights || "not stated")} · nothing is downloaded from this page</div>
    <div class="pods-scroll"><table><thead><tr><th>File</th><th>Role</th><th>Select</th><th>Size</th><th>Saved as</th></tr></thead><tbody>${rows}</tbody></table></div></details>`;
}
function component(c) {
  return `<div class="pods-comp" data-key="${E(c.key)}">
    <div class="pods-comp-h"><span class="pods-title">${E(c.title)}</span>${c.year ? ` <span class="muted">(${E(c.year)})</span>` : ""} <span class="muted small">${E([c.mediatype, c.kind].filter(Boolean).join(" · "))}</span></div>
    <div class="pods-badges">${stateBadges(c)}${archiveBadge(c.archive)}${keepBadge(c)}</div>
    ${c.narrative && c.narrative.length ? `<div class="pods-cnarr">${narrative(c.narrative)}</div>` : ""}
    ${fillPlan(c.fill_plan)}
  </div>`;
}
const byKey = (d) => Object.fromEntries(d.components.map((c) => [c.key, c]));

function listLayout(d) {
  const comps = d.components.slice();
  if (d.presentation.sort === "year") comps.sort((a, b) => (a.year || 0) - (b.year || 0) || a.title.localeCompare(b.title));
  else if (d.presentation.sort === "title") comps.sort((a, b) => a.title.localeCompare(b.title));
  return `<div class="pods-list">${comps.map(component).join("") || '<p class="muted">No components.</p>'}</div>`;
}
function sectionsLayout(d, secs, depth = 0) {
  const m = byKey(d), seen = new Set();
  const walk = (list, lvl) => list.map((s) => {
    const members = (s.members || []).map((k) => { seen.add(k); return m[k]; }).filter(Boolean);
    return `<section class="pods-sec" style="--lvl:${lvl}"><h${Math.min(4, 3 + lvl)}>${E(s.title)}${s.kind ? ` <span class="muted small">${E(words(s.kind))}</span>` : ""}${s.view ? " " + badge("view: " + s.view) : ""}</h${Math.min(4, 3 + lvl)}>
      ${members.length ? `<div class="pods-list">${members.map(component).join("")}</div>` : ""}
      ${s.children && s.children.length ? walk(s.children, lvl + 1) : ""}</section>`;
  }).join("");
  let h = walk(secs, depth);
  const rest = d.components.filter((c) => !seen.has(c.key));
  if (rest.length) h += `<section class="pods-sec"><h3>Other components</h3><div class="pods-list">${rest.map(component).join("")}</div></section>`;
  return h;
}
function topicsLayout(d) {
  const groups = new Map();
  for (const t of d.summary.topics || []) groups.set(t.id, { label: t.label, items: [] });
  for (const c of d.components) for (const t of c.topics || []) {
    if (!groups.has(t)) groups.set(t, { label: t.replace(/^[a-z]+:/, ""), items: [] });
    groups.get(t).items.push(c);
  }
  const none = d.components.filter((c) => !(c.topics || []).length);
  let h = [...groups.values()].filter((g) => g.items.length).map((g) => `<section class="pods-sec"><h3>${E(g.label)}</h3><div class="pods-list">${g.items.map(component).join("")}</div></section>`).join("");
  if (none.length) h += `<section class="pods-sec"><h3>No topic</h3><div class="pods-list">${none.map(component).join("")}</div></section>`;
  return h || listLayout(d);
}

/// Picks the layout: a manual choice, else the presentation hint. Unknown hints fall back to list.
function layoutFor(d, choice) {
  const hint = d.presentation.view || "list";
  const hasSecs = d.sections && d.sections.length;
  const hasTopics = d.components.some((c) => (c.topics || []).length);
  let want = choice || (hasSecs && !["list", "table"].includes(hint) ? "sections" : hint === "topics" ? "topics" : "components");
  let note = "";
  if (want === "sections" && !hasSecs) { note = "This pod has no sections; showing the list."; want = "components"; }
  if (want === "topics" && !hasTopics) { note = "This pod's components carry no topics; showing the list."; want = "components"; }
  if (d.presentation.unknown_view) note = `Unknown presentation "${d.presentation.unknown_view}"; showing the list.`;
  const body = want === "sections" ? sectionsLayout(d, d.sections) : want === "topics" ? topicsLayout(d) : listLayout(d);
  return { body, note, want: want === "components" ? "list" : want };
}

// ------------------------------------------------------------------ holdings
function holding(h) {
  const counts = Object.entries(h.components_state || {}).filter(([, n]) => n).map(([k, n]) => `${n} ${words(k)}`).join(", ");
  let b = badge(h.tier, h.cold ? "info" : "") + badge(h.state, STATE_CLS[h.state] || "") + badge("coverage: " + h.coverage);
  if (h.cold) b += badge(h.offline ? "offline cold library (normal)" : "cold library online", h.offline ? "" : "ok");
  if (h.verify_cue) b += badge(h.verify_cue, "caution", "A cold copy counts while verified within 365 days");
  return `<div class="pods-hold">
    <div class="pods-comp-h"><span class="pods-title">${E(h.drive_label || h.library)}</span> <span class="muted small">${E(h.library)}${h.role ? " · " + E(h.role) : ""}</span></div>
    <div class="pods-badges">${b}</div>
    <div class="muted small">${h.shelf_location ? "Shelf: " + E(h.shelf_location) + " · " : ""}${h.verified_at ? "verified " + E(day(h.verified_at)) : "not verified"}${counts ? " · " + E(counts) : ""}${h.remote_counted != null ? " · " + h.remote_counted + " archive.org copies counted" : ""}${h.filled_from && h.filled_from.length ? " · filled from " + E(h.filled_from.join(", ")) : ""}</div>
  </div>`;
}
function ledger(list) {
  if (!list || !list.length) return "";
  return `<details class="pods-fill"><summary>Copy ledger: ${list.length} current entr${list.length === 1 ? "y" : "ies"}</summary><div class="pods-scroll"><table><thead><tr><th>Item</th><th>Library</th><th>State</th><th>Remote</th><th>Verified</th></tr></thead><tbody>
    ${list.map((e) => `<tr><td class="mono">${E(e.item_id)}${e.version_id ? " / " + E(e.version_id) : ""}</td><td>${E(e.library)}</td><td>${E(e.state)}</td><td>${E(e.remote_ref || "")}</td><td>${E(day(e.verified_at))}</td></tr>`).join("")}
    </tbody></table></div></details>`;
}

// ------------------------------------------------------------------ pages
function shell(right = "") {
  const main = $("#main");
  if (!$("#pods-shell")) {
    main.innerHTML = `<div id="pods-shell" class="pods">${head("Pods", '<span class="muted small">Curated sets of films, books and spoken word · read-only</span>', right)}
      <div id="pods-body" class="pods-body"></div></div>`;
  }
  return $("#pods-body");
}
const dayPicker = () => `<label class="pods-day muted small" title="Evaluate the archive.org 90-day and cold 365-day windows on another date">As of <input type="date" id="pods-today" value="${E(PODS.today)}"></label>`;
function bindDay(redraw) {
  const el = $("#pods-today");
  if (el && !el.dataset.bound) { el.dataset.bound = "1"; el.onchange = () => { PODS.today = el.value || ""; PODS.list = null; PODS.detail = {}; redraw(); }; }
}

function podCard(p) {
  const states = Object.entries(p.states || {}).map(([k, n]) => badge(`${n} ${words(k)}`, STATE_CLS[k] || "")).join("");
  return `<a class="card pods-card" href="#pods/${enc(p.id)}">
    <div class="pods-comp-h"><span class="pods-title">${E(p.title)}</span>${p.cold_only ? " " + badge("cold only", "info", "Display data under Pods/_meta; content is on cold storage") : ""}</div>
    <div class="muted small">${E(words(p.kind))} · ${E((p.mediatypes || []).join(", "))} · ${p.components} component${p.components === 1 ? "" : "s"} · view ${E(VIEWS[p.view] || p.view)}</div>
    <div class="pods-badges">${states}${p.archive_backed_up ? badge(p.archive_backed_up + " backed up (archive.org)", "ok") : ""}${p.keep ? badge("keep: " + p.keep) : ""}</div>
    <div class="pods-topics">${topics(p.topics)}</div></a>`;
}

async function listPage() {
  $("#pods-shell") && $("#pods-shell").remove();
  const el = shell(dayPicker());
  bindDay(listPage);
  el.innerHTML = '<p class="muted">Loading…</p>';
  let l;
  try { l = await get("/pods" + q()); } catch (e) { el.innerHTML = `<p class="muted">${E(e.message || e)}</p>`; return; }
  PODS.list = l;
  let h = "";
  if (!l.root_present) h += `<div class="pods-note">No pods folder at <span class="mono">${E(l.root)}</span>. It may be absent, or the share may be offline; this is normal. Set <span class="mono">root</span> in <span class="mono">pods.toml</span> to point at <span class="mono">Media/Pods</span>.</div>`;
  else if (!l.catalog_present) h += '<div class="pods-note">The catalog (libraries and copy ledger) is not available; library labels and cold-drive details may be missing.</div>';
  h += l.pods.length ? `<div class="pods-grid">${l.pods.map(podCard).join("")}</div>` : (l.root_present ? '<p class="muted">No pods found.</p>' : "");
  if (l.problems && l.problems.length) h += `<details class="pods-fill"><summary>${l.problems.length} problem${l.problems.length === 1 ? "" : "s"} reading pods</summary><ul>${l.problems.map((p) => `<li>${E(p)}</li>`).join("")}</ul></details>`;
  h += `<p class="muted small pods-foot">Read from <span class="mono">${E(l.root)}</span> · as of ${E(l.today)} · read-only</p>`;
  el.innerHTML = h;
}

async function detailPage(id) {
  $("#pods-shell") && $("#pods-shell").remove();
  const choice = new URLSearchParams((location.hash.split("?")[1] || "")).get("layout") || "";
  const right = `<div class="pods-layouts" role="group" aria-label="Layout">${LAYOUTS.map(([k, t]) => `<a class="chip${k === choice ? " on" : ""}" href="#pods/${enc(id)}${k ? "?layout=" + k : ""}">${t}</a>`).join("")}</div>${dayPicker()}`;
  const el = shell(right);
  bindDay(() => detailPage(id));
  el.innerHTML = '<p class="muted">Loading…</p>';
  let d;
  try { d = await get("/pods/" + enc(id) + q()); } catch (e) { el.innerHTML = `<p><a href="#pods">‹ Pods</a></p><p class="muted">${E(e.message || e)}</p>`; return; }
  const s = d.summary;
  const lay = layoutFor(d, choice);
  const t = d.tables || {};
  el.innerHTML = `<p class="pods-back"><a href="#pods">‹ All pods</a></p>
    <div class="card pods-head"><div class="pods-comp-h"><h2>${E(s.title)}</h2>${s.cold_only ? badge("cold only", "info") : ""}${badge(words(s.kind))}${s.content_mode ? badge(words(s.content_mode)) : ""}${s.keep ? badge("pod keep: " + s.keep) : ""}${badge(s.status, "off")}</div>
      ${d.summary_text ? `<p>${E(d.summary_text)}</p>` : ""}
      <div class="pods-topics">${topics(s.topics)}</div>
      <div class="muted small">presentation hint: ${E(VIEWS[d.presentation.view] || d.presentation.view)}${d.presentation.sort ? " · sorted by " + E(d.presentation.sort) : ""} · showing ${E(lay.want)} · <span class="mono">${E(s.pod_id)}</span></div></div>
    ${d.narrative && d.narrative.length ? `<div class="card"><div class="card-head"><h3>Narrative</h3><span class="muted small">Quoted descriptions with their source; not catalog facts</span></div>${narrative(d.narrative)}</div>` : ""}
    ${lay.note ? `<div class="pods-note">${E(lay.note)}</div>` : ""}
    <div class="card"><div class="card-head"><h3>Components</h3><span class="muted small">${d.components.length}</span></div>${lay.body}</div>
    <div class="card"><div class="card-head"><h3>Holdings</h3><span class="muted small">Where copies are; an offline cold drive is normal</span></div>${d.holdings.map(holding).join("") || '<p class="muted">No holdings recorded.</p>'}${ledger(d.ledger)}</div>
    <div class="card"><div class="card-head"><h3>Pod tables</h3></div><div class="muted small">components ${t.components ?? "–"} · manifest files ${t.manifest_files ?? "–"} · remote files ${t.remote_files ?? "–"} · manifest hash ${t.manifest_hash_matches == null ? "not checked" : t.manifest_hash_matches ? "matches" : "does not match"}${d.notes_files && d.notes_files.length ? " · notes: " + E(d.notes_files.join(", ")) : ""}</div>
      ${t.problems && t.problems.length ? `<ul>${t.problems.map((p) => `<li>${E(p)}</li>`).join("")}</ul>` : ""}</div>
    <p class="muted small pods-foot">Read-only: this page never fills, evicts, downloads or changes a pod.</p>`;
}

window.tbRegisterApp("pods", (sub) => {
  const id = (sub || "").split("?")[0].replace(/\/$/, "");
  return id ? detailPage(decodeURIComponent(id)) : listPage();
});
})();

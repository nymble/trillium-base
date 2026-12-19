// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! HTTP + WebSocket API (`/api/v1`) and the embedded web console.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tbase_core::scene::Slot;
use tbase_core::{Route, Scene, Settings};

use crate::assets;
use crate::brand::{API_PREFIX, PRODUCT_NAME, PRODUCT_TAGLINE, VERSION};
use crate::paths::ct_eq;
use crate::record;
use crate::state::App;

type S = State<Arc<App>>;
type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn bad(e: impl ToString) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": e.to_string() })),
    )
}

fn ok(v: Value) -> R {
    Ok(Json(v))
}

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/info", "Product, version, device id, pairing requirement (no token needed)"),
    ("POST", "/api/v1/pair/check", "200 if the bearer token is valid"),
    ("POST", "/api/v1/pair/code", "One-time pairing code (5 min, single use) with its URL and QR code; repeated calls return the active code, {new:true} replaces it"),
    ("GET", "/api/v1/pair/code", "Pairing state without the code: idle or pending, time left, failed attempts"),
    ("DELETE", "/api/v1/pair/code", "Withdraw the active pairing code"),
    ("GET", "/api/v1/midi/router", "MIDI router: routes, per-device profiles, live status, sources, destinations, engines"),
    ("PUT", "/api/v1/midi/router", "{routes, profiles} replace the router configuration (saved, applied live)"),
    ("POST", "/api/v1/midi/router/reset", "Back to one route: every input to the scene"),
    ("POST", "/api/v1/midi/router/routes", "{from, to, channels, to_channel, note_lo, note_hi, types, transpose, name} add a route"),
    ("PUT", "/api/v1/midi/router/routes/{id}", "Replace one route"),
    ("DELETE", "/api/v1/midi/router/routes/{id}", "Remove one route"),
    ("PUT", "/api/v1/midi/router/profiles", "{matches, enabled, channel, transpose, velocity_scale, velocity_fixed, block} add or replace a device profile"),
    ("DELETE", "/api/v1/midi/router/profiles?matches=GLOB", "Remove a device profile"),
    ("GET", "/api/v1/midi/monitor?since=SEQ&limit=N", "MIDI monitor: events with source, message and destinations (last 5000 kept)"),
    ("GET", "/api/v1/midi/monitor.csv", "MIDI monitor history as CSV"),
    ("DELETE", "/api/v1/midi/monitor", "Clear the MIDI monitor history"),
    ("GET", "/api/v1/engines", "FluidSynth and ZynAddSubFX: installed, running, sound; SoundFonts, Zyn instruments, GM programs"),
    ("POST", "/api/v1/engines/{id}/start|stop", "Start or stop an engine service"),
    ("POST", "/api/v1/engines/{id}/sound", "{file} SoundFont (.sf2) or ZynAddSubFX instrument (.xiz); restarts the engine"),
    ("POST", "/api/v1/engines/{id}/program", "{channel, program, bank?} program change to a running engine"),
    ("POST", "/api/v1/engines/{id}/scene", "Create (if missing) and load the engine's scene: general midi or zynaddsubfx"),
    ("POST", "/api/v1/pair/redeem", "{code} exchange a one-time pairing code (tbasectl pair --qr) for the token; no token needed"),
    ("GET", "/api/v1/ws?token=", "WebSocket: status frames at 15 Hz, sys frames every 2 s, music frames on player change, meters frames ~7.5 Hz after {t:'meters'} (resend every 5 s); send {t:'midi',bytes:[..]}"),
    ("GET", "/api/v1/status", "Voices, peaks, limiter, master, xruns, recording"),
    ("GET", "/api/v1/system", "Machine state, DAC, backend, services, ports, USB, events, recording and archive status"),
    ("POST", "/api/v1/services/{id}", "{on:bool, confirm?} switch a service (synth id tbase-synth, alias trillium-synth)"),
    ("GET", "/api/v1/scene", "Active scene (JSON) and whether it has unsaved changes"),
    ("PUT", "/api/v1/scene", "Replace the active scene (applied live, not saved)"),
    ("PATCH", "/api/v1/scene", "{master_db?, a4_hz?, bend_range?, description?}"),
    ("PUT", "/api/v1/scene/slots/{id}", "Create or replace sound slot id (1..16)"),
    ("DELETE", "/api/v1/scene/slots/{id}", "Remove a slot and routes that target it"),
    ("GET", "/api/v1/scene/slots/{id}/wave", "One-cycle preview of the slot's oscillator"),
    ("PUT", "/api/v1/scene/routes", "Replace the MIDI routing map"),
    ("GET", "/api/v1/scenes", "Saved scenes"),
    ("GET", "/api/v1/scenes/{name}", "Saved scene as TOML"),
    ("POST", "/api/v1/scenes/{name}/load", "Load a saved scene (never raises the level)"),
    ("POST", "/api/v1/scenes/{name}/save", "Save the active scene under a name"),
    ("POST", "/api/v1/scenes/{name}/duplicate", "{to} copy a saved scene"),
    ("DELETE", "/api/v1/scenes/{name}", "Delete a saved scene"),
    ("POST", "/api/v1/midi", "{bytes:[..]} or {note,vel,on,ch} / {bend} / {cc,value}; target 'route' (default) or 'sound'"),
    ("POST", "/api/v1/audition", "{slot} sound played by target 'sound' (0 = none)"),
    ("GET", "/api/v1/versions", "console version and commit, OS, kernel, PipeWire, firmware, bootloader, model"),
    ("GET", "/api/v1/storage", "disks and partitions (lsblk) with use and temperature"),
    ("GET", "/api/v1/mixer", "audio nodes with PipeWire volume and mute (also links the meters)"),
    ("POST", "/api/v1/mixer/{id}", "{name, volume?, mute?} set a node's volume (cubic 0..1, ramped, capped at 1.0) or mute"),
    ("GET", "/api/v1/meters", "peak dBFS per metered client since the last read"),
    ("GET", "/api/v1/audio/devices", "audio outputs (sinks) and inputs (sources), AirPlay speakers marked output-only"),
    ("POST", "/api/v1/audition/play", "{slot|bank|table|preset} play a ~1.5 s phrase on the DAC at the current master"),
    ("GET", "/api/v1/audition/render?slot=|bank=|table=|preset=", "the same phrase rendered offline as a WAV for the browser"),
    ("GET", "/api/v1/library/samples", "installed sample banks (samples/index.json)"),
    ("GET", "/api/v1/library/presets", "named presets (sampler and oscillator)"),
    ("POST", "/api/v1/scene/slots/{id}/preset", "{preset} or {bank}: make the slot a sampler with that sound"),
    ("POST", "/api/v1/engine", "{run:bool} fade the synth in or out"),
    ("POST", "/api/v1/panic", "All sound off"),
    ("POST", "/api/v1/master", "{db} master level, capped at -6 dBFS"),
    ("GET", "/api/v1/midi/inputs", "MIDI input slots and their sources"),
    ("GET", "/api/v1/library/akwf", "AKWF groups"),
    ("GET", "/api/v1/library/akwf/{group}", "Files in a group"),
    ("GET", "/api/v1/library/akwf/{group}/frames?points=", "Every cycle in a group, decimated, for thumbnails and the table view"),
    ("GET", "/api/v1/library/preview?path=&points=", "Raw single cycle for drawing"),
    ("GET", "/api/v1/graph", "Audio/MIDI ports and links (PipeWire via the JACK API)"),
    ("POST", "/api/v1/graph/connect", "{from,to} link two ports"),
    ("POST", "/api/v1/graph/disconnect", "{from,to} unlink two ports"),
    ("GET", "/api/v1/settings", "Settings"),
    ("PUT", "/api/v1/settings", "Replace settings (archive 'configured' is not settable here)"),
    ("POST", "/api/v1/record", "{on:bool, from?: auto|player|synth, allow_missing?} start/stop local recording; a synth take with an armed input not attached is refused unless allow_missing; auto records the player (Music, Radio, Spoken) when it is playing, else the synth master"),
    ("GET", "/api/v1/record/ready", "Armed input stems and whether each is attached to this unit (Record captures the unit's inputs, not the browser microphone)"),
    ("POST", "/api/v1/record/preview", "Keep armed inputs linked for the pre-record meter for 15 s (never to the DAC unless Monitor is on); also {t:'record-preview'} on the WebSocket"),
    ("GET", "/api/v1/audio/restart-devices", "Restart audio devices: the last result and the automatic stuck-card nudge state"),
    ("POST", "/api/v1/audio/restart-devices", "Restart audio devices (WirePlumber), wait for recovery and report; never changes volumes"),
    ("GET", "/api/v1/recordings", "Recording cards, newest first"),
    ("GET", "/api/v1/recordings/{id}/audio", "A recording's WAV (for playback in the browser)"),
    ("GET", "/api/v1/input", "Audio input strip: source glob, connected ports, gain, monitor (off by default), record"),
    ("POST", "/api/v1/input", "{source?, gain_db?, monitor?, record?, autoconnect?, confirm?} change the simple (Devices) picker; other armed sources are kept; monitor on for a mic needs confirm"),
    ("POST", "/api/v1/input/sources/{id}", "{match?, enabled?, gain_db?, record?, monitor?, confirm?} change one Signals input source; monitor on for a mic needs confirm"),
    ("GET", "/api/v1/devices", "USB and Bluetooth devices, and Trillium Zero controllers with identity, status, settings and stored profile"),
    ("POST", "/api/v1/devices/{key}/snapshot", "Re-read a Trillium Zero and store its settings as its profile (read-only towards the device)"),
    ("POST", "/api/v1/devices/{key}/reapply", "{confirm:true} send the stored profile's differing settings to the device, then read it back"),
    ("GET", "/api/v1/devices/{key}/telemetry?hz=&ms=", "Sensor frames from a short telemetry lease (read-only)"),
    ("POST", "/api/v1/devices/{key}/mic", "{on, confirm?} start or stop the 16 kHz microphone test stream (on needs confirm); stored in the profile"),
    ("POST", "/api/v1/measure/strike", "{timeout_s?, rehearse?} arm a strike-to-sound take (up to 60 s after GO): first Zero note-on, synth onset and acoustic onset; rehearse injects a note instead; writes ~/.local/share/trillium-base/measurements/strike-*.json"),
    ("GET", "/api/v1/measure/strike/cue", "What to do at the device for a strike take, from its sensors and settings"),
    ("GET", "/api/v1/zero/schema", "Trillium Zero mapping schema: 41 settings with names, ranges, defaults and groups, and GM drum names"),
    ("GET", "/api/v1/zero/presets", "Built-in and saved Trillium Zero mapping presets"),
    ("POST", "/api/v1/zero/presets", "{name, values?|key?, scene?} save a mapping preset (values or a device's live settings)"),
    ("DELETE", "/api/v1/zero/presets/{id}", "Delete a saved mapping preset"),
    ("POST", "/api/v1/devices/{key}/settings", "{values:{id|key: value}, save?} change Trillium Zero settings live (validated) and store them in its profile"),
    ("POST", "/api/v1/devices/{key}/preset", "{id, scene?} apply a mapping preset to the Zero (and load its scene unless scene:false), stored in its profile"),
    ("GET", "/api/v1/devices/{key}/export", "The Zero's live settings as a trill-preset file (Trillium app format)"),
    ("POST", "/api/v1/devices/{key}/import", "{preset: trill-preset JSON, save?} apply a Trillium app preset file"),
    ("POST", "/api/v1/devices/{key}/action", "{action: panic|recalibrate|led-test|restore-defaults|zero-orientation}"),
    ("POST", "/api/v1/devices/{key}/auto", "{manual} re-apply the stored profile automatically on connect (manual:false, default) or only by hand"),
    ("GET", "/api/v1/setup", "First-run steps done or skipped (docs/first-run.md)"),
    ("PUT", "/api/v1/setup", "{done:[..], skipped:[..], dismissed?} store first-run progress"),
    ("GET", "/api/v1/firmware?refresh=1", "Zero firmware versions, bootloader drives, images on the Base, latest published release"),
    ("POST", "/api/v1/firmware/check?name=FILE.uf2", "Upload (octet-stream) and check a firmware image; read-only towards the Zero"),
    ("POST", "/api/v1/firmware/update", "{key, name, confirm, allow_downgrade?} install a checked image (writes the Zero's flash)"),
    ("GET", "/api/v1/firmware/boards?refresh=1", "Firmware page: allow-listed boards on USB (installed vs latest, flashable or why not), images, backups, current job"),
    ("POST", "/api/v1/firmware/fetch", "{source: ci|release} store the latest CI build (needs gh) or published release; checked, nothing sent to a board"),
    ("POST", "/api/v1/firmware/upload?name=FILE.uf2", "Upload (octet-stream) and store a checked image"),
    ("POST", "/api/v1/firmware/plan", "{port?, image?|latest, restore?, backup?, allow_downgrade?} dry run: checks and steps, confirm_code; writes nothing"),
    ("POST", "/api/v1/firmware/flash", "{port?, image?, restore?, backup?, allow_downgrade?, confirm: confirm_code} start the update or restore (writes the board's flash)"),
    ("GET", "/api/v1/firmware/job", "Progress and result of the current or last firmware job"),
    ("GET", "/api/v1/endpoints", "This list"),
];

pub fn router(app: Arc<App>) -> Router {
    let api = Router::new()
        .route("/info", get(info))
        .route(
            "/pair/check",
            post(|| async { Json(json!({ "ok": true })) }),
        )
        .route("/pair/redeem", post(pair_redeem))
        .route("/ws", get(ws))
        .route("/status", get(status))
        .route("/system", get(system))
        .route("/system/flash", get(system_flash))
        .route("/services/{id}", post(service_toggle))
        .route("/versions", get(versions))
        .route("/storage", get(storage))
        .route("/audio/devices", get(audio_devices))
        .route("/scene", get(scene_get).put(scene_put).patch(scene_patch))
        .route("/scene/slots/{id}", put(slot_put).delete(slot_delete))
        .route("/scene/slots/{id}/wave", get(slot_wave))
        .route("/scene/routes", put(routes_put))
        .route("/scenes", get(scenes_list))
        .route("/scenes/{name}", get(scene_toml).delete(scene_delete))
        .route("/scenes/{name}/load", post(scene_load))
        .route("/scenes/{name}/save", post(scene_save))
        .route("/scenes/{name}/duplicate", post(scene_dup))
        .route("/midi", post(midi))
        .route("/midi/inputs", get(midi_inputs))
        .route("/midi/router", get(router_get).put(router_put))
        .route("/midi/router/reset", post(router_reset))
        .route("/midi/router/routes", post(route_add))
        .route(
            "/midi/router/routes/{id}",
            put(route_put).delete(route_delete),
        )
        .route(
            "/midi/router/profiles",
            put(profile_put).delete(profile_delete),
        )
        .route("/midi/monitor", get(monitor_get).delete(monitor_clear))
        .route("/midi/monitor.csv", get(monitor_csv))
        .route("/engines", get(engines_get))
        .route("/engines/{id}/start", post(engine_start))
        .route("/engines/{id}/stop", post(engine_stop))
        .route("/engines/{id}/sound", post(engine_sound))
        .route("/engines/{id}/program", post(engine_program))
        .route("/engines/{id}/scene", post(engine_scene))
        .route(
            "/pair/code",
            post(pair_code).get(pair_status).delete(pair_cancel),
        )
        .route("/audition", post(audition))
        .route("/audition/play", post(audition_play))
        .route("/audition/render", get(audition_render))
        .route("/library/samples", get(samples_list))
        .route("/library/presets", get(presets_list))
        .route("/scene/slots/{id}/preset", post(slot_preset))
        .route("/engine", post(engine))
        .route("/panic", post(panic))
        .route("/master", post(master))
        .route("/library/akwf", get(akwf_groups))
        .route("/library/akwf/{group}", get(akwf_files))
        .route("/library/akwf/{group}/frames", get(akwf_frames))
        .route("/library/preview", get(akwf_preview))
        .route("/graph", get(graph))
        .route("/mixer", get(mixer))
        .route("/mixer/{id}", post(mixer_set))
        .route("/meters", get(meters))
        .route("/graph/connect", post(graph_connect))
        .route("/graph/disconnect", post(graph_disconnect))
        .route("/settings", get(settings_get).put(settings_put))
        .route("/updates", get(updates_get))
        .route("/security/status", get(security_status))
        .route("/updates/check", post(updates_check))
        .route("/updates/apply", post(updates_apply))
        .route("/updates/rollback", post(updates_rollback))
        .route("/aoip", get(aoip_get).put(aoip_put))
        .route("/aoip/off", post(aoip_off))
        .route("/aoip/discover", post(aoip_discover))
        .route("/net/ptp", get(net_ptp))
        .route("/eq", get(eq_get))
        .route("/eq/outputs/{id}", put(eq_put).delete(eq_delete))
        .route("/eq/outputs/{id}/enabled", post(eq_enabled))
        .route("/eq/outputs/{id}/flat", post(eq_flat))
        .route("/eq/outputs/{id}/import", post(eq_import))
        .route("/eq/outputs/{id}/export", get(eq_export))
        .route("/eq/outputs/{id}/check", post(eq_check))
        .route("/eq/tap", put(eq_tap))
        .route("/eq/mic", get(eq_mic))
        .route("/eq/calibration", post(eq_cal_import))
        .route("/eq/calibration/fetch", post(eq_cal_fetch))
        .route(
            "/eq/calibration/{id}",
            get(eq_cal_get).delete(eq_cal_delete),
        )
        .route("/eq/measure", get(eq_measure_get).post(eq_measure_start))
        .route("/eq/measure/cancel", post(eq_measure_cancel))
        .route("/eq/measurements", get(eq_measurements))
        .route(
            "/eq/measurements/{id}",
            get(eq_measurement_get).delete(eq_measurement_delete),
        )
        .route("/record", post(record_toggle))
        .route("/record/ready", get(record_ready))
        .route("/record/preview", post(record_preview))
        .route(
            "/audio/restart-devices",
            get(audio_recovery).post(audio_restart),
        )
        .route("/recordings", get(recordings))
        .route("/recordings/{id}/audio", get(recording_audio))
        .route("/input", get(input_get).post(input_set))
        .route("/input/sources/{id}", post(input_source_set))
        .route("/devices", get(devices_list))
        .route("/devices/{key}/snapshot", post(device_snapshot))
        .route("/devices/{key}/reapply", post(device_reapply))
        .route("/devices/{key}/telemetry", get(device_telemetry))
        .route("/devices/{key}/mic", post(device_mic))
        .route("/measure/strike", post(measure_strike))
        .route("/measure/strike/cue", get(measure_cue))
        .route(
            "/zero/schema",
            get(|| async { Json(tbase_core::zero_map::schema_json()) }),
        )
        .route("/zero/presets", get(zero_presets).post(zero_preset_save))
        .route(
            "/zero/presets/{id}",
            axum::routing::delete(zero_preset_delete),
        )
        .route("/devices/{key}/settings", post(device_settings))
        .route("/devices/{key}/preset", post(device_preset))
        .route("/devices/{key}/export", get(device_export))
        .route("/devices/{key}/import", post(device_import))
        .route("/devices/{key}/action", post(device_action))
        .route("/devices/{key}/auto", post(device_auto))
        .route("/setup", get(setup_get).put(setup_put))
        .route("/firmware", get(firmware_status))
        .route("/firmware/check", post(firmware_check))
        .route("/firmware/update", post(firmware_update))
        .route("/firmware/boards", get(firmware_boards))
        .route("/firmware/fetch", post(firmware_fetch))
        .route("/firmware/upload", post(firmware_upload))
        .route("/firmware/plan", post(firmware_plan))
        .route("/firmware/flash", post(firmware_flash))
        .route("/firmware/job", get(firmware_job))
        .route("/endpoints", get(endpoints))
        .merge(crate::music::routes())
        .merge(crate::storage::routes())
        .merge(crate::firstrun::routes())
        .merge(crate::radio::routes())
        .merge(crate::radio_state::routes())
        .merge(crate::console_apps::routes())
        .merge(crate::spoken::routes())
        .merge(crate::playback::routes())
        .merge(crate::fabric::routes())
        .merge(crate::recovery::routes())
        .route_layer(middleware::from_fn_with_state(app.clone(), auth));
    let guard = Arc::new(crate::security::Guard::new(&app.hostname));
    Router::new()
        .nest(API_PREFIX, api)
        .route("/recovery", get(crate::recovery::page))
        .fallback(static_file)
        .with_state(app)
        .layer(middleware::from_fn_with_state(
            guard,
            crate::security::guard,
        ))
}

async fn auth(State(app): S, req: Request, next: Next) -> Response {
    let token = app.token.read().unwrap_or_else(|e| e.into_inner()).clone();
    gate(&token, req, next).await
}

/// Routes that answer without the token. Matched exactly (with or without the API prefix),
/// so a path that merely ends in one of these names (`/recovery/reset/info`) still needs it.
fn public_path(path: &str) -> bool {
    let p = path.strip_prefix(API_PREFIX).unwrap_or(path);
    matches!(p, "/info" | "/endpoints" | "/pair/redeem")
}

/// The token check itself, separate from `App` so it can be tested on its own.
async fn gate(token: &str, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    if public_path(&path) {
        return next.run(req).await;
    }
    let token = token.to_string();
    let mut okay = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .is_some_and(|t| ct_eq(t.trim(), &token));
    if !okay && path.ends_with("/ws") {
        if let Some(q) = req.uri().query() {
            okay = q
                .split('&')
                .filter_map(|kv| kv.strip_prefix("token="))
                .any(|t| ct_eq(t, &token));
        }
    }
    if !okay {
        if let Some(c) = cookie_named(req.headers(), "tbase_token") {
            okay = ct_eq(c.trim(), &token);
        }
    }
    if okay {
        // The authorization check point (tbase_core::authz): every request, from any client,
        // is mapped to one capability and decided by the policy before its handler runs.
        let client = client_kind(&req);
        let who = tbase_core::authz::Principal::paired(client);
        let what = tbase_core::authz::Capability::for_request(req.method().as_str(), &path);
        if let Err(d) = tbase_core::authz::authorize(&who, what) {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": "not allowed", "capability": format!("{:?}", d.capability), "reason": d.reason }))).into_response();
        }
        let mut req = req;
        req.extensions_mut().insert(who);
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({ "error": "pairing token required", "hint": "run `tbasectl pair` on the Pi" }))).into_response()
    }
}

/// Which kind of client sent the request (for audit and views; never a credential). A native
/// app sends "X-Tbase-Client: app"; a bearer token without it is the command line; a cookie or
/// the WebSocket query token is the browser console.
fn client_kind(req: &Request) -> tbase_core::authz::Client {
    use tbase_core::authz::Client;
    let bearer = req.headers().get(header::AUTHORIZATION).is_some();
    let app = req
        .headers()
        .get("x-tbase-client")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("app"));
    match (bearer, app) {
        (_, true) => Client::NativeApp,
        (true, false) => Client::Cli,
        _ => Client::Browser,
    }
}

/// Value of a named cookie, percent-decoded. Used so <img> can load cover art
/// with the pairing cookie instead of an Authorization header.
fn cookie_named(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    let prefix = format!("{name}=");
    for part in raw.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix(&prefix) {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) =
                u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16)
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The daemon's enrollment store (docs/enrollment.md). One per process: it keeps the
/// per-source failure budgets; the code itself lives in the 0600 file the CLI also uses.
fn enroll_store(app: &App) -> &'static crate::enroll::Store {
    static STORE: std::sync::OnceLock<crate::enroll::Store> = std::sync::OnceLock::new();
    STORE.get_or_init(|| crate::enroll::Store::new(app.paths.pair_code()))
}

/// Recovery: after the code files are removed, forget the per-address wrong-guess budgets
/// and the cached QR picture so the next "Show a pairing code" starts clean.
pub fn reset_pair_failures(app: &App) {
    enroll_store(app).forget_sources();
    if let Ok(mut g) = pair_gate().try_lock() {
        *g = None;
    }
}

/// Serialises "show a code" requests and caches the QR picture of the active code, so a
/// burst of clicks runs one issue at a time and spawns qrencode at most once per code.
fn pair_gate() -> &'static tokio::sync::Mutex<Option<(String, Option<String>)>> {
    static GATE: std::sync::OnceLock<tokio::sync::Mutex<Option<(String, Option<String>)>>> =
        std::sync::OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Mutex::new(None))
}

/// Run enrollment file work off the async workers (the runtime has only two), giving up
/// with 503 after 5 s so a slow disk never leaves the console waiting.
async fn enroll_blocking<T: Send + 'static>(
    f: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, (StatusCode, Json<Value>)> {
    let busy = || {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "pairing is busy, try again" })),
        )
    };
    let job = tokio::task::spawn_blocking(f);
    let Ok(done) = tokio::time::timeout(std::time::Duration::from_secs(5), job).await else {
        return Err(busy());
    };
    match done {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::WouldBlock => Err(busy()),
        Ok(Err(e)) => Err(bad(format!("pairing state: {e}"))),
        Err(_) => Err(bad("pairing task failed")),
    }
}

/// QR code as SVG via qrencode, killed after 3 s. Blocking: call from spawn_blocking.
fn qr_svg(url: &str) -> Option<String> {
    use std::io::Read;
    let mut child = std::process::Command::new("qrencode")
        .args(["-t", "svg", "-m", "2", "-o", "-", url])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.by_ref().take(256 * 1024).read_to_string(&mut s);
        s
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if start.elapsed() < std::time::Duration::from_secs(3) => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let svg = reader.join().ok()?;
    (status?.success() && svg.contains("<svg")).then_some(svg)
}

/// Peer address, when the server was started with connect info.
fn peer_ip(req: &Request) -> Option<std::net::IpAddr> {
    req.extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip())
}

/// Exchange a one-time pairing code for the console token (no token needed). Single use,
/// 5 minutes, per-address and per-code attempt limits, 0.7 s delay on every miss.
async fn pair_redeem(State(app): S, req: Request) -> Response {
    use crate::enroll::{Deny, Redeem};
    let source = peer_ip(&req);
    let body = match axum::body::to_bytes(req.into_body(), 4096).await {
        Ok(b) => b,
        Err(_) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": "request too large" })),
            )
                .into_response()
        }
    };
    let code = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| {
            v.get("code")
                .and_then(|c| c.as_str())
                .map(crate::enroll::Secret::from_str)
        })
        .unwrap_or_else(|| crate::enroll::Secret::new(Vec::new()));
    let store = enroll_store(&app);
    let now = crate::enroll::now_secs();
    let res = enroll_blocking(move || store.redeem(code.as_str(), source, now)).await;
    let deny = |status: StatusCode, msg: &'static str, extra: Value| {
        let mut v = json!({ "error": msg, "hint": "open Settings › Pair another device on a paired console, or run `trillium-base pair --qr` on the device" });
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        (status, Json(v)).into_response()
    };
    match res {
        Ok(Redeem::Accepted) => {
            app.event("info", "console paired with a one-time code");
            let token = app.token.read().unwrap_or_else(|e| e.into_inner()).clone();
            Json(json!({ "ok": true, "token": token })).into_response()
        }
        Ok(Redeem::Denied(d @ Deny::SourceLocked { retry_after })) => deny(
            StatusCode::TOO_MANY_REQUESTS,
            d.message(),
            json!({ "retry_after": retry_after }),
        ),
        Ok(Redeem::Denied(d)) => {
            if d == (Deny::Wrong { burned: true }) {
                app.event(
                    "warn",
                    "pairing code destroyed after too many wrong attempts",
                );
                if let Ok(mut g) = pair_gate().try_lock() {
                    *g = None;
                }
            }
            if !matches!(d, Deny::Expired) {
                tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            }
            deny(StatusCode::UNAUTHORIZED, d.message(), json!({}))
        }
        Err(e) => e.into_response(),
    }
}

async fn info(State(app): S) -> Json<Value> {
    Json(json!({
        "product": PRODUCT_NAME,
        "device": crate::brand::DEVICE_NAME,
        "tagline": PRODUCT_TAGLINE,
        "version": VERSION,
        "commit": crate::brand::COMMIT,
        "build": assets::build_id(),
        "device_id": app.device_id,
        "hostname": app.hostname,
        "api": API_PREFIX,
        "ws": format!("{API_PREFIX}/ws"),
        "pairing_required": true,
        "pairing": "token",
        "pairing_code": true,
        "audio_backend": app.backend.name(),
        "synth": crate::brand::SYNTH_NAME,
    }))
}

async fn endpoints() -> Json<Value> {
    Json(Value::Array(
        ENDPOINTS
            .iter()
            .chain(crate::music::ENDPOINTS)
            .chain(crate::radio::ENDPOINTS)
            .chain(crate::aoip::ENDPOINTS)
            .chain(crate::eq::ENDPOINTS)
            .chain(crate::eqmeasure::ENDPOINTS)
            .chain(crate::radio_state::ENDPOINTS)
            .chain(crate::updates::ENDPOINTS)
            .chain(crate::storage::ENDPOINTS)
            .chain(crate::firstrun::ENDPOINTS)
            .chain(crate::playback::ENDPOINTS)
            .chain(crate::fabric::ENDPOINTS)
            .chain(crate::recovery::ENDPOINTS)
            .map(|(m, p, d)| json!({ "method": m, "path": p, "what": d }))
            .collect(),
    ))
}

async fn ws(State(app): S, up: WebSocketUpgrade) -> Response {
    up.on_upgrade(move |sock| ws_session(app, sock))
}

async fn ws_session(app: Arc<App>, mut sock: WebSocket) {
    let mut rx = app.tx.subscribe();
    let first = app.system_json().to_string();
    if sock.send(Message::Text(first.into())).await.is_err() {
        return;
    }
    if let Some(m) = crate::music::last_push() {
        if sock.send(Message::Text(m.into())).await.is_err() {
            return;
        }
    }
    if let Some(m) = crate::playback::last_push() {
        if sock.send(Message::Text(m.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            m = rx.recv() => match m {
                Ok(s) => { if sock.send(Message::Text(s.into())).await.is_err() { break; } }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            m = sock.recv() => match m {
                Some(Ok(Message::Text(t))) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&t) {
                        if v["t"] == "meters" {
                            app.meters_keepalive();
                        } else if v["t"] == "record-preview" {
                            let a = app.clone();
                            tokio::task::spawn_blocking(move || a.record_preview_touch());
                        } else if v["t"] == "midi" {
                            if let Ok(b) = serde_json::from_value::<MidiBody>(v.clone()) {
                                if let Ok(bytes) = encode(&b) {
                                    let _ = app.console_midi_on(port_for(b.target.as_deref()), &bytes);
                                }
                            }
                        }
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            }
        }
    }
}

async fn status(State(app): S) -> R {
    ok(app.status_json())
}
async fn system(State(app): S) -> R {
    ok(app.system_json())
}

/// Read-only hardening and security status: kernel, sysctl and module drift from the
/// baseline, managed files, and pending package updates (security updates marked).
/// Changes nothing and installs nothing; `?ble_midi=on|off` overrides detection.
async fn security_status(axum::extract::Query(q): axum::extract::Query<SecurityQuery>) -> R {
    let opts = tbase_core::hardening::Options {
        ble_midi: match q.ble_midi.as_deref() {
            Some("on") | Some("true") | Some("1") => true,
            Some("off") | Some("false") | Some("0") => false,
            _ => tbase_core::hardening::detect_ble_midi(),
        },
    };
    ok(tokio::task::spawn_blocking(move || {
        use tbase_core::hardening;
        serde_json::to_value(hardening::status(
            &hardening::Roots::live(),
            opts,
            hardening::pending_updates(),
        ))
        .unwrap_or_default()
    })
    .await
    .map_err(bad)?)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SecurityQuery {
    ble_midi: Option<String>,
}

/// SD card wear: bytes written since boot, GB/day, fill, and the longevity settings.
async fn system_flash() -> R {
    ok(tokio::task::spawn_blocking(crate::flash::status)
        .await
        .unwrap_or_default())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SvcBody {
    on: bool,
    confirm: String,
}

async fn service_toggle(State(app): S, Path(id): Path<String>, Json(b): Json<SvcBody>) -> R {
    // "trillium-synth" is accepted as an alias of the stable id
    let id = if id == "trillium-synth" {
        crate::brand::SYNTH_ID.to_string()
    } else {
        id
    };
    if id == crate::brand::SYNTH_ID {
        app.engine_run(b.on).map_err(bad)?;
        return ok(json!({ "id": id, "on": b.on }));
    }
    if id == "airplay-rx" && b.on && app.settings().system.multi_device() {
        return Err((
            StatusCode::CONFLICT,
            Json(
                json!({ "error": "AirPlay 2 receive is off in multi-device mode (UDP 319/320 are used by PTP). Switch the unit mode to AirPlay in Settings to start it." }),
            ),
        ));
    }
    let (id2, on, confirm) = (id.clone(), b.on, b.confirm.clone());
    let r = tokio::task::spawn_blocking(move || crate::sys::service_switch(&id2, on, &confirm))
        .await
        .map_err(|e| bad(e.to_string()))?;
    match r {
        Ok(msg) => {
            app.event(
                "info",
                format!("service {id} {}: {msg}", if on { "on" } else { "off" }),
            );
            app.refresh_services();
            ok(json!({ "id": id, "on": on, "message": msg }))
        }
        Err(e) => {
            app.event(
                "warn",
                format!("service {id} {}: {e}", if on { "on" } else { "off" }),
            );
            Err((StatusCode::CONFLICT, Json(json!({ "error": e }))))
        }
    }
}

async fn versions(State(app): S) -> R {
    let mut v = tokio::task::spawn_blocking(crate::sys::versions)
        .await
        .map_err(|e| bad(e.to_string()))?;
    v["console"] =
        json!({ "name": PRODUCT_NAME, "version": VERSION, "commit": crate::brand::COMMIT });
    v["device_id"] = json!(app.device_id);
    ok(v)
}

async fn storage() -> R {
    ok(tokio::task::spawn_blocking(crate::sys::storage)
        .await
        .map_err(|e| bad(e.to_string()))?)
}

async fn audio_devices() -> R {
    ok(tokio::task::spawn_blocking(crate::sys::audio_devices)
        .await
        .map_err(|e| bad(e.to_string()))?)
}

async fn scene_get(State(app): S) -> R {
    let (sc, dirty) = app.scene();
    ok(
        json!({ "scene": sc, "dirty": dirty, "midi_inputs": app.midi_inputs_json(), "devices": app.device_classes_json() }),
    )
}

async fn scene_put(State(app): S, Json(sc): Json<Scene>) -> R {
    app.replace_scene(sc).map_err(bad)?;
    scene_get(State(app)).await
}

#[derive(Deserialize)]
struct ScenePatch {
    master_db: Option<f32>,
    a4_hz: Option<f32>,
    bend_range: Option<f32>,
    description: Option<String>,
}

async fn scene_patch(State(app): S, Json(p): Json<ScenePatch>) -> R {
    app.edit_scene(|sc| {
        if let Some(v) = p.master_db {
            sc.master_db = v.clamp(-80.0, tbase_synth::engine::MAX_MASTER_DB);
        }
        if let Some(v) = p.a4_hz {
            sc.a4_hz = v;
        }
        if let Some(v) = p.bend_range {
            sc.bend_range = v.clamp(0.0, 24.0);
        }
        if let Some(v) = p.description {
            sc.description = v;
        }
        Ok(())
    })
    .map_err(bad)?;
    scene_get(State(app)).await
}

async fn slot_put(State(app): S, Path(id): Path<u8>, Json(mut slot): Json<Slot>) -> R {
    slot.id = id;
    let a = app.clone();
    tokio::task::spawn_blocking(move || a.upsert_slot(slot))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    scene_get(State(app)).await
}

async fn slot_delete(State(app): S, Path(id): Path<u8>) -> R {
    app.delete_slot(id).map_err(bad)?;
    scene_get(State(app)).await
}

#[derive(Deserialize)]
struct Points {
    points: Option<usize>,
}

async fn slot_wave(State(app): S, Path(id): Path<u8>, Query(q): Query<Points>) -> R {
    ok(json!({ "points": app.slot_preview(id, q.points.unwrap_or(256).clamp(16, 1024)) }))
}

async fn routes_put(State(app): S, Json(routes): Json<Vec<Route>>) -> R {
    app.set_routes(routes).map_err(bad)?;
    scene_get(State(app)).await
}

async fn scenes_list(State(app): S) -> R {
    ok(json!({ "scenes": app.store.list(), "active": app.scene().0.name }))
}

async fn scene_toml(
    State(app): S,
    Path(name): Path<String>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let sc = app.store.load(&name).map_err(bad)?;
    let body = sc.to_toml().map_err(bad)?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response())
}

async fn scene_load(State(app): S, Path(name): Path<String>) -> R {
    app.load_scene(&name).map_err(bad)?;
    scene_get(State(app)).await
}

async fn scene_save(State(app): S, Path(name): Path<String>) -> R {
    app.save_scene(&name).map_err(bad)?;
    scenes_list(State(app)).await
}

#[derive(Deserialize)]
struct To {
    to: String,
}

async fn scene_dup(State(app): S, Path(name): Path<String>, Json(t): Json<To>) -> R {
    app.store.duplicate(&name, &t.to).map_err(bad)?;
    scenes_list(State(app)).await
}

async fn scene_delete(State(app): S, Path(name): Path<String>) -> R {
    if name == app.scene().0.name {
        return Err(bad("cannot delete the active scene; load another first"));
    }
    app.store.delete(&name).map_err(bad)?;
    scenes_list(State(app)).await
}

/// Either raw bytes, or a note / bend / cc described in fields (encoded with zpod-midi).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct MidiBody {
    bytes: Option<Vec<u8>>,
    note: Option<u8>,
    vel: Option<u8>,
    on: Option<bool>,
    bend: Option<i32>,
    cc: Option<u8>,
    value: Option<u8>,
    ch: Option<u8>,
    /// "route" (default) plays through the MIDI map as the console input;
    /// "sound" plays the slot selected with /audition.
    target: Option<String>,
}

pub fn encode(b: &MidiBody) -> Result<Vec<u8>, String> {
    use zpod_midi::Msg;
    if let Some(bytes) = &b.bytes {
        return Ok(bytes.clone());
    }
    let ch = b.ch.unwrap_or(1).clamp(1, 16);
    let m = if let Some(n) = b.note {
        if b.on.unwrap_or(true) {
            Msg::note_on(ch, n, b.vel.unwrap_or(90))
        } else {
            Msg::note_off(ch, n)
        }
    } else if let Some(v) = b.bend {
        Msg::bend(ch, (v + 8192).clamp(0, 16383) as u16)
    } else if let Some(c) = b.cc {
        Msg::cc(ch, c, b.value.unwrap_or(0))
    } else {
        return Err("bytes, note, bend or cc required".into());
    };
    Ok(m.b[..m.len as usize].to_vec())
}

pub fn port_for(target: Option<&str>) -> u8 {
    if target == Some("sound") {
        tbase_synth::PORT_AUDITION
    } else {
        tbase_synth::PORT_CONSOLE
    }
}

async fn midi(State(app): S, Json(b): Json<MidiBody>) -> R {
    let bytes = encode(&b).map_err(bad)?;
    app.console_midi_on(port_for(b.target.as_deref()), &bytes)
        .map_err(bad)?;
    ok(json!({ "ok": true, "bytes": bytes }))
}

#[derive(Deserialize)]
struct Aud {
    slot: u8,
}

async fn audition(State(app): S, Json(a): Json<Aud>) -> R {
    app.set_audition(a.slot);
    ok(json!({ "slot": a.slot }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AudSrcQ {
    slot: Option<u8>,
    bank: Option<String>,
    table: Option<String>,
    preset: Option<String>,
}

impl AudSrcQ {
    fn src(self) -> Result<crate::state::AuditionSrc, String> {
        use crate::state::AuditionSrc as A;
        if let Some(s) = self.slot {
            Ok(A::Slot(s))
        } else if let Some(b) = self.bank {
            Ok(A::Bank(b))
        } else if let Some(t) = self.table {
            Ok(A::Table(t))
        } else if let Some(p) = self.preset {
            Ok(A::Preset(p))
        } else {
            Err("slot, bank, table or preset required".into())
        }
    }
}

async fn audition_play(State(app): S, Json(q): Json<AudSrcQ>) -> R {
    let src = q.src().map_err(bad)?;
    let a = app.clone();
    let v = tokio::task::spawn_blocking(move || a.audition_sound_preload(&src).map(|_| src))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    ok(app.audition_play(v).map_err(bad)?)
}

async fn audition_render(
    State(app): S,
    Query(q): Query<AudSrcQ>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let src = q.src().map_err(bad)?;
    let wav = tokio::task::spawn_blocking(move || app.audition_render(src))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        wav,
    )
        .into_response())
}

async fn samples_list(State(app): S) -> R {
    let banks: Vec<Value> = app
        .samples
        .banks()
        .into_iter()
        .map(|b| {
            let loaded = app.samples.is_loaded(&b.id);
            let mut v = serde_json::to_value(&b).unwrap_or_default();
            v["loaded"] = json!(loaded);
            v
        })
        .collect();
    ok(json!({
        "root": app.samples.root.display().to_string(),
        "available": !banks.is_empty(),
        "loaded_mib": app.samples.loaded_bytes() as f64 / 1048576.0,
        "banks": banks,
        "hint": "install with: sh scripts/fetch-samples.sh",
    }))
}

async fn presets_list(State(app): S) -> R {
    let installed: Vec<String> = app.samples.banks().into_iter().map(|b| b.id).collect();
    let v: Vec<Value> = tbase_core::presets::all()
        .into_iter()
        .map(|p| {
            let mut v = serde_json::to_value(&p).unwrap_or_default();
            v["installed"] = json!(p.bank.is_empty() || installed.iter().any(|i| i == p.bank));
            v
        })
        .collect();
    ok(json!({ "presets": v }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PresetBody {
    preset: Option<String>,
    bank: Option<String>,
    /// Add a channel-10 route for drum sounds when the slot has no route yet.
    route: Option<bool>,
}

async fn slot_preset(State(app): S, Path(id): Path<u8>, Json(b): Json<PresetBody>) -> R {
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        a.apply_preset(
            id,
            b.preset.as_deref(),
            b.bank.as_deref(),
            b.route.unwrap_or(true),
        )
    })
    .await
    .map_err(|e| bad(e.to_string()))?
    .map_err(bad)?;
    scene_get(State(app)).await
}

async fn akwf_frames(State(app): S, Path(group): Path<String>, Query(q): Query<Points>) -> R {
    let pts = q.points.unwrap_or(48).clamp(8, 256);
    let a = app.clone();
    let v = tokio::task::spawn_blocking(move || a.library.group_frames(&group, pts))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    ok(
        json!({ "frames": v.into_iter().map(|(f, p)| json!({ "file": f, "points": p })).collect::<Vec<_>>() }),
    )
}

async fn input_get(State(app): S) -> R {
    ok(tokio::task::spawn_blocking(move || app.input_json())
        .await
        .map_err(|e| bad(e.to_string()))?)
}

#[derive(Deserialize)]
struct InputSet {
    source: Option<String>,
    gain_db: Option<f32>,
    monitor: Option<bool>,
    record: Option<bool>,
    autoconnect: Option<bool>,
    #[serde(default)]
    confirm: bool,
}

async fn input_set(State(app): S, Json(b): Json<InputSet>) -> R {
    let v = tokio::task::spawn_blocking(move || {
        app.set_input(
            b.source,
            b.gain_db,
            b.monitor,
            b.record,
            b.autoconnect,
            b.confirm,
        )
    })
    .await
    .map_err(|e| bad(e.to_string()))?;
    ok(v.map_err(bad)?)
}

#[derive(Deserialize)]
struct InputSourceSet {
    #[serde(rename = "match", alias = "source")]
    match_glob: Option<String>,
    enabled: Option<bool>,
    gain_db: Option<f32>,
    record: Option<bool>,
    monitor: Option<bool>,
    #[serde(default)]
    confirm: bool,
}

async fn input_source_set(
    State(app): S,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(b): Json<InputSourceSet>,
) -> R {
    let v = tokio::task::spawn_blocking(move || {
        app.set_input_source(
            &id,
            b.match_glob,
            b.enabled,
            b.gain_db,
            b.record,
            b.monitor,
            b.confirm,
        )
    })
    .await
    .map_err(|e| bad(e.to_string()))?;
    ok(v.map_err(bad)?)
}

async fn devices_list(State(app): S) -> R {
    let v = tokio::task::spawn_blocking(move || {
        let s = app.system_json();
        let mut zeros = app.devmgr.zeros_json();
        let underruns = app
            .zeromic
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|b| b.dropped()))
            .unwrap_or(0);
        for z in zeros.iter_mut() {
            z["mic_underruns"] = json!(underruns);
        }
        json!({
            "usb": s.get("usb").cloned().unwrap_or(Value::Null),
            "ble_connected": crate::identity::ble_connected_aliases(),
            "zeros": zeros,
            "midi_inputs": app.midi_inputs_json(),
        })
    })
    .await
    .map_err(|e| bad(e.to_string()))?;
    ok(v)
}

async fn device_snapshot(State(app): S, Path(key): Path<String>) -> R {
    let a = app.clone();
    let v = tokio::task::spawn_blocking(move || a.devmgr.snapshot(&key))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    if let Some(ev) = v.get("events").and_then(|e| e.as_array()) {
        for t in ev.iter().filter_map(|t| t.as_str()) {
            app.event("info", t.to_string());
        }
    }
    ok(v)
}

#[derive(Deserialize, Default)]
struct Confirm {
    #[serde(default)]
    confirm: bool,
}

async fn device_reapply(State(app): S, Path(key): Path<String>, Json(b): Json<Confirm>) -> R {
    let a = app.clone();
    let k = key.clone();
    let v = tokio::task::spawn_blocking(move || a.devmgr.reapply(&k, b.confirm))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    let n = v
        .get("changed")
        .and_then(|c| c.as_array())
        .map(|c| c.len())
        .unwrap_or(0);
    let level = if n == 0 { "info" } else { "warn" };
    app.event(
        level,
        format!("Trillium Zero ({key}): re-applied {n} stored setting(s) from the console"),
    );
    ok(v)
}

#[derive(Deserialize)]
struct TelemetryQ {
    hz: Option<u8>,
    ms: Option<u64>,
}

async fn device_telemetry(
    State(app): S,
    Path(key): Path<String>,
    Query(q): Query<TelemetryQ>,
) -> R {
    let v = tokio::task::spawn_blocking(move || {
        app.devmgr
            .telemetry(&key, q.hz.unwrap_or(20), q.ms.unwrap_or(1000))
    })
    .await
    .map_err(|e| bad(e.to_string()))?
    .map_err(bad)?;
    ok(json!({ "frames": v }))
}

#[derive(Deserialize)]
struct MicBody {
    on: bool,
    #[serde(default)]
    confirm: bool,
}

async fn device_mic(State(app): S, Path(key): Path<String>, Json(b): Json<MicBody>) -> R {
    let a = app.clone();
    let k = key.clone();
    let v = tokio::task::spawn_blocking(move || a.set_zero_mic(&k, b.on, b.confirm))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    ok(v)
}

#[derive(Deserialize)]
struct StrikeBody {
    #[serde(default)]
    timeout_s: Option<u64>,
    /// Inject a note instead of waiting for a person (checks the measurement itself).
    #[serde(default)]
    rehearse: bool,
}

async fn measure_strike(State(app): S, body: Option<Json<StrikeBody>>) -> R {
    let (timeout, rehearse) = body
        .map(|Json(b)| (b.timeout_s.unwrap_or(60), b.rehearse))
        .unwrap_or((60, false));
    let v = tokio::task::spawn_blocking(move || app.measure_strike(timeout, rehearse))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    ok(v)
}

async fn measure_cue(State(app): S) -> R {
    let plan = app.devmgr.strike_plan();
    ok(json!({ "cue": crate::measure::cue(plan.as_ref(), false), "plan": plan }))
}

async fn midi_inputs(State(app): S) -> R {
    ok(app.midi_inputs_json())
}

#[derive(Deserialize)]
struct Run {
    run: bool,
}

async fn engine(State(app): S, Json(b): Json<Run>) -> R {
    app.engine_run(b.run).map_err(bad)?;
    ok(json!({ "running": b.run }))
}

async fn panic(State(app): S) -> R {
    app.send(tbase_synth::Cmd::Panic).map_err(bad)?;
    app.event("info", "panic: all sound off");
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct Db {
    db: f32,
}

async fn master(State(app): S, Json(b): Json<Db>) -> R {
    let db = app.set_master(b.db).map_err(bad)?;
    ok(json!({ "master_db": db }))
}

async fn akwf_groups(State(app): S) -> R {
    ok(
        json!({ "root": app.library.root.display().to_string(), "available": app.library.available(), "source": app.library.source_note(), "groups": app.library.groups() }),
    )
}

async fn akwf_files(State(app): S, Path(group): Path<String>) -> R {
    ok(json!({ "files": app.library.files(&group).map_err(bad)? }))
}

#[derive(Deserialize)]
struct Prev {
    path: String,
    points: Option<usize>,
}

async fn akwf_preview(State(app): S, Query(q): Query<Prev>) -> R {
    ok(
        json!({ "points": app.library.preview(&q.path, q.points.unwrap_or(128).clamp(16, 1024)).map_err(bad)? }),
    )
}

async fn graph(State(app): S) -> R {
    ok(json!({ "backend": app.backend.name(), "ports": app.backend.graph() }))
}

#[derive(Deserialize)]
struct Link {
    from: String,
    to: String,
}

async fn mixer(State(app): S) -> R {
    let a = app.clone();
    ok(tokio::task::spawn_blocking(move || a.mixer_json())
        .await
        .map_err(|e| bad(e.to_string()))?)
}

async fn meters(State(app): S) -> R {
    ok(app.meters_json())
}

#[derive(Deserialize)]
struct MixSet {
    name: String,
    volume: Option<f32>,
    mute: Option<bool>,
}

async fn mixer_set(State(app): S, Path(id): Path<u32>, Json(b): Json<MixSet>) -> R {
    let a = app.clone();
    let n = tokio::task::spawn_blocking(move || a.mixer.set(id, &b.name, b.volume, b.mute))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    app.event(
        "info",
        format!(
            "{}: volume {} {}",
            n.label,
            n.volume
                .map(|v| format!("{:.0}% ({:.1} dB)", v * 100.0, crate::mixer::cubic_db(v)))
                .unwrap_or("-".into()),
            if n.mute == Some(true) { "(muted)" } else { "" }
        ),
    );
    ok(json!(n))
}

async fn graph_connect(State(app): S, Json(mut l): Json<Link>) -> R {
    l.from = crate::audio::canon_port(&l.from);
    l.to = crate::audio::canon_port(&l.to);
    app.backend.connect(&l.from, &l.to).map_err(bad)?;
    app.event("info", format!("linked {} -> {}", l.from, l.to));
    ok(json!({ "ok": true }))
}

async fn graph_disconnect(State(app): S, Json(mut l): Json<Link>) -> R {
    l.from = crate::audio::canon_port(&l.from);
    l.to = crate::audio::canon_port(&l.to);
    app.backend.disconnect(&l.from, &l.to).map_err(bad)?;
    app.event("info", format!("unlinked {} -> {}", l.from, l.to));
    ok(json!({ "ok": true }))
}

async fn settings_get(State(app): S) -> R {
    let s = app.settings();
    let (state, text) = s.archive_status();
    ok(json!({ "settings": s, "archive_state": state, "archive_text": text }))
}

async fn settings_put(State(app): S, Json(mut s): Json<Settings>) -> R {
    if let Err(e) = tbase_core::settings::System::parse_profile(&s.system.profile) {
        return Err(bad(e));
    }
    if !["UDPv4", "L2"].contains(&s.system.ptp_transport.as_str()) {
        return Err(bad("system.ptp_transport must be UDPv4 or L2"));
    }
    s.updates.validate().map_err(bad)?;
    s.radio.validate().map_err(bad)?;
    s.system.normalize();
    let was_updates_mode = app.settings().updates.mode;
    let was = app.settings().system;
    let changed = s.system.profile != was.profile;
    let updates_mode = s.updates.mode.clone();
    app.put_settings(s).map_err(bad)?;
    if (updates_mode == "off") != (was_updates_mode == "off") {
        crate::updates::sync_timer(updates_mode);
    }
    if app.settings().system != was {
        // systemctl, tbase-airplay and ethtool can take seconds: never in the request path.
        let a = app.clone();
        std::thread::spawn(move || crate::aoip::apply_profile_changed(&a, changed));
    }
    settings_get(State(app)).await
}

async fn updates_get(State(app): S) -> R {
    let u = app.settings().updates;
    ok(
        tokio::task::spawn_blocking(move || crate::updates::status_json(&u))
            .await
            .map_err(bad)?,
    )
}

async fn updates_check() -> R {
    crate::updates::start("check").map_err(bad)?;
    ok(json!({ "ok": true, "started": "check" }))
}

async fn updates_apply(State(app): S) -> R {
    crate::updates::start("apply").map_err(bad)?;
    app.event(
        "info",
        "update: apply started (the console restarts if a newer build installs)".to_string(),
    );
    ok(json!({ "ok": true, "started": "apply" }))
}

async fn updates_rollback(State(app): S) -> R {
    crate::updates::start("rollback").map_err(bad)?;
    app.event(
        "info",
        "update: rollback started (the console restarts)".to_string(),
    );
    ok(json!({ "ok": true, "started": "rollback" }))
}

async fn aoip_get(State(app): S) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::aoip::status_json(&app))
            .await
            .map_err(bad)?,
    )
}

async fn aoip_put(State(app): S, Json(c): Json<crate::aoip::Aoip>) -> R {
    crate::aoip::put(&app, c).map_err(bad)?;
    ok(json!({ "ok": true, "config": crate::aoip::config() }))
}

async fn aoip_off(State(app): S) -> R {
    crate::aoip::all_off(&app).map_err(bad)?;
    ok(json!({ "ok": true }))
}

async fn aoip_discover() -> R {
    crate::aoip::discover();
    ok(json!({ "ok": true, "seconds": 60 }))
}

// ---- Output chain (eq.rs) and measurement (eqmeasure.rs). Anything that talks to systemd or
// PipeWire runs on a blocking thread so the console stays responsive.

async fn eq_get(State(app): S) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::eq::status_json(&app))
            .await
            .map_err(bad)?,
    )
}

async fn eq_put(State(app): S, Path(id): Path<String>, Json(mut c): Json<crate::eq::Chain>) -> R {
    c.id = id;
    ok(
        tokio::task::spawn_blocking(move || crate::eq::put_chain(&app, c))
            .await
            .map_err(bad)?
            .map_err(bad)?,
    )
}

async fn eq_delete(State(app): S, Path(id): Path<String>) -> R {
    tokio::task::spawn_blocking(move || crate::eq::delete_chain(&app, &id))
        .await
        .map_err(bad)?
        .map_err(bad)?;
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct OnBody {
    on: bool,
}

async fn eq_enabled(State(app): S, Path(id): Path<String>, Json(b): Json<OnBody>) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::eq::set_enabled(&app, &id, b.on))
            .await
            .map_err(bad)?
            .map_err(bad)?,
    )
}

async fn eq_flat(State(app): S, Path(id): Path<String>) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::eq::flat(&app, &id))
            .await
            .map_err(bad)?
            .map_err(bad)?,
    )
}

#[derive(Deserialize)]
struct EqImportBody {
    text: String,
    #[serde(default = "eq_yes")]
    replace: bool,
}

fn eq_yes() -> bool {
    true
}

async fn eq_import(State(app): S, Path(id): Path<String>, Json(b): Json<EqImportBody>) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::eq::import_text(&app, &id, &b.text, b.replace))
            .await
            .map_err(bad)?
            .map_err(bad)?,
    )
}

async fn eq_export(Path(id): Path<String>) -> R {
    let t = crate::eq::export_text(&id).map_err(bad)?;
    ok(json!({ "text": t }))
}

async fn eq_check(Path(id): Path<String>) -> R {
    ok(tokio::task::spawn_blocking(move || crate::eq::check(&id))
        .await
        .map_err(bad)?
        .map_err(bad)?)
}

#[derive(Deserialize)]
struct TapBody {
    tap: String,
}

async fn eq_tap(State(app): S, Json(b): Json<TapBody>) -> R {
    ok(crate::eq::set_tap(&app, &b.tap).map_err(bad)?)
}

async fn eq_mic(State(app): S) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::eqmeasure::mic_json(&app))
            .await
            .map_err(bad)?,
    )
}

#[derive(Deserialize)]
struct CalBody {
    text: String,
    #[serde(default)]
    orientation: String,
}

async fn eq_cal_import(State(app): S, Json(b): Json<CalBody>) -> R {
    let o = if b.orientation.is_empty() {
        "0deg".to_string()
    } else {
        b.orientation
    };
    ok(crate::eqmeasure::import_cal(&app, &b.text, &o).map_err(bad)?)
}

#[derive(Deserialize)]
struct CalFetchBody {
    serial: String,
}

async fn eq_cal_fetch(State(app): S, Json(b): Json<CalFetchBody>) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::eqmeasure::fetch_cal(&app, &b.serial))
            .await
            .map_err(bad)?
            .map_err(bad)?,
    )
}

async fn eq_cal_get(State(app): S, Path(id): Path<String>) -> R {
    ok(crate::eqmeasure::cal_json(&app, &id).map_err(bad)?)
}

async fn eq_cal_delete(State(app): S, Path(id): Path<String>) -> R {
    crate::eqmeasure::delete_cal(&app, &id).map_err(bad)?;
    ok(json!({ "ok": true }))
}

async fn eq_measure_get() -> R {
    ok(crate::eqmeasure::job_json())
}

async fn eq_measure_start(State(app): S, Json(r): Json<crate::eqmeasure::Request>) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::eqmeasure::start(&app, r))
            .await
            .map_err(bad)?
            .map_err(bad)?,
    )
}

async fn eq_measure_cancel() -> R {
    ok(crate::eqmeasure::cancel().map_err(bad)?)
}

async fn eq_measurements(State(app): S) -> R {
    ok(json!({ "measurements": crate::eqmeasure::list(&app) }))
}

async fn eq_measurement_get(State(app): S, Path(id): Path<String>) -> R {
    ok(crate::eqmeasure::get(&app, &id).map_err(bad)?)
}

async fn eq_measurement_delete(State(app): S, Path(id): Path<String>) -> R {
    crate::eqmeasure::delete(&app, &id).map_err(bad)?;
    ok(json!({ "ok": true }))
}

async fn net_ptp(State(app): S) -> R {
    ok(
        tokio::task::spawn_blocking(move || crate::aoip::ptp_json(&app))
            .await
            .map_err(bad)?,
    )
}

#[derive(Deserialize)]
struct RecBody {
    on: bool,
    /// auto (default) | player | synth
    #[serde(default)]
    from: String,
    /// Start a synth take even when an armed input is not attached.
    #[serde(default)]
    allow_missing: bool,
}

async fn record_ready(State(app): S) -> R {
    ok(tokio::task::spawn_blocking(move || app.record_ready_json())
        .await
        .map_err(|e| bad(e.to_string()))?)
}

async fn record_preview(State(app): S) -> R {
    ok(tokio::task::spawn_blocking(move || {
        app.record_preview_touch();
        app.record_ready_json()
    })
    .await
    .map_err(|e| bad(e.to_string()))?)
}

async fn audio_recovery(State(app): S) -> R {
    ok(app.audio_recovery_json())
}

async fn audio_restart(State(app): S) -> R {
    ok(
        tokio::task::spawn_blocking(move || app.restart_audio_devices("manual"))
            .await
            .map_err(|e| bad(e.to_string()))?
            .map_err(bad)?,
    )
}

async fn record_toggle(State(app): S, Json(b): Json<RecBody>) -> R {
    // Starting a take may wait a moment for an armed input to come up (see App::record).
    let a = app.clone();
    let from = if b.from.is_empty() {
        "auto".to_string()
    } else {
        b.from
    };
    if !matches!(from.as_str(), "auto" | "player" | "synth") {
        return Err(bad("from: auto, player or synth"));
    }
    ok(
        tokio::task::spawn_blocking(move || a.record_from(b.on, &from, b.allow_missing))
            .await
            .map_err(|e| bad(e.to_string()))?
            .map_err(bad)?,
    )
}

async fn recording_audio(
    State(app): S,
    Path(id): Path<String>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    if !tbase_core::legacy::is_rec_id(&id)
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(bad("bad recording id"));
    }
    let p = app.recordings_dir().join(&id).join(format!("{id}.wav"));
    let meta = std::fs::metadata(&p).map_err(|_| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no such recording" })),
        )
    })?;
    if meta.len() > 512 * 1024 * 1024 {
        return Err(bad(
            "recording is too large to play in the browser; copy it from the device",
        ));
    }
    let body = tokio::task::spawn_blocking(move || std::fs::read(&p))
        .await
        .map_err(bad)?
        .map_err(bad)?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/wav"),
            (header::CACHE_CONTROL, "private, max-age=3600"),
        ],
        body,
    )
        .into_response())
}

async fn recordings(State(app): S) -> R {
    ok(
        json!({ "location": app.recordings_dir().display().to_string(), "recordings": record::list(&app.recordings_dir()) }),
    )
}

fn accept_gzip(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').any(|t| t.trim().starts_with("gzip")))
        .unwrap_or(false)
}

fn gzip_bytes(raw: &[u8]) -> Option<Vec<u8>> {
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;
    let mut enc = GzEncoder::new(Vec::with_capacity(raw.len() / 2 + 16), Compression::fast());
    enc.write_all(raw).ok()?;
    enc.finish().ok()
}

/// Cached gzip of an embedded console file (or index.html, keyed by build).
fn gzip_cached(key: &str, raw: &[u8]) -> Option<std::sync::Arc<[u8]>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<[u8]>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(g) = cache.lock() {
        if let Some(v) = g.get(key) {
            return Some(v.clone());
        }
    }
    let z = gzip_bytes(raw)?;
    let arc: Arc<[u8]> = z.into();
    if let Ok(mut g) = cache.lock() {
        g.insert(key.to_string(), arc.clone());
    }
    Some(arc)
}

fn static_response(
    mime: &str,
    cache_control: &str,
    etag: Option<&str>,
    body: impl Into<axum::body::Bytes>,
    gzip: bool,
) -> Response {
    let mut resp = axum::http::Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, cache_control)
        .header(header::VARY, "Accept-Encoding");
    if let Some(e) = etag {
        resp = resp.header(header::ETAG, e);
    }
    if gzip {
        resp = resp.header(header::CONTENT_ENCODING, "gzip");
    }
    resp.body(Body::from(body.into()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Caching: index.html and unversioned URLs are `no-cache` with an ETag (the build id), so
/// browsers revalidate and get a 304 when nothing changed. URLs carrying `?v=<current
/// build>` (as written into index.html) are immutable for a year. A `?v=` naming another
/// build gets the current file with `no-cache`. JS, CSS, HTML, JSON, SVG and the
/// web manifest are gzip-compressed when the client asks for it.
async fn static_file(uri: Uri, headers: axum::http::HeaderMap) -> Response {
    let path = uri.path();
    let p = if path == "/" { "/index.html" } else { path };
    let Some((mime, body)) = assets::get(p) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let build = assets::build_id();
    let versioned = p != "/index.html"
        && uri
            .query()
            .is_some_and(|q| q.split('&').any(|kv| kv.strip_prefix("v=") == Some(build)));
    let etag = format!("\"{build}\"");
    let compressible = mime.starts_with("text/")
        || mime.contains("javascript")
        || mime.contains("json")
        || mime == "image/svg+xml"
        || mime == "application/manifest+json";
    let want_gzip = compressible && accept_gzip(&headers);
    let matched = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(',')
                .any(|t| t.trim().trim_start_matches("W/") == etag)
        });
    let cache_control = if versioned {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    if !versioned && matched {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::CONTENT_TYPE, mime.to_string()),
                (header::CACHE_CONTROL, cache_control.to_string()),
                (header::ETAG, etag.clone()),
                (header::VARY, "Accept-Encoding".into()),
            ],
            "",
        )
            .into_response();
    }
    let (raw, gz_key): (std::borrow::Cow<'_, [u8]>, String) = if p == "/index.html" {
        (
            std::borrow::Cow::Owned(assets::index_html().into_bytes()),
            format!("index:{build}"),
        )
    } else {
        (std::borrow::Cow::Borrowed(body), p.to_string())
    };
    let etag_hdr = if versioned { None } else { Some(etag.as_str()) };
    if want_gzip {
        if let Some(z) = gzip_cached(&gz_key, &raw) {
            return static_response(mime, cache_control, etag_hdr, z.to_vec(), true);
        }
    }
    static_response(mime, cache_control, etag_hdr, raw.into_owned(), false)
}

// ------------------------------------------------------------------ Trillium Zero mapping

fn parse_values(v: &Value) -> Result<Vec<(u8, u16)>, String> {
    let obj = v
        .as_object()
        .ok_or("values: an object of setting → value")?;
    let mut out = vec![];
    for (k, x) in obj {
        let spec = tbase_core::zero_map::lookup(k).ok_or_else(|| format!("unknown setting {k}"))?;
        let n = match x {
            Value::Number(n) => n
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or_else(|| format!("{k}: bad number"))?,
            Value::String(t) => tbase_core::zero_map::parse_value(spec, t)?,
            Value::Bool(b) => *b as u16,
            _ => return Err(format!("{k}: number or text")),
        };
        tbase_core::zero_map::validate(spec.id, n)?;
        out.push((spec.id, n));
    }
    Ok(out)
}

async fn zero_presets(State(app): S) -> R {
    ok(json!({ "presets": app.devmgr.presets() }))
}

#[derive(Deserialize)]
struct PresetSave {
    name: String,
    #[serde(default)]
    values: Option<Value>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    scene: String,
}

async fn zero_preset_save(State(app): S, Json(b): Json<PresetSave>) -> R {
    let values = match (&b.values, &b.key) {
        (Some(v), _) => parse_values(v).map_err(bad)?,
        (None, Some(k)) => app.devmgr.live_values(k),
        _ => return Err(bad("values or key")),
    };
    if values.is_empty() {
        return Err(bad("no settings to save"));
    }
    ok(app
        .devmgr
        .save_preset(&b.name, &values, &b.scene)
        .map_err(bad)?)
}

async fn zero_preset_delete(State(app): S, Path(id): Path<String>) -> R {
    ok(app.devmgr.delete_preset(&id).map_err(bad)?)
}

#[derive(Deserialize)]
struct SettingsBody {
    values: Value,
    #[serde(default = "yes")]
    save: bool,
}
fn yes() -> bool {
    true
}

async fn device_settings(State(app): S, Path(key): Path<String>, Json(b): Json<SettingsBody>) -> R {
    let vals = parse_values(&b.values).map_err(bad)?;
    let a = app.clone();
    let k = key.clone();
    let v = tokio::task::spawn_blocking(move || a.devmgr.set_values(&k, &vals, b.save, None))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    let n = v["sent"].as_array().map(|x| x.len()).unwrap_or(0);
    if n > 0 {
        app.event(
            "info",
            format!("Trillium Zero ({key}): {n} setting(s) changed from the console"),
        );
    }
    ok(v)
}

#[derive(Deserialize)]
struct PresetApply {
    id: String,
    #[serde(default = "yes")]
    scene: bool,
}

async fn device_preset(State(app): S, Path(key): Path<String>, Json(b): Json<PresetApply>) -> R {
    let p = app
        .devmgr
        .presets()
        .into_iter()
        .find(|p| p.id == b.id)
        .ok_or_else(|| bad(format!("no preset {}", b.id)))?;
    let a = app.clone();
    let k = key.clone();
    let vals = p.values.clone();
    let name = p.name.clone();
    let mut v =
        tokio::task::spawn_blocking(move || a.devmgr.set_values(&k, &vals, true, Some(&name)))
            .await
            .map_err(|e| bad(e.to_string()))?
            .map_err(bad)?;
    if b.scene && !p.scene.is_empty() {
        match app.load_scene(&p.scene) {
            Ok(_) => v["scene"] = json!(p.scene),
            Err(e) => v["scene_error"] = json!(e),
        }
    }
    app.event(
        "info",
        format!(
            "Trillium Zero ({key}): mapping \"{}\" applied{}",
            p.name,
            if b.scene && !p.scene.is_empty() {
                format!(", scene \"{}\" loaded", p.scene)
            } else {
                String::new()
            }
        ),
    );
    ok(v)
}

async fn device_export(State(app): S, Path(key): Path<String>) -> R {
    let vals = app.devmgr.live_values(&key);
    if vals.is_empty() {
        return Err(bad("no settings read from this device yet"));
    }
    ok(tbase_core::zero_map::to_trill_preset(
        &key,
        &format!("Trillium Base {key}"),
        &vals,
    ))
}

#[derive(Deserialize)]
struct ImportBody {
    preset: Value,
    #[serde(default = "yes")]
    save: bool,
}

async fn device_import(State(app): S, Path(key): Path<String>, Json(b): Json<ImportBody>) -> R {
    let (name, vals) = tbase_core::zero_map::from_trill_preset(&b.preset).map_err(bad)?;
    let a = app.clone();
    let k = key.clone();
    let n2 = name.clone();
    let mut v =
        tokio::task::spawn_blocking(move || a.devmgr.set_values(&k, &vals, b.save, Some(&n2)))
            .await
            .map_err(|e| bad(e.to_string()))?
            .map_err(bad)?;
    v["name"] = json!(name);
    ok(v)
}

#[derive(Deserialize)]
struct ActionBody {
    action: String,
}

async fn device_action(State(app): S, Path(key): Path<String>, Json(b): Json<ActionBody>) -> R {
    let a = app.clone();
    let v = tokio::task::spawn_blocking(move || a.devmgr.action(&key, &b.action))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    ok(v)
}

#[derive(Deserialize)]
struct AutoBody {
    manual: bool,
}

async fn device_auto(State(app): S, Path(key): Path<String>, Json(b): Json<AutoBody>) -> R {
    ok(app.devmgr.set_manual(&key, b.manual).map_err(bad)?)
}

// ------------------------------------------------------------------ firmware

#[derive(Deserialize)]
struct FwQ {
    #[serde(default)]
    refresh: Option<u8>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

async fn firmware_status(State(app): S, Query(q): Query<FwQ>) -> R {
    let a = app.clone();
    let refresh = q.refresh.unwrap_or(0) == 1;
    if refresh {
        app.settings()
            .net_allows(tbase_core::netpolicy::Feature::FirmwareRelease)
            .map_err(bad)?;
    }
    let v = tokio::task::spawn_blocking(move || {
        if refresh {
            crate::firmware::latest(&a, true);
        }
        crate::firmware::status(&a)
    })
    .await
    .map_err(|e| bad(e.to_string()))?;
    ok(v)
}

async fn firmware_check(State(app): S, Query(q): Query<FwQ>, body: axum::body::Bytes) -> R {
    let a = app.clone();
    let v = tokio::task::spawn_blocking(move || {
        crate::firmware::check(&a, q.name.as_deref(), q.path.as_deref(), &body)
    })
    .await
    .map_err(|e| bad(e.to_string()))?
    .map_err(bad)?;
    ok(v)
}

#[derive(Deserialize)]
struct FwUpdate {
    key: String,
    name: String,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    allow_downgrade: bool,
}

async fn firmware_update(State(app): S, Json(b): Json<FwUpdate>) -> R {
    let a = app.clone();
    app.event(
        "warn",
        format!(
            "Trillium Zero ({}): firmware update to {} requested",
            b.key, b.name
        ),
    );
    let v = tokio::task::spawn_blocking(move || {
        crate::firmware::update(&a, &b.key, &b.name, b.confirm, b.allow_downgrade)
    })
    .await
    .map_err(|e| bad(e.to_string()))?
    .map_err(bad)?;
    app.event("info", format!("Trillium Zero firmware update: {}", v));
    ok(v)
}

async fn firmware_boards(State(app): S, Query(q): Query<FwQ>) -> R {
    let a = app.clone();
    let refresh = q.refresh.unwrap_or(0) == 1;
    if refresh {
        app.settings()
            .net_allows(tbase_core::netpolicy::Feature::FirmwareRelease)
            .map_err(bad)?;
    }
    let v = tokio::task::spawn_blocking(move || {
        if refresh {
            crate::firmware::latest(&a, true);
        }
        crate::firmware::boards(&a)
    })
    .await
    .map_err(|e| bad(e.to_string()))?
    .map_err(bad)?;
    ok(v)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FwFetch {
    source: String,
}

async fn firmware_fetch(State(app): S, Json(b): Json<FwFetch>) -> R {
    let a = app.clone();
    let v = tokio::task::spawn_blocking(move || crate::firmware::fetch(&a, &b.source))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    app.event(
        "info",
        format!(
            "Firmware: stored {} ({})",
            v["name"].as_str().unwrap_or("?"),
            v["version"].as_str().unwrap_or("version unknown")
        ),
    );
    ok(v)
}

async fn firmware_upload(State(app): S, Query(q): Query<FwQ>, body: axum::body::Bytes) -> R {
    let a = app.clone();
    let name = q.name.unwrap_or_default();
    let v = tokio::task::spawn_blocking(move || crate::firmware::upload(&a, &name, &body))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    ok(v)
}

async fn firmware_plan(State(app): S, Json(b): Json<crate::firmware::Req>) -> R {
    let a = app.clone();
    let v = tokio::task::spawn_blocking(move || crate::firmware::plan(&a, &b))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    ok(json!(v))
}

async fn firmware_flash(State(app): S, Json(b): Json<crate::firmware::Req>) -> R {
    let a = app.clone();
    let v = tokio::task::spawn_blocking(move || crate::firmware::start(a, b))
        .await
        .map_err(|e| bad(e.to_string()))?
        .map_err(bad)?;
    ok(v)
}

async fn firmware_job() -> R {
    ok(crate::firmware::job())
}

// ------------------------------------------------------------------ first-run setup progress

const SETUP_IDS: &[&str] = &["pair", "name", "sound", "play", "access", "save"];

async fn setup_get(State(app): S) -> R {
    let p = app.paths.config.join("setup.json");
    let v = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({ "done": [], "skipped": [] }));
    ok(v)
}

async fn setup_put(State(app): S, Json(b): Json<Value>) -> R {
    let pick = |k: &str| -> Vec<String> {
        b[k].as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .filter(|x| SETUP_IDS.contains(x))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let v = json!({ "done": pick("done"), "skipped": pick("skipped"), "dismissed": b["dismissed"].as_bool().unwrap_or(false) });
    crate::paths::write_atomic(
        &app.paths.config.join("setup.json"),
        serde_json::to_string_pretty(&v).unwrap().as_bytes(),
    )
    .map_err(bad)?;
    ok(v)
}

// ------------------------------------------------------------------ MIDI router, monitor, engines

async fn router_get(State(app): S) -> R {
    app.router_refresh(false);
    ok(app.router_json())
}

fn router_save(app: &App, c: tbase_core::midi_router::RouterConfig) -> R {
    app.router.set_config(c).map_err(bad)?;
    app.router_refresh(true);
    ok(app.router_json())
}

async fn router_put(State(app): S, Json(mut c): Json<tbase_core::midi_router::RouterConfig>) -> R {
    c.format = "tbase-midi-router".into();
    c.version = 1;
    router_save(&app, c)
}

async fn router_reset(State(app): S) -> R {
    router_save(&app, Default::default())
}

async fn route_add(State(app): S, Json(mut r): Json<tbase_core::midi_router::RouteCfg>) -> R {
    let mut c = app.router.config();
    if r.id.is_empty() || c.routes.iter().any(|x| x.id == r.id) {
        let base = if r.name.is_empty() {
            format!("{}-to-{}", r.from, r.to)
        } else {
            r.name.clone()
        };
        r.id = c.new_id(&base.replace(['*', ' ', '/', ':'], "-"));
    }
    c.routes.push(r);
    router_save(&app, c)
}

async fn route_put(
    State(app): S,
    Path(id): Path<String>,
    Json(mut r): Json<tbase_core::midi_router::RouteCfg>,
) -> R {
    let mut c = app.router.config();
    let i = c
        .routes
        .iter()
        .position(|x| x.id == id)
        .ok_or_else(|| bad("no such route"))?;
    r.id = id;
    c.routes[i] = r;
    router_save(&app, c)
}

async fn route_delete(State(app): S, Path(id): Path<String>) -> R {
    let mut c = app.router.config();
    let n = c.routes.len();
    c.routes.retain(|x| x.id != id);
    if c.routes.len() == n {
        return Err(bad("no such route"));
    }
    router_save(&app, c)
}

async fn profile_put(State(app): S, Json(p): Json<tbase_core::midi_router::Profile>) -> R {
    let mut c = app.router.config();
    match c.profiles.iter().position(|x| x.matches == p.matches) {
        Some(i) => c.profiles[i] = p,
        None => c.profiles.push(p),
    }
    router_save(&app, c)
}

#[derive(Deserialize)]
struct MatchQ {
    matches: String,
}

async fn profile_delete(State(app): S, Query(q): Query<MatchQ>) -> R {
    let mut c = app.router.config();
    c.profiles.retain(|x| x.matches != q.matches);
    router_save(&app, c)
}

#[derive(Deserialize)]
struct MonQ {
    #[serde(default)]
    since: u64,
    #[serde(default)]
    limit: Option<usize>,
}

async fn monitor_get(State(app): S, Query(q): Query<MonQ>) -> R {
    let ev = app.router.since(q.since, q.limit.unwrap_or(500).min(5000));
    let last = ev.last().map(|e| e.seq).unwrap_or(q.since);
    ok(json!({ "events": ev, "last": last, "kept": crate::router::HISTORY }))
}

async fn monitor_clear(State(app): S) -> R {
    app.router.clear();
    ok(json!({ "ok": true }))
}

async fn monitor_csv(State(app): S) -> Response {
    let name = format!(
        "midi-monitor-{}.csv",
        crate::timefmt::iso_local(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        )
        .replace(':', "")
        .replace('T', "-")
    );
    (
        [
            (
                axum::http::header::CONTENT_TYPE,
                "text/csv; charset=utf-8".to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
        ],
        app.router.csv(),
    )
        .into_response()
}

async fn engines_get(State(app): S) -> R {
    let sinks = app.backend.midi_sinks();
    let running = crate::router::Router::engine_ports(&sinks);
    ok(json!({
        "engines": crate::engines::status(&app.paths.config, &running),
        "soundfonts": crate::engines::soundfonts(),
        "zyn_instruments": crate::engines::zyn_instruments(),
        "gm_programs": crate::engines::GM_PROGRAMS.to_vec(),
    }))
}

async fn engine_start(State(app): S, Path(id): Path<String>) -> R {
    crate::engines::start(&id).map_err(bad)?;
    app.event("info", format!("engine {id} started"));
    ok(json!({ "ok": true }))
}

async fn engine_stop(State(app): S, Path(id): Path<String>) -> R {
    crate::engines::stop(&id).map_err(bad)?;
    app.event("info", format!("engine {id} stopped"));
    app.router_refresh(true);
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct SoundB {
    file: String,
}

async fn engine_sound(State(app): S, Path(id): Path<String>, Json(b): Json<SoundB>) -> R {
    crate::engines::set_sound(&app.paths.config, &id, &b.file).map_err(bad)?;
    app.event(
        "info",
        format!(
            "engine {id}: sound {}",
            b.file.rsplit('/').next().unwrap_or("")
        ),
    );
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct ProgB {
    channel: u8,
    program: u8,
    #[serde(default)]
    bank: Option<u8>,
}

async fn engine_program(State(app): S, Path(id): Path<String>, Json(b): Json<ProgB>) -> R {
    if !(1..=16).contains(&b.channel) || b.program > 127 {
        return Err(bad("channel 1-16, program 0-127"));
    }
    app.router_refresh(false);
    let ch = b.channel - 1;
    if let Some(bank) = b.bank {
        app.router
            .send_to_engine(&id, &[0xB0 | ch, 0, bank.min(127)])
            .map_err(bad)?;
    }
    app.router
        .send_to_engine(&id, &[0xC0 | ch, b.program])
        .map_err(bad)?;
    ok(json!({ "ok": true }))
}

async fn engine_scene(State(app): S, Path(id): Path<String>) -> R {
    let sc = match id.as_str() {
        "fluidsynth" => tbase_core::Scene::general_midi(),
        "zynaddsubfx" => tbase_core::Scene::zynaddsubfx(),
        _ => return Err(bad("unknown engine")),
    };
    if app.store.load(&sc.name).is_err() {
        app.store.save(&sc, &sc.name).map_err(bad)?;
    }
    let applied = app.load_scene(&sc.name).map_err(bad)?;
    ok(json!({ "ok": true, "scene": applied.name }))
}

/// A one-time pairing code for another phone, tablet or computer (docs/enrollment.md).
/// Idempotent: repeated requests return the active code while it has a minute left;
/// body {"new": true} replaces it. Never blocks the async workers.
async fn pair_code(State(app): S, body: axum::body::Bytes) -> R {
    use crate::enroll::{display, IssueMode, TTL_SECS};
    let rotate = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| v.get("new").and_then(|n| n.as_bool()))
        .unwrap_or(false);
    let mode = if rotate {
        IssueMode::Rotate
    } else {
        IssueMode::Reuse
    };
    let mut gate = pair_gate().lock().await;
    let store = enroll_store(&app);
    let now = crate::enroll::now_secs();
    let issued = enroll_blocking(move || store.issue(mode, now)).await?;
    let shown = display(&issued.code);
    drop(issued.code);
    let url = format!("http://{}.local:{}/#pair={shown}", app.hostname, app.port);
    let svg = match gate.as_ref() {
        Some((u, svg)) if *u == url => svg.clone(),
        _ => {
            let u = url.clone();
            let svg = tokio::task::spawn_blocking(move || qr_svg(&u))
                .await
                .ok()
                .flatten();
            *gate = Some((url.clone(), svg.clone()));
            svg
        }
    };
    drop(gate);
    if !issued.reused {
        app.event("info", "pairing code created for another device");
    }
    let left = issued.expires.saturating_sub(now);
    ok(
        json!({ "code": shown, "url": url, "expires": issued.expires, "ttl": left, "max_ttl": TTL_SECS, "reused": issued.reused, "qr_svg": svg }),
    )
}

/// Enrollment state without the code: {"state": "idle"} or {"state": "pending", ...}.
async fn pair_status(State(app): S) -> R {
    let store = enroll_store(&app);
    let now = crate::enroll::now_secs();
    let phase = enroll_blocking(move || store.status(now)).await?;
    ok(match phase {
        crate::enroll::Phase::Idle => json!({ "state": "idle" }),
        crate::enroll::Phase::Pending { expires, fails } => {
            json!({ "state": "pending", "expires": expires, "ttl": expires.saturating_sub(now), "failed_attempts": fails })
        }
    })
}

/// Withdraw the active pairing code.
async fn pair_cancel(State(app): S) -> R {
    let mut gate = pair_gate().lock().await;
    let store = enroll_store(&app);
    let now = crate::enroll::now_secs();
    let had = enroll_blocking(move || store.cancel(now)).await?;
    *gate = None;
    drop(gate);
    if had {
        app.event("info", "pairing code withdrawn");
    }
    ok(json!({ "ok": true, "cancelled": had }))
}

#[cfg(test)]
mod recovery_auth_tests {
    use super::*;
    use std::io::{Read, Write};

    fn raw(addr: std::net::SocketAddr, req: String) -> String {
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn public_paths_are_exact() {
        for p in [
            "/info",
            "/api/v1/info",
            "/endpoints",
            "/pair/redeem",
            "/api/v1/pair/redeem",
        ] {
            assert!(public_path(p), "{p}");
        }
        for p in [
            "/recovery/reset/info",
            "/api/v1/recovery/reset/info",
            "/recovery/restart",
            "/api/v1/recovery/rollback",
            "/x/endpoints",
            "/pair/redeem/x",
        ] {
            assert!(!public_path(p), "{p} must need the token");
        }
    }

    /// The recovery routes behind the same token gate and Host/Origin guard as the console.
    #[tokio::test(flavor = "multi_thread")]
    async fn recovery_routes_need_token_and_same_origin() {
        let g = Arc::new(crate::security::Guard::new("tbase"));
        let api = Router::new()
            .route(
                "/recovery/reset/{feature}",
                post(|Path(f): Path<String>| async move { f }),
            )
            .route("/recovery/restart", post(|| async { "restart" }))
            .route_layer(middleware::from_fn(|req: Request, next: Next| async move {
                gate("s3cret-token", req, next).await
            }));
        let app = Router::new()
            .nest(API_PREFIX, api)
            .route("/recovery", get(crate::recovery::page))
            .layer(middleware::from_fn_with_state(g, crate::security::guard));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let h = format!("127.0.0.1:{}", addr.port());
        let r = tokio::task::spawn_blocking(move || {
            let ask = |method: &str, path: &str, host: &str, extra: &str| {
                raw(addr, format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: 0\r\n{extra}\r\n"))
            };
            let bearer = "Authorization: Bearer s3cret-token\r\n";
            vec![
                ask("POST", "/api/v1/recovery/reset/enrollment", &h, ""),
                ask("POST", "/api/v1/recovery/reset/enrollment", &h, "Authorization: Bearer wrong\r\n"),
                ask("POST", "/api/v1/recovery/reset/enrollment", &h, bearer),
                ask("POST", "/api/v1/recovery/reset/info", &h, ""),
                ask("POST", "/api/v1/recovery/restart", &h, &format!("{bearer}Origin: http://evil.example\r\n")),
                ask("POST", "/api/v1/recovery/restart", "evil.example.com", bearer),
                ask("POST", "/api/v1/recovery/restart", &h, &format!("{bearer}Origin: http://{h}\r\n")),
                ask("GET", "/recovery", &h, ""),
            ]
        })
        .await
        .unwrap();
        assert!(r[0].starts_with("HTTP/1.1 401"), "no token: {}", r[0]);
        assert!(r[1].starts_with("HTTP/1.1 401"), "wrong token: {}", r[1]);
        assert!(
            r[2].starts_with("HTTP/1.1 200") && r[2].ends_with("enrollment"),
            "token: {}",
            r[2]
        );
        assert!(
            r[3].starts_with("HTTP/1.1 401"),
            "suffix /info is not public: {}",
            r[3]
        );
        assert!(r[4].starts_with("HTTP/1.1 403"), "cross-origin: {}", r[4]);
        assert!(r[5].starts_with("HTTP/1.1 403"), "rebinding Host: {}", r[5]);
        assert!(r[6].starts_with("HTTP/1.1 200"), "same origin: {}", r[6]);
        assert!(
            r[7].starts_with("HTTP/1.1 200"),
            "/recovery page loads without a token: {}",
            r[7]
        );
        let page = r[7].to_ascii_lowercase();
        assert!(page.contains("cache-control: no-store") && page.contains("x-frame-options: deny"));
        assert!(page.contains("trillium base recovery"));
    }
}

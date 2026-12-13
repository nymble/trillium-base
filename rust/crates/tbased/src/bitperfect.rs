// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Music-only bit-perfect mode (Settings › Audio, off by default).
//!
//! Off: nothing here runs. The player (MPD) converts everything to 48 kHz float with soxr
//! (`format "48000:f:2"` in mpd.conf) and the PipeWire graph stays at 48 kHz, the synth's rate.
//!
//! On: the player sends each file in its own format (the `format` line in mpd.conf is
//! commented out). While the synth is idle, the player volume is 100% and music plays on the
//! DAC only, the graph is switched to the file's rate (`clock.force-rate` in PipeWire's
//! settings metadata), so samples reach the DAC without resampling. As soon as the synth is
//! used (a voice sounds or a MIDI channel message arrives), an input is monitored, a take is
//! recorded, or the volume drops below 100%, the graph goes back to 48 kHz and PipeWire
//! resamples the music. The mode comes back after the synth has been idle for IDLE_S.
//!
//! Changing the mpd.conf line needs a player restart. It is never done while music plays:
//! the edit waits until the player is stopped or paused (MPD restores the queue, position
//! and pause state from its state file), so turning the setting on or off never cuts a song.
//!
//! "bit-perfect" is reported only when the DAC sink also applies no software volume; at a
//! sink level that PipeWire splits into hardware plus a software trim, the line says
//! "native rate" instead.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::state::App;

/// Seconds the synth must be idle before the graph leaves 48 kHz.
pub const IDLE_S: f64 = 10.0;
/// The synth's (and the graph's default) rate.
pub const BASE_RATE: u32 = 48_000;
/// Rates the graph may be switched to (PipeWire's clock.allowed-rates on this unit).
pub const RATES: [u32; 8] = [
    44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000,
];
/// The fixed-rate line in mpd.conf, and the marker added when it is commented out.
const FIXED_FORMAT: &str = "\"48000:f:2\"";
const NATIVE_MARK: &str = "# bit-perfect mode (set by the console)";

static LAST_SYNTH_NS: AtomicU64 = AtomicU64::new(0);
static KICK: AtomicBool = AtomicBool::new(false);
static SNAP: Mutex<Value> = Mutex::new(Value::Null);
static FORCED: Mutex<u32> = Mutex::new(0);
static T0: OnceLock<Instant> = OnceLock::new();

fn now_ns() -> u64 {
    T0.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// Called for every MIDI event the console sees: channel messages (notes, controllers,
/// bends, programs) count as synth activity; clock, active sensing and SysEx do not.
pub fn note_midi(bytes: &[u8]) {
    if let Some(&b) = bytes.first() {
        if (0x80..=0xEF).contains(&b) {
            LAST_SYNTH_NS.store(now_ns().max(1), Ordering::Relaxed);
        }
    }
}

/// Re-evaluate soon (player volume changed, settings saved).
pub fn kick() {
    KICK.store(true, Ordering::Relaxed);
}

/// What the Music page shows: {mode, active, rate, exact, reason}.
pub fn json() -> Value {
    let v = SNAP.lock().unwrap().clone();
    if v.is_null() {
        json!({ "mode": false, "active": false, "rate": 0, "exact": false, "reason": "off" })
    } else {
        v
    }
}

// ------------------------------------------------------------------ mpd.conf

/// mpd.conf with the fixed 48 kHz `format` line active (`native == false`) or commented out.
pub fn conf_with(text: &str, native: bool) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.split_inclusive('\n') {
        let (body, nl) = match line.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (line, ""),
        };
        let indent: String = body.chars().take_while(|c| c.is_whitespace()).collect();
        let t = body.trim_start();
        if native && t.starts_with("format") && t.contains(FIXED_FORMAT) {
            out.push_str(&format!("{indent}# {t}  {NATIVE_MARK}{nl}"));
        } else if !native && t.starts_with("# format") && t.contains(NATIVE_MARK) {
            let orig = t.trim_start_matches("# ").replace(NATIVE_MARK, "");
            out.push_str(&format!("{indent}{}{nl}", orig.trim_end()));
        } else {
            out.push_str(line);
        }
    }
    out
}

/// True when the file sends music in its own format (no active fixed `format` line).
pub fn conf_is_native(text: &str) -> bool {
    !text.lines().any(|l| {
        let t = l.trim_start();
        t.starts_with("format") && t.contains(FIXED_FORMAT)
    }) && text.contains(NATIVE_MARK)
}

// ------------------------------------------------------------------ decision

#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub mode: bool,
    /// The running player sends native formats (its config was applied).
    pub player_native: bool,
    pub playing: bool,
    pub volume: i64,
    /// Decoder rate of the current song (0 when unknown).
    pub rate: u32,
    /// Seconds since the synth was last used (None: not since start).
    pub synth_ago: Option<f64>,
    pub voices: u32,
    pub recording: bool,
    pub monitoring: bool,
    pub dac_only: bool,
    /// A USB capture device is linked in the graph (or the graph cannot be read). A rate
    /// switch makes such a follower re-sync many times (seen on the Yeti Nano), so the
    /// graph never changes rate while one is connected.
    pub usb_capture: bool,
    /// The Spoken player's stream is running. It shares the DAC graph and is resampled (and
    /// time-stretched at any speed other than 1.0), so music is never reported bit-perfect then.
    pub spoken: bool,
    /// An Output chain (EQ, delay) is running: the path is processed, never bit-perfect.
    pub chain: bool,
}

/// The graph rate to use and why: Ok(rate) when music should play at its own rate.
pub fn decide(i: &Inputs) -> Result<u32, &'static str> {
    if !i.mode {
        return Err("off");
    }
    if !i.player_native {
        return Err(
            "waiting for the player to restart (happens when playback is stopped or paused)",
        );
    }
    if !i.playing {
        return Err("not playing");
    }
    if i.volume != 100 {
        return Err("player volume is below 100%");
    }
    if !i.dac_only {
        return Err("music is not on the DAC only");
    }
    if i.recording {
        return Err("recording");
    }
    if i.monitoring {
        return Err("an input is monitored");
    }
    if i.usb_capture {
        return Err("a USB input is connected");
    }
    if i.spoken {
        return Err("the Spoken player is playing");
    }
    if i.chain {
        return Err("an Output chain is on (processed)");
    }
    if i.voices > 0 || i.synth_ago.map(|s| s < IDLE_S).unwrap_or(false) {
        return Err("the synth is in use");
    }
    if !RATES.contains(&i.rate) {
        return Err("this file's rate is not supported by the DAC graph");
    }
    Ok(i.rate)
}

// ------------------------------------------------------------------ PipeWire rate

fn marker() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("tbase-force-rate")
}

/// Graph cycle kept at every forced rate: PipeWire would otherwise scale the 64-frame
/// quantum with the rate and round it down (32 frames at 44.1 kHz, half the time budget).
pub const QUANTUM: u32 = 64;

fn set_meta(key: &str, value: u32) -> bool {
    Command::new("timeout")
        .args([
            "3",
            "pw-metadata",
            "-n",
            "settings",
            "0",
            key,
            &value.to_string(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn set_force_rate(rate: u32) -> bool {
    // The cycle is pinned before the rate changes and released after the rate is.
    if rate != 0 {
        set_meta("clock.force-quantum", QUANTUM);
    }
    let ok = set_force_rate_only(rate);
    if rate == 0 {
        set_meta("clock.force-quantum", 0);
    }
    ok
}

fn set_force_rate_only(rate: u32) -> bool {
    let ok = Command::new("timeout")
        .args([
            "3",
            "pw-metadata",
            "-n",
            "settings",
            "0",
            "clock.force-rate",
            &rate.to_string(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        if rate == 0 {
            let _ = std::fs::remove_file(marker());
        } else {
            let _ = std::fs::write(marker(), rate.to_string());
        }
    }
    ok
}

/// Leaves the graph at 48 kHz with no forced rate (the setting-off state).
fn release_rate() {
    set_force_rate(BASE_RATE);
    std::thread::sleep(Duration::from_millis(400));
    set_force_rate(0);
    *FORCED.lock().unwrap() = 0;
}

/// At startup, before the synth opens: undo a forced rate left by an earlier run.
pub fn reset_stale() {
    if marker().exists() {
        release_rate();
    }
}

/// On shutdown: back to 48 kHz if this process changed the rate.
pub fn shutdown() {
    if *FORCED.lock().unwrap() != 0 || marker().exists() {
        release_rate();
    }
}

/// The DAC sink applies no software volume (so native-rate playback is bit-perfect).
fn dac_exact(dac: &str) -> bool {
    let Some(v) = crate::pwgraph::dump() else {
        return false;
    };
    dac_exact_in(&v, dac)
}

pub fn dac_exact_in(v: &Value, dac: &str) -> bool {
    for o in v.as_array().into_iter().flatten() {
        if o["info"]["props"]["node.name"].as_str() != Some(dac) {
            continue;
        }
        for p in o["info"]["params"]["Props"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(sv) = p["softVolumes"].as_array() {
                let unity = !sv.is_empty()
                    && sv
                        .iter()
                        .all(|x| (x.as_f64().unwrap_or(0.0) - 1.0).abs() < 1e-6);
                let unmuted = p["softMute"].as_bool() != Some(true);
                return unity && unmuted;
            }
        }
    }
    false
}

// ------------------------------------------------------------------ controller

fn mpd_started_unix() -> Option<u64> {
    let o = Command::new("systemctl")
        .args([
            "--user",
            "show",
            "-p",
            "ExecMainStartTimestamp",
            "--timestamp=unix",
            "--value",
            "tbase-mpd.service",
        ])
        .output()
        .ok()?;
    String::from_utf8_lossy(&o.stdout)
        .trim()
        .trim_start_matches('@')
        .parse()
        .ok()
}

fn mtime_unix(p: &Path) -> Option<u64> {
    std::fs::metadata(p)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// Whether the running player uses the native config: the file's mode if the player started
/// after the file was last written, else the other mode (only this module edits the line).
fn player_native(conf: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(conf) else {
        return false;
    };
    let native = conf_is_native(&text);
    match (mtime_unix(conf), mpd_started_unix()) {
        (Some(m), Some(s)) if m > s => !native,
        _ => native,
    }
}

pub fn start(app: Arc<App>) {
    let conf = app.paths.config.join("mpd.conf");
    let _ = T0.get_or_init(Instant::now);
    std::thread::Builder::new()
        .name("bit-perfect".into())
        .spawn(move || run(app, conf))
        .ok();
}

fn run(app: Arc<App>, conf: PathBuf) {
    let mut last_mpd = Instant::now() - Duration::from_secs(10);
    let mut last_check = Instant::now() - Duration::from_secs(10);
    let mut last_exact = Instant::now() - Duration::from_secs(60);
    let mut exact = false;
    let mut player = (String::new(), -1i64, 0u32);
    let mut native_running = player_native(&conf);
    // The running player's mode differs from mpd.conf: a restart is owed.
    let mut pending = native_running
        != std::fs::read_to_string(&conf)
            .map(|t| conf_is_native(&t))
            .unwrap_or(false);
    let mut release_at: Option<Instant> = None;
    let mut last_restart: Option<Instant> = None;
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let s = app.settings();
        let mode = s.audio.music_bit_perfect;
        // Synth activity: voices sounding count as use, like channel messages.
        let voices = app.stats.voices.load(Ordering::Relaxed);
        if voices > 0 {
            LAST_SYNTH_NS.store(now_ns().max(1), Ordering::Relaxed);
        }
        let forced = *FORCED.lock().unwrap();
        let text = std::fs::read_to_string(&conf).unwrap_or_default();
        let conf_native = conf_is_native(&text);
        // Setting off and nothing left to undo: do nothing at all.
        if !mode && forced == 0 && !conf_native && !pending && release_at.is_none() {
            let mut g = SNAP.lock().unwrap();
            if !g.is_null() {
                *g = Value::Null;
            }
            continue;
        }
        let kicked = KICK.swap(false, Ordering::Relaxed);
        if kicked || last_mpd.elapsed() >= Duration::from_secs(1) {
            last_mpd = Instant::now();
            if let Some(p) = crate::music::player_brief() {
                player = p;
            }
            // Bring mpd.conf in line with the setting.
            if conf_native != mode && !text.is_empty() {
                let new = conf_with(&text, mode);
                if new != text && std::fs::write(&conf, &new).is_ok() {
                    app.event("info", format!("bit-perfect music {}: player config updated; applies when playback stops or pauses", if mode { "on" } else { "off" }));
                    last_check = Instant::now() - Duration::from_secs(10);
                }
            }
            if last_check.elapsed() >= Duration::from_secs(5) {
                last_check = Instant::now();
                native_running = player_native(&conf);
                let file_native = std::fs::read_to_string(&conf)
                    .map(|t| conf_is_native(&t))
                    .unwrap_or(false);
                pending = native_running != file_native;
            }
            // Restart the player only when it is not playing, so a song is never cut.
            let may_restart = last_restart
                .map(|t| t.elapsed() >= Duration::from_secs(60))
                .unwrap_or(true);
            if pending && may_restart && !player.0.is_empty() && player.0 != "play" {
                last_restart = Some(Instant::now());
                crate::music::restart_player_quiet("to apply the bit-perfect setting");
                last_check = Instant::now() - Duration::from_secs(10);
                last_mpd = Instant::now() - Duration::from_secs(10);
                pending = false;
                native_running = mode;
                continue;
            }
        }
        let last = LAST_SYNTH_NS.load(Ordering::Relaxed);
        let synth_ago = if last == 0 {
            None
        } else {
            Some((now_ns().saturating_sub(last)) as f64 / 1e9)
        };
        let input = &s.input;
        let monitoring = input.monitor || input.sources.iter().any(|c| c.enabled && c.monitor);
        let dac = s.audio.dac_sink.clone();
        let dac_only = crate::music_out::get()
            .map(|o| {
                crate::music_out::targets_for_source(
                    crate::music_out::Source::Music,
                    &o.wanted(),
                    &o.overrides(),
                )
                .iter()
                .all(|n| n.is_empty() || *n == dac)
            })
            .unwrap_or(true);
        let inputs = Inputs {
            mode,
            player_native: native_running,
            playing: player.0 == "play",
            volume: player.1,
            rate: player.2,
            synth_ago,
            voices,
            recording: app.recorder.is_recording(),
            monitoring,
            dac_only,
            usb_capture: crate::pwgraph::usb_capture_linked().unwrap_or(true),
            spoken: crate::spoken::is_playing(),
            chain: crate::eq::any_live(),
        };
        let want = decide(&inputs);
        // The graph rate this wants: the file's rate, or 48 kHz (unforced).
        let target = match want {
            Ok(r) if r != BASE_RATE => r,
            _ => 0,
        };
        if target != 0 && forced != target {
            if set_force_rate(target) {
                *FORCED.lock().unwrap() = target;
                release_at = None;
                app.event(
                    "info",
                    format!("bit-perfect music: DAC graph at {target} Hz"),
                );
            }
        } else if target == 0 && forced != 0 {
            // Back to 48 kHz now; drop the forced value a moment later (the graph stays at 48).
            if set_force_rate(BASE_RATE) {
                *FORCED.lock().unwrap() = 0;
                release_at = Some(Instant::now() + Duration::from_millis(600));
                app.event(
                    "info",
                    format!(
                        "bit-perfect music: DAC graph back at {BASE_RATE} Hz ({})",
                        want.err().unwrap_or("")
                    ),
                );
            }
        }
        if let Some(t) = release_at {
            if Instant::now() >= t && *FORCED.lock().unwrap() == 0 {
                set_force_rate(0);
                release_at = None;
            }
        }
        let active = want.is_ok();
        if active && last_exact.elapsed() >= Duration::from_secs(10) {
            last_exact = Instant::now();
            exact = dac_exact(&dac);
        }
        *SNAP.lock().unwrap() = json!({
            "mode": mode,
            "active": active,
            "rate": if active { player.2 } else { BASE_RATE },
            "exact": active && exact,
            "reason": match want { Ok(_) => "active", Err(r) => r },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONF: &str = "audio_output {\n    type        \"pipewire\"\n    format      \"48000:f:2\"\n    always_on   \"yes\"\n}\n";

    #[test]
    fn conf_round_trip() {
        assert!(!conf_is_native(CONF));
        let n = conf_with(CONF, true);
        assert!(conf_is_native(&n));
        assert!(n.contains("    # format      \"48000:f:2\"  # bit-perfect mode"));
        assert_eq!(conf_with(&n, false), CONF);
        assert_eq!(conf_with(CONF, false), CONF);
        assert_eq!(conf_with(&n, true), n);
    }

    fn base() -> Inputs {
        Inputs {
            mode: true,
            player_native: true,
            playing: true,
            volume: 100,
            rate: 44_100,
            synth_ago: None,
            voices: 0,
            recording: false,
            monitoring: false,
            dac_only: true,
            usb_capture: false,
            spoken: false,
            chain: false,
        }
    }

    #[test]
    fn decisions() {
        assert_eq!(decide(&base()), Ok(44_100));
        assert_eq!(
            decide(&Inputs {
                mode: false,
                ..base()
            }),
            Err("off")
        );
        assert!(decide(&Inputs {
            volume: 99,
            ..base()
        })
        .is_err());
        assert!(decide(&Inputs {
            spoken: true,
            ..base()
        })
        .is_err());
        assert!(decide(&Inputs {
            voices: 1,
            ..base()
        })
        .is_err());
        assert!(decide(&Inputs {
            synth_ago: Some(2.0),
            ..base()
        })
        .is_err());
        assert_eq!(
            decide(&Inputs {
                synth_ago: Some(IDLE_S + 1.0),
                ..base()
            }),
            Ok(44_100)
        );
        assert!(decide(&Inputs {
            player_native: false,
            ..base()
        })
        .is_err());
        assert!(decide(&Inputs {
            dac_only: false,
            ..base()
        })
        .is_err());
        assert!(decide(&Inputs {
            recording: true,
            ..base()
        })
        .is_err());
        assert!(decide(&Inputs {
            monitoring: true,
            ..base()
        })
        .is_err());
        assert_eq!(
            decide(&Inputs {
                usb_capture: true,
                ..base()
            }),
            Err("a USB input is connected")
        );
        assert!(decide(&Inputs {
            rate: 22_050,
            ..base()
        })
        .is_err());
        assert_eq!(
            decide(&Inputs {
                rate: 96_000,
                ..base()
            }),
            Ok(96_000)
        );
    }

    #[test]
    fn midi_activity_ignores_clock() {
        LAST_SYNTH_NS.store(0, Ordering::Relaxed);
        note_midi(&[0xF8]);
        note_midi(&[0xFE]);
        assert_eq!(LAST_SYNTH_NS.load(Ordering::Relaxed), 0);
        note_midi(&[0x90, 60, 100]);
        assert!(LAST_SYNTH_NS.load(Ordering::Relaxed) > 0);
    }

    #[test]
    fn dac_softvolume() {
        let v = serde_json::json!([{ "info": { "props": { "node.name": "dac" }, "params": { "Props": [ { "softVolumes": [0.966686, 0.966686], "softMute": false } ] } } }]);
        assert!(!dac_exact_in(&v, "dac"));
        let v = serde_json::json!([{ "info": { "props": { "node.name": "dac" }, "params": { "Props": [ {}, { "softVolumes": [1.0, 1.0], "softMute": false } ] } } }]);
        assert!(dac_exact_in(&v, "dac"));
    }
}

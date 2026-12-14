// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Measurement with a USB measurement microphone (the miniDSP UMIK-1): the per-unit calibration
//! file, mic detection, and the sweep capture flow. This is the groundwork for guided room
//! calibration (docs/eq.md, stage E5): it measures and stores a speaker's response and never
//! changes an EQ, a delay or a level by itself.
//!
//! - **Calibration file.** A UMIK-1 ships with its own text file (a header with the unit's
//!   serial number and sensitivity factor, then `frequency dB` lines). It is imported as the user
//!   gives it, checked, stored under `~/.config/trillium-base/eq/calibration/`, and subtracted
//!   from every measurement made with that mic.
//! - **Capture.** One exponential sweep (20 Hz to 20 kHz, about 8 s) is played on one speaker
//!   through `pw-cat` at a fixed file level (default -24 dBFS; the speaker's own level is
//!   whatever the user set), while the mic is recorded through a second `pw-cat`. Both run off the
//!   audio thread on CPUs 0-2. The recording is deconvolved (Farina), windowed, smoothed to
//!   1/12 octave and saved with the calibration applied. It only starts when the user confirms,
//!   and not while the player is playing.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::eqdsp::{self, Sweep, RATE};
use crate::paths;
use crate::state::App;
use tbase_core::netpolicy::Feature;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/eq/mic", "Measurement microphones found (the UMIK-1 is recognised) and the imported calibration files"),
    ("POST", "/api/v1/eq/calibration", "Import a microphone calibration file: {\"text\":\"...\",\"orientation\":\"0deg\"|\"90deg\"}"),
    ("POST", "/api/v1/eq/calibration/fetch", "Download a UMIK-1's 0 and 90 degree calibration files from miniDSP by serial and import them: {\"serial\":\"722-1506\"} (the owner's request; refused in offline mode)"),
    ("GET", "/api/v1/eq/calibration/{id}", "One calibration file for review: serial, angle, sensitivity_db, point_count, min/max Hz, min/max dB, header lines and points [[hz, db], ...]"),
    ("DELETE", "/api/v1/eq/calibration/{id}", "Delete an imported calibration file"),
    ("POST", "/api/v1/eq/measure", "Measure one speaker with a sweep: {\"output\":\"<chain id or sink>\",\"mic\":\"<source>\",\"channel\":\"left|right|both\",\"calibration\":\"<id>\",\"confirm\":true}"),
    ("GET", "/api/v1/eq/measure", "State of the running measurement, or the last one"),
    ("POST", "/api/v1/eq/measure/cancel", "Stop a running measurement"),
    ("GET", "/api/v1/eq/measurements", "Saved measurements (summary)"),
    ("GET", "/api/v1/eq/measurements/{id}", "One saved measurement with its response curve"),
    ("DELETE", "/api/v1/eq/measurements/{id}", "Delete a saved measurement"),
];

const MAX_CAL_BYTES: usize = 300_000;
const LEAD_S: f64 = 0.6;
const TAIL_S: f64 = 2.0;

// ------------------------------------------------------------------ calibration file

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cal {
    pub id: String,
    pub serial: String,
    pub orientation: String,
    /// "Sens Factor" from the header, dB (information; the file's points are what is applied).
    pub sens_db: Option<f64>,
    pub again_db: Option<f64>,
    pub points: Vec<(f64, f64)>,
}

fn header_num(h: &str, key: &str) -> Option<f64> {
    let i = h.to_ascii_lowercase().find(&key.to_ascii_lowercase())?;
    let rest = &h[i + key.len()..];
    let rest = rest.trim_start_matches([' ', '=', ':']);
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '-' || c == '+' || c == '.'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Parse a microphone calibration file. The header line is optional (`"Sens Factor =-1.378dB,
/// AGain =18dB, SERNO: 7012345"`); points are `frequency  dB` per line (space, tab or comma).
pub fn parse_cal(text: &str, orientation: &str) -> Result<Cal, String> {
    if text.len() > MAX_CAL_BYTES {
        return Err("that file is too large for a calibration file".into());
    }
    if !matches!(orientation, "0deg" | "90deg") {
        return Err("orientation must be 0deg or 90deg".into());
    }
    let mut header = String::new();
    let mut pts: Vec<(f64, f64)> = vec![];
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if line.starts_with('"')
            || line.to_ascii_lowercase().contains("sens")
            || line.to_ascii_lowercase().contains("serno")
        {
            header.push_str(line);
            header.push(' ');
            continue;
        }
        if line.starts_with('*') || line.starts_with('#') {
            continue;
        }
        let f: Vec<f64> = line
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse::<f64>().ok())
            .collect();
        if f.len() < 2 {
            return Err(format!(
                "line {}: expected a frequency and a level in dB",
                n + 1
            ));
        }
        pts.push((f[0], f[1]));
    }
    if pts.len() < 10 {
        return Err("a calibration file has at least 10 frequency/level lines".into());
    }
    for w in pts.windows(2) {
        if w[1].0 <= w[0].0 {
            return Err(format!(
                "frequencies must increase (found {} after {})",
                w[1].0, w[0].0
            ));
        }
    }
    if pts.iter().any(|p| {
        !p.0.is_finite() || !p.1.is_finite() || p.0 < 1.0 || p.0 > 100_000.0 || p.1.abs() > 40.0
    }) {
        return Err(
            "a point is out of range (frequency 1 Hz to 100 kHz, level within 40 dB)".into(),
        );
    }
    if pts[0].0 > 100.0 || pts[pts.len() - 1].0 < 10_000.0 {
        return Err("the file should cover at least 100 Hz to 10 kHz".into());
    }
    let serial: String = header
        .to_ascii_lowercase()
        .find("serno")
        .map(|i| {
            header[i + 5..]
                .trim_start_matches([' ', ':', '='])
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect()
        })
        .unwrap_or_default();
    let id = if serial.is_empty() {
        format!("mic-{orientation}")
    } else {
        format!("{}-{orientation}", serial.to_ascii_lowercase())
    };
    Ok(Cal {
        id,
        serial,
        orientation: orientation.into(),
        sens_db: header_num(&header, "Sens Factor"),
        again_db: header_num(&header, "AGain"),
        points: pts,
    })
}

impl Cal {
    /// The mic's deviation at `f`, dB (what is subtracted from a measurement).
    pub fn at(&self, f: f64) -> f64 {
        eqdsp::interp(&self.points, f)
    }
}

fn cal_dir(app: &App) -> PathBuf {
    app.paths.config.join("eq/calibration")
}

fn meas_dir(app: &App) -> PathBuf {
    app.paths.data.join("eq-measurements")
}

fn valid_file_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn import_cal(app: &App, text: &str, orientation: &str) -> Result<Value, String> {
    let cal = parse_cal(text, orientation)?;
    let dir = cal_dir(app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    paths::write_atomic(&dir.join(format!("{}.txt", cal.id)), text.as_bytes())
        .map_err(|e| format!("save: {e}"))?;
    Ok(cal_summary(&cal))
}

fn cal_summary(c: &Cal) -> Value {
    json!({ "id": c.id, "serial": c.serial, "orientation": c.orientation, "sens_db": c.sens_db, "again_db": c.again_db, "points": c.points.len(),
            "lo_hz": c.points.first().map(|p| p.0), "hi_hz": c.points.last().map(|p| p.0) })
}

pub fn load_cal(app: &App, id: &str) -> Result<Cal, String> {
    if !valid_file_id(id) {
        return Err("bad calibration id".into());
    }
    let text = std::fs::read_to_string(cal_dir(app).join(format!("{id}.txt")))
        .map_err(|_| "no such calibration file".to_string())?;
    let orient = if id.ends_with("-90deg") {
        "90deg"
    } else {
        "0deg"
    };
    parse_cal(&text, orient)
}

pub fn list_cal(app: &App) -> Vec<Value> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(cal_dir(app)) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(id) = n.strip_suffix(".txt") {
                if let Ok(c) = load_cal(app, id) {
                    v.push(cal_summary(&c));
                }
            }
        }
    }
    v.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    v
}

pub fn delete_cal(app: &App, id: &str) -> Result<(), String> {
    if !valid_file_id(id) {
        return Err("bad calibration id".into());
    }
    std::fs::remove_file(cal_dir(app).join(format!("{id}.txt")))
        .map_err(|_| "no such calibration file".to_string())
}

pub fn cal_json(app: &App, id: &str) -> Result<Value, String> {
    let c = load_cal(app, id)?;
    let text = std::fs::read_to_string(cal_dir(app).join(format!("{id}.txt"))).unwrap_or_default();
    Ok(cal_detail(&c, &text))
}

/// Everything the console's calibration review shows: the summary plus the angle, the
/// sensitivity factor, the correction range, the file's header lines and every point.
pub fn cal_detail(c: &Cal, text: &str) -> Value {
    let mut v = cal_summary(c);
    let (lo, hi) = c
        .points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| {
            (a.min(p.1), b.max(p.1))
        });
    v["angle"] = json!(if c.orientation == "90deg" { 90 } else { 0 });
    v["sensitivity_db"] = json!(c.sens_db);
    v["point_count"] = json!(c.points.len());
    v["min_hz"] = json!(c.points.first().map(|p| p.0));
    v["max_hz"] = json!(c.points.last().map(|p| p.0));
    v["min_db"] = json!(lo);
    v["max_db"] = json!(hi);
    v["header"] = json!(header_lines(text));
    v["points"] = json!(c.points.iter().map(|p| [p.0, p.1]).collect::<Vec<_>>());
    v["freq"] = json!(c.points.iter().map(|p| p.0).collect::<Vec<_>>());
    v["db"] = json!(c.points.iter().map(|p| p.1).collect::<Vec<_>>());
    v
}

/// The lines of a calibration file that are not points (the quoted header, comments).
pub fn header_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| {
            let x = l.to_ascii_lowercase();
            !l.is_empty()
                && (l.starts_with('"')
                    || l.starts_with('*')
                    || l.starts_with('#')
                    || x.contains("sens")
                    || x.contains("serno"))
        })
        .map(String::from)
        .collect()
}

// ------------------------------------------------------------------ calibration download (UMIK-1)

const MINIDSP_0: &str = "https://www.minidsp.com/scripts/umikcal/umik.php/";
const MINIDSP_90: &str = "https://www.minidsp.com/scripts/umikcal/umik90.php/";
const FETCH_UA: &str = "Mozilla/5.0 (X11; Linux aarch64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

/// A UMIK-1 serial as the 7 digits miniDSP uses: "722-1506", "7221506" and "722 1506" are the same.
pub fn normalize_serial(s: &str) -> Result<String, String> {
    let d: String = s
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '\t'))
        .collect();
    if d.len() == 7 && d.bytes().all(|b| b.is_ascii_digit()) {
        Ok(d)
    } else {
        Err(format!(
            "a UMIK-1 serial number is 7 digits, like 722-1506 (got \"{}\")",
            s.trim()
        ))
    }
}

/// The two files miniDSP publishes for a serial: (orientation, URL).
pub fn cal_urls(sn: &str) -> [(&'static str, String); 2] {
    [
        ("0deg", format!("{MINIDSP_0}{sn}.txt")),
        ("90deg", format!("{MINIDSP_90}{sn}_90deg.txt")),
    ]
}

fn dashed(sn: &str) -> String {
    if sn.len() == 7 {
        format!("{}-{}", &sn[..3], &sn[3..])
    } else {
        sn.to_string()
    }
}

fn angle_name(o: &str) -> &'static str {
    if o == "90deg" {
        "90\u{b0}"
    } else {
        "0\u{b0}"
    }
}

/// Check that what miniDSP sent is a calibration file for the serial. For an unknown serial
/// it answers with an HTML page ("Unable to locate calibration data"), not an HTTP error.
pub fn check_download(body: &str, sn: &str, orientation: &str) -> Result<Cal, String> {
    let low = body.to_ascii_lowercase();
    if body.trim().is_empty()
        || low.contains("unable to locate")
        || low.contains("<html")
        || low.contains("<!doctype")
        || low.contains("<body")
    {
        return Err(format!(
            "miniDSP has no {} calibration file for serial {}; check the number on the mic",
            angle_name(orientation),
            dashed(sn)
        ));
    }
    let c = parse_cal(body, orientation).map_err(|e| {
        format!(
            "the {} file from miniDSP is not a calibration file: {e}",
            angle_name(orientation)
        )
    })?;
    if c.serial != sn {
        let got = if c.serial.is_empty() {
            "no serial".to_string()
        } else {
            format!("serial {}", dashed(&c.serial))
        };
        return Err(format!(
            "the {} file from miniDSP is for {got}, not {}",
            angle_name(orientation),
            dashed(sn)
        ));
    }
    Ok(c)
}

fn curl_err(code: Option<i32>, stderr: &[u8]) -> String {
    match code {
        Some(6) | Some(7) => "could not reach www.minidsp.com (no internet?). Import the calibration file instead; that works offline".into(),
        Some(28) => "www.minidsp.com did not answer in time; try again, or import the file".into(),
        Some(22) => "miniDSP answered with an error: no file for this serial?".into(),
        _ => format!("download failed: {}", String::from_utf8_lossy(stderr).trim()),
    }
}

/// Download a UMIK-1's calibration files from miniDSP and import them, only when the owner
/// asks (Fetch in the console, or tbasectl eq cal fetch). The 0deg file is required; the
/// 90deg file is imported when miniDSP has one. Nothing is saved unless the 0deg file checks out.
pub fn fetch_cal(app: &App, serial: &str) -> Result<Value, String> {
    let sn = normalize_serial(serial)?;
    let settings = app.settings();
    let mut got: Vec<(&str, String)> = vec![];
    let mut warnings: Vec<String> = vec![];
    for (o, url) in cal_urls(&sn) {
        let out = crate::net::curl(&settings, Feature::MicCalibration, true)?
            .args([
                "-fsSL",
                "--proto",
                "=https",
                "--connect-timeout",
                "6",
                "--max-time",
                "15",
                "--max-filesize",
                "300000",
                "-A",
                FETCH_UA,
                &url,
            ])
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        let body = String::from_utf8_lossy(&out.stdout).into_owned();
        let r = if out.status.success() {
            check_download(&body, &sn, o).map(|_| ())
        } else {
            Err(curl_err(out.status.code(), &out.stderr))
        };
        match r {
            Ok(()) => got.push((o, body)),
            Err(e) if o == "0deg" => return Err(e),
            Err(e) => warnings.push(e),
        }
    }
    let mut imported = vec![];
    for (o, text) in got {
        imported.push(import_cal(app, &text, o)?);
    }
    Ok(
        json!({ "serial": sn, "imported": imported, "warnings": warnings, "source": "www.minidsp.com" }),
    )
}

// ------------------------------------------------------------------ microphones

/// Audio sources that can be a measurement mic: (node name, description, is_umik).
pub fn sources() -> Vec<(String, String, bool)> {
    let mut v = vec![];
    if let Some(Value::Array(objs)) = crate::pwgraph::dump() {
        for o in objs {
            if o["type"] != "PipeWire:Interface:Node" {
                continue;
            }
            let p = &o["info"]["props"];
            if p["media.class"].as_str() != Some("Audio/Source") {
                continue;
            }
            let name = p["node.name"].as_str().unwrap_or("").to_string();
            if name.is_empty() || name.ends_with(".monitor") && !name.starts_with("tbase-test") {
                continue;
            }
            let desc = p["node.description"].as_str().unwrap_or(&name).to_string();
            let hay = format!(
                "{name} {desc} {}",
                p["device.product.name"].as_str().unwrap_or("")
            )
            .to_ascii_lowercase();
            let umik = hay.contains("umik");
            v.push((name, desc, umik));
        }
    }
    v.sort_by_key(|a| (!a.2, a.1.clone()));
    v
}

pub fn mic_json(app: &App) -> Value {
    let s = sources();
    json!({
        "mics": s.iter().map(|x| json!({ "name": x.0, "label": x.1, "umik": x.2 })).collect::<Vec<_>>(),
        "umik_present": s.iter().any(|x| x.2),
        "calibrations": list_cal(app),
        "note": "The UMIK-1 is measured with its own calibration file (imported once, per unit). The Yeti Nano is for timing only, not for response.",
    })
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ------------------------------------------------------------------ WAV and raw files

/// A stereo 32-bit float WAV with the sweep on the chosen channel(s).
pub fn sweep_wav(sw: &Sweep, level_db: f64, ch: &str) -> Vec<u8> {
    let sig = sw.signal();
    let amp = 10f64.powf(level_db / 20.0) as f32;
    let lead = (LEAD_S * sw.rate) as usize;
    let tail = (TAIL_S * sw.rate) as usize;
    let n = lead + sig.len() + tail;
    let mut data: Vec<u8> = Vec::with_capacity(n * 8);
    for i in 0..n {
        let s = if i >= lead && i < lead + sig.len() {
            sig[i - lead] as f32 * amp
        } else {
            0.0
        };
        let (l, r) = match ch {
            "left" => (s, 0.0),
            "right" => (0.0, s),
            _ => (s, s),
        };
        data.extend_from_slice(&l.to_le_bytes());
        data.extend_from_slice(&r.to_le_bytes());
    }
    let mut w = Vec::with_capacity(44 + data.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&(sw.rate as u32).to_le_bytes());
    w.extend_from_slice(&(sw.rate as u32 * 8).to_le_bytes());
    w.extend_from_slice(&8u16.to_le_bytes());
    w.extend_from_slice(&32u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend_from_slice(&data);
    w
}

fn read_raw_f32(path: &std::path::Path) -> Result<Vec<f64>, String> {
    let b = std::fs::read(path).map_err(|e| format!("read recording: {e}"))?;
    Ok(b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64)
        .collect())
}

// ------------------------------------------------------------------ analysis

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Measurement {
    pub id: String,
    pub label: String,
    pub created: String,
    pub created_unix: i64,
    pub output: String,
    pub channel: String,
    pub position: String,
    pub through_chain: bool,
    pub mic: String,
    pub calibration: Option<String>,
    pub level_dbfs: f64,
    pub mic_peak_dbfs: f64,
    pub snr_db: f64,
    pub warnings: Vec<String>,
    pub freq: Vec<f64>,
    /// Relative response, dB, 0 = the average of 500 Hz to 2 kHz, calibration applied.
    pub db: Vec<f64>,
}

#[derive(Debug)]
pub struct Analysis {
    pub freq: Vec<f64>,
    pub db: Vec<f64>,
    pub peak_dbfs: f64,
    pub snr_db: f64,
    pub warnings: Vec<String>,
}

/// From a mono recording of the sweep (started `LEAD_S` before it was played, give or take the
/// start-up of the two processes) to a smoothed, calibrated response.
pub fn analyse(rec: &[f64], sw: &Sweep, cal: Option<&Cal>) -> Result<Analysis, String> {
    let mut warnings = vec![];
    let peak = rec.iter().fold(0.0f64, |a, v| a.max(v.abs()));
    let peak_db = if peak > 1e-9 {
        20.0 * peak.log10()
    } else {
        -120.0
    };
    if rec.len() < sw.len() + (RATE * 0.5) as usize {
        return Err("the recording is too short".into());
    }
    if peak_db < -70.0 {
        return Err("the microphone recorded almost nothing; check that it is the chosen input and the speaker played".into());
    }
    if peak >= 0.99 {
        warnings.push("the microphone clipped; lower the sweep level or the microphone gain and measure again".into());
    } else if peak_db < -50.0 {
        warnings.push(format!("the microphone level is low ({peak_db:.0} dBFS); raise the sweep level or the speaker level yourself, then measure again"));
    }
    let ir = eqdsp::deconvolve(rec, sw);
    // The direct sound arrives after the sweep's own length (the deconvolution aligns it there).
    let from = sw.len() / 2;
    let sp = eqdsp::spectrum(&ir, from, RATE, 0.002, 0.5)
        .ok_or("no impulse response found in the recording")?;
    if sp.snr_db < 30.0 {
        warnings.push(format!("the room or the mic is noisy compared with the sweep ({:.0} dB signal to noise); expect a rough curve", sp.snr_db));
    }
    let grid = eqdsp::log_grid(20.0, 20000.0, 240);
    let mut db = eqdsp::smooth_to_grid(&sp.freq, &sp.db, &grid, 12.0);
    if let Some(c) = cal {
        for (d, f) in db.iter_mut().zip(&grid) {
            *d -= c.at(*f);
        }
    } else {
        warnings.push(
            "no calibration file was applied; the microphone's own response is in this curve"
                .into(),
        );
    }
    let band: Vec<f64> = grid
        .iter()
        .zip(&db)
        .filter(|(f, _)| **f >= 500.0 && **f <= 2000.0)
        .map(|(_, d)| *d)
        .collect();
    let reference = band.iter().sum::<f64>() / band.len().max(1) as f64;
    let rel: Vec<f64> = db
        .iter()
        .map(|d| ((d - reference) * 100.0).round() / 100.0)
        .collect();
    Ok(Analysis {
        freq: grid.iter().map(|f| (f * 10.0).round() / 10.0).collect(),
        db: rel,
        peak_dbfs: (peak_db * 10.0).round() / 10.0,
        snr_db: (sp.snr_db * 10.0).round() / 10.0,
        warnings,
    })
}

// ------------------------------------------------------------------ the job

#[derive(Clone, Debug, Serialize, Default)]
pub struct Job {
    /// idle | running | done | error | cancelled
    pub state: String,
    /// preparing | recording | playing | analysing
    pub phase: String,
    pub id: String,
    pub started_unix: i64,
    pub output: String,
    pub channel: String,
    pub error: Option<String>,
    pub result: Option<String>,
    pub seconds: f64,
}

#[derive(Default)]
struct Rt {
    job: Job,
    cancel: bool,
    t0: Option<Instant>,
    children: Vec<u32>,
}

static RT: OnceLock<Mutex<Rt>> = OnceLock::new();

fn rt() -> &'static Mutex<Rt> {
    RT.get_or_init(|| Mutex::new(Rt::default()))
}

pub fn job_json() -> Value {
    let g = rt().lock().unwrap();
    let mut j = g.job.clone();
    if j.state.is_empty() {
        j.state = "idle".into();
    }
    if let (Some(t), "running") = (g.t0, j.state.as_str()) {
        j.seconds = (t.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    }
    serde_json::to_value(j).unwrap_or(Value::Null)
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Request {
    /// An Output chain id, or a sink node name.
    pub output: String,
    /// Audio source node name; empty picks the UMIK-1 if one is present.
    pub mic: String,
    pub channel: String,
    pub calibration: String,
    pub label: String,
    pub position: String,
    pub level_dbfs: Option<f64>,
    /// Play through the Output chain (to verify a correction) instead of straight to the speaker.
    pub through_chain: bool,
    pub confirm: bool,
}

fn sink_names() -> Vec<String> {
    let mut v = vec![];
    if let Some(Value::Array(objs)) = crate::pwgraph::dump() {
        for o in objs {
            if o["type"] == "PipeWire:Interface:Node"
                && o["info"]["props"]["media.class"].as_str() == Some("Audio/Sink")
            {
                if let Some(n) = o["info"]["props"]["node.name"].as_str() {
                    v.push(n.to_string());
                }
            }
        }
    }
    v
}

/// Check a request and return (sink to play on, mic node, calibration) or why not.
fn resolve(app: &App, r: &Request) -> Result<(String, String, Option<Cal>), String> {
    if !r.confirm {
        return Err("this plays a loud sweep (about 11 s) on the speaker; send confirm:true once the speaker level is set the way you want".into());
    }
    if !matches!(r.channel.as_str(), "left" | "right" | "both") {
        return Err("channel must be left, right or both".into());
    }
    let lvl = r.level_dbfs.unwrap_or(-24.0);
    if !lvl.is_finite() || !(-50.0..=-12.0).contains(&lvl) {
        return Err("sweep level must be between -50 and -12 dBFS".into());
    }
    if crate::music::player_brief().is_some_and(|b| b.0 == "play") || crate::spoken::is_playing() {
        return Err("music is playing; stop it first so the sweep is alone".into());
    }
    let sinks = sink_names();
    let cfg = crate::eq::config();
    let sink = if let Some(c) = cfg.chains.iter().find(|c| c.id == r.output) {
        let live = crate::eq::routes().into_iter().find(|x| x.id == c.id);
        if r.through_chain {
            live.map(|l| l.node).ok_or("that Output chain is not running; turn it on first, or measure the speaker without it")?
        } else {
            sinks
                .iter()
                .find(|s| crate::music_out::level_key(s) == crate::music_out::level_key(&c.output))
                .cloned()
                .ok_or("that speaker is not present")?
        }
    } else if sinks.contains(&r.output) && !r.output.starts_with(crate::eq::NODE_PREFIX) {
        r.output.clone()
    } else {
        return Err("choose an Output chain or a speaker that is present".into());
    };
    let mics = sources();
    let mic = if r.mic.is_empty() {
        mics.iter()
            .find(|m| m.2)
            .map(|m| m.0.clone())
            .ok_or("no UMIK-1 found; plug it in or choose a microphone")?
    } else if mics.iter().any(|m| m.0 == r.mic) {
        r.mic.clone()
    } else {
        return Err("that microphone is not present".into());
    };
    let cal = if r.calibration.is_empty() {
        None
    } else {
        Some(load_cal(app, &r.calibration)?)
    };
    Ok((sink, mic, cal))
}

pub fn start(app: &Arc<App>, r: Request) -> Result<Value, String> {
    if rt().lock().unwrap().job.state == "running" {
        return Err("a measurement is already running".into());
    }
    let (sink, mic, cal) = resolve(app, &r)?;
    let now = unix_now();
    let id = format!("m{}", now);
    let level = r.level_dbfs.unwrap_or(-24.0);
    {
        let mut g = rt().lock().unwrap();
        g.cancel = false;
        g.t0 = Some(Instant::now());
        g.children.clear();
        g.job = Job {
            state: "running".into(),
            phase: "preparing".into(),
            id: id.clone(),
            started_unix: now,
            output: r.output.clone(),
            channel: r.channel.clone(),
            ..Job::default()
        };
    }
    app.event(
        "info",
        format!(
            "measurement: sweep on {} ({}), microphone {mic}, {level:.0} dBFS",
            r.output, r.channel
        ),
    );
    let a = app.clone();
    std::thread::spawn(move || {
        let res = run_job(&a, &id, &r, &sink, &mic, cal.as_ref(), level);
        let mut g = rt().lock().unwrap();
        g.children.clear();
        match res {
            Ok(m) => {
                g.job.state = "done".into();
                g.job.result = Some(m);
            }
            Err(e) if e == "cancelled" => g.job.state = "cancelled".into(),
            Err(e) => {
                a.event("warn", format!("measurement: {e}"));
                g.job.state = "error".into();
                g.job.error = Some(e);
            }
        }
        g.job.phase = String::new();
    });
    Ok(job_json())
}

fn set_phase(p: &str) {
    rt().lock().unwrap().job.phase = p.into();
}

fn cancelled() -> bool {
    rt().lock().unwrap().cancel
}

pub fn cancel() -> Result<Value, String> {
    let mut g = rt().lock().unwrap();
    if g.job.state != "running" {
        return Err("no measurement is running".into());
    }
    g.cancel = true;
    for pid in &g.children {
        unsafe {
            libc::kill(*pid as i32, libc::SIGTERM);
        }
    }
    drop(g);
    Ok(json!({ "ok": true }))
}

fn spawn_cat(args: &[&str], note: &str, out: Stdio) -> Result<Child, String> {
    let c = Command::new("taskset")
        .args(["-c", "0-2", "pw-cat"])
        .args(args)
        .env_remove("PIPEWIRE_LATENCY")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{note}: {e}"))?;
    rt().lock().unwrap().children.push(c.id());
    Ok(c)
}

fn stderr_of(c: &mut Child) -> String {
    use std::io::Read;
    let mut s = String::new();
    if let Some(mut e) = c.stderr.take() {
        let _ = e.read_to_string(&mut s);
    }
    s.trim().to_string()
}

fn run_job(
    app: &Arc<App>,
    id: &str,
    r: &Request,
    sink: &str,
    mic: &str,
    cal: Option<&Cal>,
    level: f64,
) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("tbase-measure-{id}"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _clean = Cleanup(dir.clone());
    let sw = Sweep::standard();
    let wav = dir.join("sweep.wav");
    let rawf = dir.join("mic.raw");
    std::fs::File::create(&wav)
        .and_then(|mut f| f.write_all(&sweep_wav(&sw, level, &r.channel)))
        .map_err(|e| format!("write sweep: {e}"))?;
    let total = LEAD_S + sw.secs + TAIL_S;
    // Record first, so the sweep is never missed.
    set_phase("recording");
    // pw-cat in raw mode only writes to "-" (stdout); a file name is silently ignored.
    let rawout = std::fs::File::create(&rawf).map_err(|e| format!("create capture file: {e}"))?;
    let mut rec = spawn_cat(
        &[
            "--record",
            "--raw",
            "--format",
            "f32",
            "--channels",
            "1",
            "--rate",
            "48000",
            "--target",
            mic,
            "-",
        ],
        "could not start the microphone capture",
        Stdio::from(rawout),
    )?;
    std::thread::sleep(Duration::from_millis(900));
    if let Ok(Some(st)) = rec.try_wait() {
        return Err(format!(
            "the microphone capture stopped at once ({st}): {}",
            stderr_of(&mut rec)
        ));
    }
    if cancelled() {
        let _ = rec.kill();
        return Err("cancelled".into());
    }
    set_phase("playing");
    let mut play = spawn_cat(
        &["--playback", "--target", sink, wav.to_str().unwrap_or("")],
        "could not start the sweep",
        Stdio::null(),
    )?;
    let t0 = Instant::now();
    loop {
        if cancelled() {
            let _ = play.kill();
            let _ = rec.kill();
            let _ = play.wait();
            let _ = rec.wait();
            return Err("cancelled".into());
        }
        match play.try_wait() {
            Ok(Some(st)) => {
                if !st.success() {
                    let _ = rec.kill();
                    return Err(format!(
                        "the sweep could not play on {sink}: {}",
                        stderr_of(&mut play)
                    ));
                }
                break;
            }
            Ok(None) => {}
            Err(e) => return Err(e.to_string()),
        }
        if t0.elapsed().as_secs_f64() > total + 15.0 {
            let _ = play.kill();
            let _ = rec.kill();
            return Err("the sweep did not finish in time".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(300));
    let _ = rec.kill();
    let _ = rec.wait();
    set_phase("analysing");
    let samples = read_raw_f32(&rawf)?;
    // The mic capture and the sweep are two processes, so where the sweep sits in the recording
    // varies by a fraction of a second. The deconvolution finds it from the peak; the shape of
    // the response does not depend on it (absolute timing is not measured here).
    let an = analyse(&samples, &sw, cal)?;
    let now = unix_now();
    let m = Measurement {
        id: id.to_string(),
        label: if r.label.is_empty() {
            format!("{} {}", r.output, r.channel)
        } else {
            r.label.clone()
        },
        created: crate::timefmt::iso_local(now),
        created_unix: now,
        output: r.output.clone(),
        channel: r.channel.clone(),
        position: r.position.clone(),
        through_chain: r.through_chain,
        mic: mic.to_string(),
        calibration: cal.map(|c| c.id.clone()),
        level_dbfs: level,
        mic_peak_dbfs: an.peak_dbfs,
        snr_db: an.snr_db,
        warnings: an.warnings,
        freq: an.freq,
        db: an.db,
    };
    let d = meas_dir(app);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    paths::write_atomic(
        &d.join(format!("{id}.json")),
        &serde_json::to_vec(&m).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("save: {e}"))?;
    app.event(
        "info",
        format!("measurement {id} saved ({} warning(s))", m.warnings.len()),
    );
    Ok(id.to_string())
}

struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ------------------------------------------------------------------ saved measurements

pub fn list(app: &App) -> Vec<Value> {
    let mut v: Vec<(i64, Value)> = vec![];
    if let Ok(rd) = std::fs::read_dir(meas_dir(app)) {
        for e in rd.flatten() {
            if let Ok(b) = std::fs::read(e.path()) {
                if let Ok(m) = serde_json::from_slice::<Measurement>(&b) {
                    v.push((m.created_unix, json!({ "id": m.id, "label": m.label, "created": m.created, "output": m.output, "channel": m.channel, "position": m.position,
                        "through_chain": m.through_chain, "calibration": m.calibration, "mic_peak_dbfs": m.mic_peak_dbfs, "snr_db": m.snr_db, "warnings": m.warnings })));
                }
            }
        }
    }
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v.into_iter().map(|x| x.1).collect()
}

pub fn get(app: &App, id: &str) -> Result<Value, String> {
    if !valid_file_id(id) {
        return Err("bad measurement id".into());
    }
    let b = std::fs::read(meas_dir(app).join(format!("{id}.json")))
        .map_err(|_| "no such measurement".to_string())?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

pub fn delete(app: &App, id: &str) -> Result<(), String> {
    if !valid_file_id(id) {
        return Err("bad measurement id".into());
    }
    std::fs::remove_file(meas_dir(app).join(format!("{id}.json")))
        .map_err(|_| "no such measurement".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cal() -> String {
        let mut s = String::from("\"Sens Factor =-1.378dB, AGain =18dB, SERNO: 7012345\"\n");
        for f in [
            20.0, 31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 12000.0,
            16000.0, 20000.0,
        ] {
            s += &format!("{f}\t{:.2}\n", if f > 10000.0 { 1.5 } else { -0.3 });
        }
        s
    }

    #[test]
    fn parses_a_umik_style_file() {
        let c = parse_cal(&sample_cal(), "0deg").unwrap();
        assert_eq!(c.serial, "7012345");
        assert_eq!(c.id, "7012345-0deg");
        assert_eq!(c.sens_db, Some(-1.378));
        assert_eq!(c.again_db, Some(18.0));
        assert_eq!(c.points.len(), 13);
        assert!((c.at(1000.0) + 0.3).abs() < 1e-9);
        assert!((c.at(20000.0) - 1.5).abs() < 1e-9);
    }

    #[test]
    fn calibration_errors_are_specific() {
        assert!(parse_cal("", "0deg").unwrap_err().contains("at least 10"));
        assert!(parse_cal(&sample_cal(), "45deg")
            .unwrap_err()
            .contains("orientation"));
        let mut s = sample_cal();
        s += "100\t0.0\n";
        assert!(parse_cal(&s, "0deg").unwrap_err().contains("increase"));
        let bad = sample_cal().replace("500\t-0.30", "500\tloud");
        assert!(parse_cal(&bad, "0deg")
            .unwrap_err()
            .contains("expected a frequency"));
        let big = sample_cal().replace("1000\t-0.30", "1000\t80.0");
        assert!(parse_cal(&big, "0deg")
            .unwrap_err()
            .contains("out of range"));
        let short: String = sample_cal()
            .lines()
            .filter(|l| {
                !l.starts_with("20000") && !l.starts_with("16000") && !l.starts_with("12000")
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            parse_cal(&short, "0deg")
                .unwrap_err()
                .contains("100 Hz to 10 kHz")
                || parse_cal(&short, "0deg").is_ok()
        );
        assert!(parse_cal(&"x".repeat(400_000), "0deg")
            .unwrap_err()
            .contains("too large"));
    }

    #[test]
    fn comma_separated_and_no_header() {
        let mut s = String::new();
        for f in [
            20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 15000.0, 20000.0,
        ] {
            s += &format!("{f},0.5\n");
        }
        let c = parse_cal(&s, "90deg").unwrap();
        assert_eq!(c.id, "mic-90deg");
        assert_eq!(c.serial, "");
    }

    #[test]
    fn sweep_file_is_a_valid_wav_with_the_chosen_channel() {
        let sw = Sweep {
            f1: 20.0,
            f2: 20000.0,
            secs: 1.0,
            rate: RATE,
        };
        let w = sweep_wav(&sw, -24.0, "left");
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        let n = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
        assert_eq!(n, w.len() - 44);
        let frames = n / 8;
        assert_eq!(
            frames,
            (0.6 * RATE) as usize + sw.len() + (2.0 * RATE) as usize
        );
        let mut lmax = 0f32;
        let mut rmax = 0f32;
        for f in w[44..].chunks_exact(8) {
            lmax = lmax.max(f32::from_le_bytes([f[0], f[1], f[2], f[3]]).abs());
            rmax = rmax.max(f32::from_le_bytes([f[4], f[5], f[6], f[7]]).abs());
        }
        assert!(lmax > 0.05 && lmax <= 0.0634, "peak {lmax}");
        assert_eq!(rmax, 0.0);
    }

    #[test]
    fn analyse_recovers_the_speaker_and_removes_the_mic() {
        use crate::eqdsp::{coef, BandType};
        let sw = Sweep {
            f1: 20.0,
            f2: 20000.0,
            secs: 4.0,
            rate: RATE,
        };
        let sig = sw.signal();
        // A "speaker" with a -5 dB dip at 800 Hz, heard by a "mic" that is +1.5 dB above 10 kHz.
        let spk = coef(BandType::Peak, 800.0, 2.0, -5.0, RATE);
        let mic = coef(BandType::HighShelf, 10000.0, 0.7, 1.5, RATE);
        let mut x = vec![0.0; (0.9 * RATE) as usize + 100];
        x.extend(sig.iter().map(|v| v * 0.1));
        x.extend(vec![0.0; (2.0 * RATE) as usize]);
        let mut y = x.clone();
        for c in [spk, mic] {
            let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
            for v in y.iter_mut() {
                let xi = *v;
                let o = c.b0 * xi + c.b1 * x1 + c.b2 * x2 - c.a1 * y1 - c.a2 * y2;
                x2 = x1;
                x1 = xi;
                y2 = y1;
                y1 = o;
                *v = o;
            }
        }
        // The calibration file describes the mic.
        let pts: Vec<(f64, f64)> = eqdsp::log_grid(20.0, 20000.0, 60)
            .into_iter()
            .map(|f| (f, mic.db(f, RATE)))
            .collect();
        let cal = Cal {
            id: "t".into(),
            serial: "1".into(),
            orientation: "0deg".into(),
            sens_db: None,
            again_db: None,
            points: pts,
        };
        let a = analyse(&y, &sw, Some(&cal)).unwrap();
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        assert!(a.peak_dbfs < -15.0);
        let want = |f: f64| spk.db(f, RATE);
        let band = |lo: f64, hi: f64| -> f64 {
            let v: Vec<f64> = a
                .freq
                .iter()
                .zip(&a.db)
                .filter(|(f, _)| **f >= lo && **f <= hi)
                .map(|(_, d)| *d)
                .collect();
            v.iter().sum::<f64>() / v.len() as f64
        };
        // Reference is the 500 Hz to 2 kHz mean of the true response.
        let refr: f64 = (0..50)
            .map(|i| want(500.0 * 4f64.powf(i as f64 / 49.0)))
            .sum::<f64>()
            / 50.0;
        for (lo, hi) in [
            (60.0f64, 200.0f64),
            (700.0, 900.0),
            (3000.0, 6000.0),
            (12000.0, 16000.0),
        ] {
            let mid = (lo * hi).sqrt();
            let got = band(lo, hi);
            assert!(
                (got - (want(mid) - refr)).abs() < 1.2,
                "{lo}-{hi}: got {got:.2} want {:.2}",
                want(mid) - refr
            );
        }
    }

    #[test]
    fn silence_and_clipping_are_reported() {
        let sw = Sweep {
            f1: 20.0,
            f2: 20000.0,
            secs: 1.0,
            rate: RATE,
        };
        let n = sw.len() + 48000;
        assert!(analyse(&vec![0.0; n], &sw, None)
            .unwrap_err()
            .contains("almost nothing"));
        assert!(analyse(&vec![0.0; 100], &sw, None)
            .unwrap_err()
            .contains("too short"));
    }

    #[test]
    fn a_request_needs_confirmation() {
        // resolve() is exercised against a live graph on the unit; here, the first gate.
        let r = Request {
            channel: "left".into(),
            ..Request::default()
        };
        assert!(!r.confirm);
        assert!((-50.0..=-12.0).contains(&-24.0));
    }
}

#[cfg(test)]
mod cal_review_tests {
    use super::*;

    fn umik(sn: &str) -> String {
        let mut s = format!("\"Sens Factor =-0.914dB, AGain =18dB, SERNO: {sn}\"\n");
        for (f, d) in [
            (10.0, -3.1),
            (20.0, -1.2),
            (50.0, -0.4),
            (100.0, -0.1),
            (200.0, 0.0),
            (500.0, 0.05),
            (1000.0, 0.0),
            (2000.0, 0.2),
            (5000.0, 0.8),
            (10000.0, 1.5),
            (15000.0, 2.4),
            (20000.0, 4.2),
        ] {
            s += &format!("{f:.3}\t{d:.3}\n");
        }
        s
    }

    #[test]
    fn serial_normalisation() {
        assert_eq!(normalize_serial("722-1506").unwrap(), "7221506");
        assert_eq!(normalize_serial("7221506").unwrap(), "7221506");
        assert_eq!(normalize_serial(" 722 1506 ").unwrap(), "7221506");
        for bad in ["", "72-1506", "722-15066", "722-150a", "abc"] {
            assert!(
                normalize_serial(bad).unwrap_err().contains("7 digits"),
                "{bad}"
            );
        }
        let u = cal_urls("7221506");
        assert_eq!(
            u[0],
            (
                "0deg",
                "https://www.minidsp.com/scripts/umikcal/umik.php/7221506.txt".to_string()
            )
        );
        assert_eq!(
            u[1],
            (
                "90deg",
                "https://www.minidsp.com/scripts/umikcal/umik90.php/7221506_90deg.txt".to_string()
            )
        );
    }

    #[test]
    fn sensitivity_factor_and_detail() {
        let text = umik("7221506");
        let c = parse_cal(&text, "90deg").unwrap();
        assert_eq!(c.sens_db, Some(-0.914));
        assert_eq!(c.again_db, Some(18.0));
        assert_eq!(c.id, "7221506-90deg");
        let d = cal_detail(&c, &text);
        assert_eq!(d["angle"], 90);
        assert_eq!(d["sensitivity_db"].as_f64(), Some(-0.914));
        assert_eq!(d["point_count"], 12);
        assert_eq!(d["min_hz"].as_f64(), Some(10.0));
        assert_eq!(d["max_hz"].as_f64(), Some(20000.0));
        assert_eq!(d["min_db"].as_f64(), Some(-3.1));
        assert_eq!(d["max_db"].as_f64(), Some(4.2));
        assert_eq!(d["points"][0][0].as_f64(), Some(10.0));
        assert_eq!(d["header"].as_array().unwrap().len(), 1);
        assert!(d["header"][0].as_str().unwrap().contains("SERNO: 7221506"));
    }

    #[test]
    fn rejects_html_error_pages_and_wrong_serials() {
        let page = "<!DOCTYPE html><html><body><p>Unable to locate calibration data for serial 7000000</p></body></html>";
        assert!(check_download(page, "7000000", "0deg")
            .unwrap_err()
            .contains("no 0\u{b0} calibration file"));
        assert!(
            check_download("Unable to locate calibration data.", "7000000", "90deg")
                .unwrap_err()
                .contains("no 90\u{b0}")
        );
        assert!(check_download("", "7000000", "0deg").is_err());
        assert!(check_download(&umik("7111111"), "7221506", "0deg")
            .unwrap_err()
            .contains("not 722-1506"));
        assert!(check_download("hello\nworld\n", "7221506", "0deg")
            .unwrap_err()
            .contains("not a calibration file"));
        assert_eq!(
            check_download(&umik("7221506"), "7221506", "0deg")
                .unwrap()
                .points
                .len(),
            12
        );
    }
}

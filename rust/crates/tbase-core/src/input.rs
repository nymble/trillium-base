// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Multi-source audio input model used by the console input strip and the
//! Signals patch panel. The two views share one settings object: the strip is a
//! simple picker of the primary source; Signals shows every present source.

use serde::{Deserialize, Serialize};

/// Maximum simultaneous input slots mixed and recorded (one stereo pair each).
pub const INPUT_SLOTS: usize = 8;

/// One configured input, identified by a stable id and a port-name glob.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputSource {
    pub id: String,
    /// Glob on graph port names, the same language as [`super::settings::Input::source`].
    #[serde(rename = "match", alias = "source")]
    pub match_glob: String,
    pub enabled: bool,
    pub gain_db: f32,
    /// Mix this source into the take (and write a stem when recording).
    pub record: bool,
    /// Mix this source into the monitor / master (the DAC path).
    pub monitor: bool,
}

impl Default for InputSource {
    fn default() -> Self {
        InputSource {
            id: String::new(),
            match_glob: String::new(),
            enabled: true,
            gain_db: 0.0,
            record: true,
            monitor: false,
        }
    }
}

/// What a live capture, engine tap or receiver is, for labels and safety.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Mic,
    Interface,
    ZeroMic,
    AirplayRx,
    Engine,
    Capture,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Mic => "mic",
            SourceKind::Interface => "interface",
            SourceKind::ZeroMic => "zero-mic",
            SourceKind::AirplayRx => "airplay-receiver",
            SourceKind::Engine => "engine",
            SourceKind::Capture => "capture",
        }
    }

    /// Monitoring this kind to the DAC can feed back, so the console asks first.
    pub fn needs_monitor_confirm(self) -> bool {
        matches!(
            self,
            SourceKind::Mic | SourceKind::Interface | SourceKind::ZeroMic | SourceKind::Capture
        )
    }
}

/// Optional format taken from PipeWire / Pulse (pactl) or ALSA.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatHint {
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
}

/// Display fields derived from a JACK/PipeWire client name and optional format.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceInfo {
    pub id: String,
    pub label: String,
    pub kind: SourceKind,
    pub detail: String,
    pub match_glob: String,
    pub needs_monitor_confirm: bool,
}

/// A lowercase slug used as a source id and as a stem file stem.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let s = out.trim_matches('-').to_string();
    if s.is_empty() {
        "input".into()
    } else {
        s
    }
}

/// Human sentence for rate / channel / bit depth, e.g. "24-bit stereo 48 kHz".
pub fn format_detail(fmt: FormatHint) -> String {
    if fmt.rate == 0 && fmt.channels == 0 && fmt.bits == 0 {
        return String::new();
    }
    let ch = match fmt.channels {
        0 => "",
        1 => "mono",
        2 => "stereo",
        n => return format_detail_n(fmt, n),
    };
    let mut parts = Vec::new();
    if fmt.bits > 0 {
        parts.push(format!("{}-bit", fmt.bits));
    }
    if !ch.is_empty() {
        parts.push(ch.to_string());
    }
    if fmt.rate > 0 {
        if fmt.rate % 1000 == 0 {
            parts.push(format!("{} kHz", fmt.rate / 1000));
        } else {
            parts.push(format!("{} Hz", fmt.rate));
        }
    }
    parts.join(" ")
}

fn format_detail_n(fmt: FormatHint, n: u32) -> String {
    let bits = if fmt.bits > 0 {
        format!("{}-bit ", fmt.bits)
    } else {
        String::new()
    };
    let rate = if fmt.rate == 0 {
        String::new()
    } else if fmt.rate % 1000 == 0 {
        format!(" {} kHz", fmt.rate / 1000)
    } else {
        format!(" {} Hz", fmt.rate)
    };
    format!("{bits}{n}ch{rate}")
}

/// Default glob that selects a client's capture or output audio ports.
pub fn default_glob(client: &str) -> String {
    let c = client.trim();
    if c.is_empty() {
        return String::new();
    }
    // Keep a trailing wildcard so a product string with a suffix still matches.
    format!("{c}*:capture_*")
}

fn looks_like_engine(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.contains("fluidsynth")
        || l.contains("zynaddsubfx")
        || l.contains("zynadd")
        || l.contains("mpd")
        || l.contains("music player daemon")
        || l.contains("scsynth")
        || l.contains("supercol")
        || l.contains("faust")
        || l.contains("cabbage")
}

fn looks_like_airplay_rx(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.contains("airplay-receiver")
        || l.contains("airplay (tbase)")
        || l.contains("airplay (pilab)") // receivers set up before the rename
        || l.contains("shairport")
}

fn looks_like_zero_mic(s: &str) -> bool {
    s.to_ascii_lowercase().contains("trillium zero mic")
}

fn looks_like_yeti(s: &str) -> bool {
    s.to_ascii_lowercase().contains("yeti")
}

fn looks_like_scarlett(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.contains("scarlett") || l.contains("focusrite")
}

fn looks_like_nordic(s: &str, fmt: Option<FormatHint>) -> bool {
    let l = s.to_ascii_lowercase();
    if l.contains("1915:1025") || l.contains("1915-1025") {
        return true;
    }
    // The unit enumerates as a generic "USB Composite Device" at 8 kHz mono.
    // The name is enough: a mismatched format hint from another USB source
    // must not relabel it.
    if l.contains("usb composite device") {
        return true;
    }
    fmt.is_some_and(|f| f.rate == 8000 && f.channels == 1 && l.contains("usb"))
}

/// Classify a graph client (and its output port names) for the patch panel.
pub fn classify(client: &str, ports: &[&str], fmt: Option<FormatHint>) -> SourceInfo {
    let blob = format!("{client} {}", ports.join(" "));
    let (kind, label, glob_tail) = if looks_like_zero_mic(&blob) {
        (
            SourceKind::ZeroMic,
            "Trillium Zero Mic".to_string(),
            "*:capture_*",
        )
    } else if looks_like_yeti(&blob) {
        let label = if client.to_ascii_lowercase().contains("yeti nano")
            || blob.to_ascii_lowercase().contains("yeti nano")
        {
            "Yeti Nano"
        } else {
            "Yeti"
        };
        (SourceKind::Mic, label.to_string(), "*:capture_*")
    } else if looks_like_scarlett(&blob) {
        (
            SourceKind::Interface,
            if client.is_empty() {
                "Scarlett".into()
            } else {
                short_client(client)
            },
            "*:capture_*",
        )
    } else if looks_like_nordic(&blob, fmt) {
        (
            SourceKind::Capture,
            "USB capture (Nordic, 8 kHz mono)".to_string(),
            "*:capture_*",
        )
    } else if looks_like_airplay_rx(&blob) {
        (
            SourceKind::AirplayRx,
            "AirPlay receiver".to_string(),
            "*:output_*",
        )
    } else if looks_like_engine(&blob) {
        let label = if blob.to_ascii_lowercase().contains("fluid") {
            "FluidSynth".to_string()
        } else if blob.to_ascii_lowercase().contains("zyn") {
            "ZynAddSubFX".to_string()
        } else if blob.to_ascii_lowercase().contains("mpd")
            || blob.to_ascii_lowercase().contains("music player")
        {
            "Music player".to_string()
        } else {
            short_client(client)
        };
        (SourceKind::Engine, label, ":*")
    } else {
        let kind = if blob.to_ascii_lowercase().contains("capture")
            || blob.to_ascii_lowercase().contains("mic")
        {
            SourceKind::Mic
        } else {
            SourceKind::Capture
        };
        (kind, short_client(client), "*:capture_*")
    };
    let match_glob = match glob_tail {
        ":*" => format!("{client}:*"),
        _ => format!("{client}{glob_tail}"),
    };
    let mut detail = format_detail(fmt.unwrap_or_default());
    if kind == SourceKind::Capture && looks_like_nordic(&blob, fmt) && detail.is_empty() {
        detail = "16-bit mono 8 kHz".into();
    }
    SourceInfo {
        id: slug(&label),
        label,
        kind,
        detail,
        match_glob,
        needs_monitor_confirm: kind.needs_monitor_confirm(),
    }
}

fn short_client(client: &str) -> String {
    let c = client.split('/').next().unwrap_or(client).trim();
    if c.is_empty() {
        "Input".into()
    } else {
        c.to_string()
    }
}

/// File name for a stem inside a take folder (`stem-<id>.wav`).
pub fn stem_filename(id: &str) -> String {
    format!("stem-{}.wav", slug(id))
}

/// If `sources` is empty, copy the legacy single-source fields into it.
pub fn ensure_sources(
    source: &str,
    gain_db: f32,
    record: bool,
    monitor: bool,
    sources: &mut Vec<InputSource>,
) {
    if sources
        .iter()
        .any(|s| !s.match_glob.trim().is_empty() || !s.id.is_empty())
    {
        for s in sources.iter_mut() {
            if s.id.is_empty() && !s.match_glob.is_empty() {
                s.id = slug(&s.match_glob);
            }
        }
        return;
    }
    sources.clear();
    if source.trim().is_empty() {
        return;
    }
    sources.push(InputSource {
        id: slug(source),
        match_glob: source.trim().to_string(),
        enabled: true,
        gain_db,
        record,
        monitor,
    });
}

/// Find the configured source that the simple picker (`Input.source`) refers to.
pub fn primary_index(source: &str, sources: &[InputSource]) -> Option<usize> {
    let want = source.trim();
    if want.is_empty() {
        return sources.iter().position(|s| s.enabled);
    }
    sources
        .iter()
        .position(|s| s.match_glob == want)
        .or_else(|| {
            sources.iter().position(|s| {
                crate::glob::matches(want, &s.match_glob)
                    || crate::glob::matches(&s.match_glob, want)
            })
        })
}

/// Apply a simple-picker change to the matching `sources` row (creating it if needed).
pub fn apply_primary(
    source: &str,
    gain_db: f32,
    record: bool,
    monitor: bool,
    enabled: bool,
    sources: &mut Vec<InputSource>,
) {
    if source.trim().is_empty() {
        return;
    }
    if let Some(i) = primary_index(source, sources) {
        sources[i].match_glob = source.trim().to_string();
        sources[i].gain_db = gain_db;
        sources[i].record = record;
        sources[i].monitor = monitor;
        sources[i].enabled = enabled;
        if sources[i].id.is_empty() {
            sources[i].id = slug(source);
        }
    } else {
        sources.push(InputSource {
            id: slug(source),
            match_glob: source.trim().to_string(),
            enabled,
            gain_db,
            record,
            monitor,
        });
    }
}

/// Keep the legacy single-source fields in sync with the primary row.
pub fn sync_legacy(
    src: &InputSource,
    source: &mut String,
    gain_db: &mut f32,
    record: &mut bool,
    monitor: &mut bool,
) {
    *source = src.match_glob.clone();
    *gain_db = src.gain_db;
    *record = src.record;
    *monitor = src.monitor;
}

/// Enabled sources, in settings order, assigned to slots 0..INPUT_SLOTS-1.
/// True when a configured row is the same device as a live capture (id, glob, or ports).
pub fn source_matches(cfg: &InputSource, id: &str, match_glob: &str, ports: &[String]) -> bool {
    if !cfg.id.is_empty() && cfg.id == id {
        return true;
    }
    if !cfg.match_glob.is_empty() && cfg.match_glob == match_glob {
        return true;
    }
    if !cfg.match_glob.is_empty()
        && ports
            .iter()
            .any(|p| crate::glob::matches(&cfg.match_glob, p))
    {
        return true;
    }
    if !cfg.match_glob.is_empty()
        && !match_glob.is_empty()
        && (crate::glob::matches(&cfg.match_glob, match_glob)
            || crate::glob::matches(match_glob, &cfg.match_glob))
    {
        return true;
    }
    false
}

pub fn slot_map(sources: &[InputSource]) -> Vec<(usize, &InputSource)> {
    sources
        .iter()
        .filter(|s| s.enabled && !s.match_glob.trim().is_empty())
        .take(INPUT_SLOTS)
        .enumerate()
        .collect()
}

/// JACK short names for one input slot. Slot 0 keeps the historical `input_l` / `input_r`.
pub fn slot_port_names(slot: usize) -> Option<[&'static str; 2]> {
    match slot {
        0 => Some(["input_l", "input_r"]),
        1 => Some(["input_2_l", "input_2_r"]),
        2 => Some(["input_3_l", "input_3_r"]),
        3 => Some(["input_4_l", "input_4_r"]),
        4 => Some(["input_5_l", "input_5_r"]),
        5 => Some(["input_6_l", "input_6_r"]),
        6 => Some(["input_7_l", "input_7_r"]),
        7 => Some(["input_8_l", "input_8_r"]),
        _ => None,
    }
}

/// One-line description of a recording's sources for the record card.
pub fn record_source_line(synth: bool, armed: &[String]) -> String {
    let master = "Trillium Synth output (post master, limiter)";
    if !synth && armed.is_empty() {
        return master.into();
    }
    if armed.is_empty() {
        return master.into();
    }
    let inputs = armed.join(", ");
    format!(
        "{master} and input stem{}: {inputs}",
        if armed.len() == 1 { "" } else { "s" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_stems() {
        assert_eq!(slug("Yeti Nano"), "yeti-nano");
        assert_eq!(
            slug("USB capture (Nordic, 8 kHz mono)"),
            "usb-capture-nordic-8-khz-mono"
        );
        assert_eq!(stem_filename("Yeti Nano"), "stem-yeti-nano.wav");
        assert_eq!(slug("***"), "input");
    }

    #[test]
    fn format_details() {
        assert_eq!(
            format_detail(FormatHint {
                rate: 48000,
                channels: 2,
                bits: 24
            }),
            "24-bit stereo 48 kHz"
        );
        assert_eq!(
            format_detail(FormatHint {
                rate: 8000,
                channels: 1,
                bits: 16
            }),
            "16-bit mono 8 kHz"
        );
        assert_eq!(
            format_detail(FormatHint {
                rate: 44100,
                channels: 2,
                bits: 16
            }),
            "16-bit stereo 44100 Hz"
        );
        assert_eq!(format_detail(FormatHint::default()), "");
    }

    #[test]
    fn classifies_known_devices() {
        let y = classify(
            "Yeti Nano Analog Stereo",
            &["Yeti Nano Analog Stereo:capture_FL"],
            Some(FormatHint {
                rate: 48000,
                channels: 2,
                bits: 24,
            }),
        );
        assert_eq!(y.id, "yeti-nano");
        assert_eq!(y.label, "Yeti Nano");
        assert_eq!(y.kind, SourceKind::Mic);
        assert!(y.needs_monitor_confirm);
        assert_eq!(y.detail, "24-bit stereo 48 kHz");
        assert!(y.match_glob.contains("Yeti Nano"));

        let n = classify(
            "USB Composite Device Mono",
            &["USB Composite Device Mono:capture_MONO"],
            Some(FormatHint {
                rate: 8000,
                channels: 1,
                bits: 16,
            }),
        );
        assert_eq!(n.label, "USB capture (Nordic, 8 kHz mono)");
        assert_eq!(n.kind, SourceKind::Capture);
        assert!(n.needs_monitor_confirm);

        let z = classify(
            "Trillium Zero Mic",
            &["Trillium Zero Mic:capture_FL"],
            Some(FormatHint {
                rate: 48000,
                channels: 2,
                bits: 16,
            }),
        );
        assert_eq!(z.kind, SourceKind::ZeroMic);
        assert_eq!(z.label, "Trillium Zero Mic");

        let a = classify(
            "AirPlay (tbase)",
            &["AirPlay (tbase)/airplay-receiver:output_FL"],
            None,
        );
        assert_eq!(a.kind, SourceKind::AirplayRx);
        assert!(!a.needs_monitor_confirm);
        assert_eq!(a.label, "AirPlay receiver");

        let f = classify("fluidsynth-midi", &["fluidsynth-midi:left"], None);
        assert_eq!(f.kind, SourceKind::Engine);
        assert_eq!(f.label, "FluidSynth");
        assert!(!f.needs_monitor_confirm);

        let s = classify(
            "Scarlett 2i2",
            &["Scarlett 2i2:capture_FL"],
            Some(FormatHint {
                rate: 48000,
                channels: 2,
                bits: 24,
            }),
        );
        assert_eq!(s.kind, SourceKind::Interface);
        assert!(s.needs_monitor_confirm);
        assert!(s.label.contains("Scarlett"));
    }

    #[test]
    fn legacy_settings_fill_sources() {
        let mut srcs = vec![];
        ensure_sources("Yeti Nano*:capture_*", -6.0, true, false, &mut srcs);
        assert_eq!(srcs.len(), 1);
        assert_eq!(srcs[0].match_glob, "Yeti Nano*:capture_*");
        assert_eq!(srcs[0].gain_db, -6.0);
        assert!(srcs[0].record && !srcs[0].monitor);
        // second call does not duplicate
        ensure_sources("Yeti Nano*:capture_*", 0.0, false, true, &mut srcs);
        assert_eq!(srcs.len(), 1);
        assert_eq!(srcs[0].gain_db, -6.0);
    }

    #[test]
    fn primary_picker_does_not_drop_other_sources() {
        let mut srcs = vec![
            InputSource {
                id: "yeti-nano".into(),
                match_glob: "Yeti Nano*:capture_*".into(),
                enabled: true,
                gain_db: 0.0,
                record: true,
                monitor: false,
            },
            InputSource {
                id: "airplay-receiver".into(),
                match_glob: "airplay-receiver:output_*".into(),
                enabled: true,
                gain_db: -3.0,
                record: true,
                monitor: false,
            },
        ];
        apply_primary("Yeti Nano*:capture_*", 2.0, false, false, true, &mut srcs);
        assert_eq!(srcs.len(), 2);
        assert_eq!(srcs[0].gain_db, 2.0);
        assert!(!srcs[0].record);
        assert_eq!(srcs[1].gain_db, -3.0);
        assert!(srcs[1].record);
        apply_primary(
            "USB Composite Device*:capture_*",
            0.0,
            true,
            false,
            true,
            &mut srcs,
        );
        assert_eq!(srcs.len(), 3);
        assert!(srcs[0].enabled);
        assert!(srcs[1].enabled);
    }

    #[test]
    fn slot_map_caps_and_skips_disabled() {
        let srcs: Vec<_> = (0..10)
            .map(|i| InputSource {
                id: format!("s{i}"),
                match_glob: format!("s{i}:*"),
                enabled: i != 1,
                ..Default::default()
            })
            .collect();
        let map = slot_map(&srcs);
        assert_eq!(map.len(), INPUT_SLOTS);
        assert_eq!(map[0].1.id, "s0");
        assert_eq!(map[1].1.id, "s2");
        assert_eq!(slot_port_names(0), Some(["input_l", "input_r"]));
        assert_eq!(slot_port_names(1), Some(["input_2_l", "input_2_r"]));
        assert!(slot_port_names(8).is_none());
    }

    #[test]
    fn record_line_lists_stems() {
        assert_eq!(
            record_source_line(true, &[]),
            "Trillium Synth output (post master, limiter)"
        );
        assert!(record_source_line(true, &["yeti-nano".into()]).contains("stem: yeti-nano"));
        assert!(
            record_source_line(true, &["yeti-nano".into(), "nordic".into()]).contains("stems:")
        );
    }

    #[test]
    fn source_matches_legacy_glob_to_live_ports() {
        let cfg = InputSource {
            id: "yeti-nano-capture".into(),
            match_glob: "Yeti Nano*:capture_*".into(),
            enabled: true,
            ..Default::default()
        };
        let ports = vec![
            "Yeti Nano Analog Stereo:capture_FL".into(),
            "Yeti Nano Analog Stereo:capture_FR".into(),
        ];
        assert!(source_matches(
            &cfg,
            "yeti-nano",
            "Yeti Nano Analog Stereo*:capture_*",
            &ports
        ));
        assert!(!source_matches(
            &cfg,
            "nordic",
            "USB Composite Device Mono*:capture_*",
            &["USB Composite Device Mono:capture_MONO".into()]
        ));
    }

    #[test]
    fn nordic_name_wins_over_a_mismatched_format_hint() {
        let info = classify(
            "USB Composite Device Mono",
            &["USB Composite Device Mono:capture_MONO"],
            Some(FormatHint {
                channels: 2,
                rate: 48000,
                bits: 24,
            }),
        );
        assert_eq!(info.label, "USB capture (Nordic, 8 kHz mono)");
        assert_eq!(info.kind, SourceKind::Capture);
    }
}

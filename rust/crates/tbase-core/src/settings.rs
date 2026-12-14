// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Console settings: audio safety, recording and archival switches, watchdog.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Settings {
    pub audio: Audio,
    pub input: Input,
    pub midi: Midi,
    pub recording: Recording,
    pub archive: Archive,
    pub watchdog: Watchdog,
    pub system: System,
    pub updates: Updates,
    /// Offline-first network policy (crate::netpolicy).
    pub network: crate::netpolicy::Network,
    pub radio: Radio,
    /// First-start questions (crate::firstrun).
    pub firstrun: crate::firstrun::FirstRun,
}

/// Radio station checks. Stations are checked when first added and when selected for play;
/// this only sets the background re-check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Radio {
    /// Background re-check of every station: "off" (default, opt-in), "daily" or "weekly".
    pub background_check: String,
}

impl Default for Radio {
    fn default() -> Self {
        Radio {
            background_check: "off".into(),
        }
    }
}

impl Radio {
    /// Seconds between background checks of one station, or None when off.
    pub fn period_s(&self) -> Option<u64> {
        match self.background_check.as_str() {
            "off" => None,
            "daily" => Some(86400),
            "weekly" => Some(7 * 86400),
            _ => None,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !["off", "daily", "weekly"].contains(&self.background_check.as_str()) {
            return Err("radio.background_check must be off, daily or weekly".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// Ports the synth output is connected to on start (PipeWire names via the JACK API).
    pub output_ports: Vec<String>,
    /// PipeWire sink the watchdog suspends and resumes.
    pub dac_sink: String,
    /// Start the engine (with a fade-in) when the service starts.
    pub start_engine: bool,
    /// Music-only bit-perfect mode (off by default): while the synth is idle and the player
    /// volume is 100%, music plays to the DAC at the file's own rate and bit depth.
    pub music_bit_perfect: bool,
}

impl Default for Audio {
    fn default() -> Self {
        Audio {
            output_ports: vec![
                "Built-in Audio Stereo:playback_FL".into(),
                "Built-in Audio Stereo:playback_FR".into(),
            ],
            dac_sink: "alsa_output.platform-soc_107c000000_sound.stereo-fallback".into(),
            start_engine: true,
            music_bit_perfect: false,
        }
    }
}

/// The console's audio input strip: an external source (a USB microphone, an audio
/// interface) connected to the synth node's `input_l`/`input_r` ports. It never reaches
/// the DAC unless `monitor` is on, so a microphone near the speakers cannot feed back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    /// Glob on graph port names for the source, e.g. "Yeti Nano*:capture_*". The first
    /// two matching audio outputs feed left and right (a mono source feeds both).
    /// Empty: nothing is connected automatically.
    pub source: String,
    /// Connect the source whenever it appears (at start, after a replug).
    pub autoconnect: bool,
    /// Input gain in dB (-60..=+24).
    pub gain_db: f32,
    /// Mix the input into the synth output (and so the DAC). Off by default.
    pub monitor: bool,
    /// Include the input in local recordings even when it is not monitored.
    pub record: bool,
    /// Per-source settings for the Signals patch panel. The simple Devices
    /// picker uses `source` / `gain_db` / `record` / `monitor` as the primary
    /// row; those fields stay in sync with the matching entry here. An empty
    /// list is treated as the legacy single source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<crate::input::InputSource>,
}

impl Default for Input {
    fn default() -> Self {
        Input {
            source: String::new(),
            autoconnect: true,
            gain_db: 0.0,
            monitor: false,
            record: true,
            sources: vec![],
        }
    }
}

impl Input {
    /// Fill `sources` from the legacy fields when the list is empty, then
    /// keep the primary row aligned with `source`.
    pub fn normalize(&mut self) {
        crate::input::ensure_sources(
            &self.source,
            self.gain_db,
            self.record,
            self.monitor,
            &mut self.sources,
        );
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Midi {
    /// Connect every MIDI source in the graph to an input slot automatically.
    pub autoconnect: bool,
    /// Sources never auto-connected (globs).
    pub ignore: Vec<String>,
    /// Known controllers, matched in order. Routes use `input = "device:<id>"`.
    pub devices: Vec<crate::devices::DeviceClass>,
}

impl Default for Midi {
    fn default() -> Self {
        Midi {
            autoconnect: true,
            ignore: vec!["*Midi Through*".into()],
            devices: crate::devices::default_classes(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recording {
    /// Allow recording the synth output to local storage.
    pub enabled: bool,
    /// Directory for recordings; `~` expands to the service user's home.
    pub location: String,
    /// Recording stops when free space falls below this.
    pub min_free_mb: u64,
    /// Warn about recordings not filed to the NAS after this many hours.
    pub unfiled_warn_hours: u32,
}

impl Default for Recording {
    fn default() -> Self {
        Recording {
            enabled: true,
            location: "~/.local/share/trillium-base/recordings".into(),
            min_free_mb: 2048,
            unfiled_warn_hours: 24,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Archive {
    /// Copy finished recordings to the NAS. Off by default; local may be enough.
    pub enabled: bool,
    /// "manual" or "after-each".
    pub mode: String,
    /// SMB share for recordings (the dedicated PilabRecordings share).
    pub target: String,
    /// NAS account that may write only to that share.
    pub account: String,
    /// Root-only credentials file on the Pi (never read by the console).
    pub credentials_file: String,
    /// Set once the NAS account exists and a test login passed.
    pub configured: bool,
}

impl Default for Archive {
    fn default() -> Self {
        Archive {
            enabled: false,
            mode: "manual".into(),
            target: String::new(), // e.g. "//<nas-host>/Recordings"; set in the console
            account: "pilab-rec".into(),
            credentials_file: "/etc/trillium-base/secrets/nas-rec.cred".into(),
            configured: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watchdog {
    /// Suspend and resume the DAC sink when a dropout storm is detected.
    pub enabled: bool,
    /// Xruns per second that count as a storm.
    pub xruns_per_s: f32,
    /// Seconds the storm must last.
    pub hold_s: u32,
    /// Minimum seconds between two interventions.
    pub cooldown_s: u32,
}

impl Default for Watchdog {
    fn default() -> Self {
        Watchdog {
            enabled: true,
            xruns_per_s: 5.0,
            hold_s: 6,
            cooldown_s: 120,
        }
    }
}

/// How this unit uses the network: one setting, two exclusive modes.
///
/// - `airplay` (the default; also accepts the older name `standalone`): PTP off, the
///   AirPlay 2 receiver may run, Energy-Efficient Ethernet left as negotiated (or
///   restored if this unit switched it off). Phones and Macs can play to this unit.
/// - `multi-device` (also accepts `multi-unit`): PTP on over UDP, the AirPlay 2
///   receiver (and nqptp) stopped so UDP 319/320 are free, Energy-Efficient Ethernet
///   off on eth0. Use this when several units share AES67 streams and a clock.
///
/// The two cannot share UDP 319/320. The system clock (systemd-timesyncd) is not
/// changed in either mode; PTP owning the clock on followers comes later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct System {
    /// "airplay" or "multi-device". Legacy names "standalone" and "multi-unit" are
    /// accepted and stored as the new ones.
    pub profile: String,
    /// Derived from `profile` on load and save; kept so older files and APIs still parse.
    pub ptp: bool,
    /// PTP transport when the mode is multi-device. "UDPv4" is the AES67/Dante default
    /// (UDP 319/320 are free once the AirPlay 2 receiver is stopped). "L2" remains available.
    pub ptp_transport: String,
    /// PTP priority1 (lower wins the grandmaster election; 128 is the default).
    pub ptp_priority1: u8,
    /// Derived from `profile` on load and save; kept so older files and APIs still parse.
    pub eee_off: bool,
}

impl Default for System {
    fn default() -> Self {
        System {
            profile: "airplay".into(),
            ptp: false,
            ptp_transport: "UDPv4".into(),
            ptp_priority1: 128,
            eee_off: false,
        }
    }
}

impl System {
    /// Map a stored or typed value to the canonical name, or leave unknown values as-is.
    pub fn canonical_profile(s: &str) -> String {
        match s.trim() {
            "multi-device" | "multi-unit" => "multi-device".into(),
            "airplay" | "standalone" | "" => "airplay".into(),
            other => other.to_string(),
        }
    }

    /// Accept only the two modes (including the older names).
    pub fn parse_profile(s: &str) -> Result<String, String> {
        let p = Self::canonical_profile(s);
        if p == "airplay" || p == "multi-device" {
            Ok(p)
        } else {
            Err("system.profile must be airplay or multi-device (legacy names: standalone, multi-unit)".into())
        }
    }

    /// Canonical profile name and flags that follow from it.
    pub fn normalize(&mut self) {
        self.profile = Self::canonical_profile(&self.profile);
        let md = self.multi_device();
        self.ptp = md;
        self.eee_off = md;
        if self.ptp_transport != "L2" {
            self.ptp_transport = "UDPv4".into();
        }
    }

    pub fn multi_device(&self) -> bool {
        matches!(self.profile.as_str(), "multi-device" | "multi-unit")
    }

    /// Older name, same as `multi_device`.
    pub fn multi_unit(&self) -> bool {
        self.multi_device()
    }

    pub fn ptp_on(&self) -> bool {
        self.multi_device()
    }

    pub fn eee_off_on(&self) -> bool {
        self.multi_device()
    }
}

/// Application updates (docs/updates.md). Off until the owner turns them on; the
/// timer (`tbase-update.timer`) is enabled only while `mode` is not "off".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// "stable" or "beta" (beta also takes GitHub pre-releases).
    pub channel: String,
    /// "off", "notify" (check and show what is available) or "automatic" (install it
    /// inside the window, with health check and automatic rollback).
    pub mode: String,
    /// Local time window for timed checks and installs, "HH:MM-HH:MM"; empty = any time.
    pub window: String,
    /// "github:owner/repo" or a direct manifest URL (https).
    pub source: String,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            channel: "beta".into(),
            mode: "off".into(),
            window: "03:00-05:00".into(),
            source: crate::update::DEFAULT_SOURCE.into(),
        }
    }
}

impl Updates {
    pub fn validate(&self) -> Result<(), String> {
        if !["stable", "beta"].contains(&self.channel.as_str()) {
            return Err("updates.channel must be stable or beta".into());
        }
        if !["off", "notify", "automatic"].contains(&self.mode.as_str()) {
            return Err("updates.mode must be off, notify or automatic".into());
        }
        crate::update::in_window(&self.window, 0).map_err(|e| format!("updates.window: {e}"))?;
        let s = self.source.trim();
        if !(s.starts_with("github:") || s.starts_with("https://")) {
            return Err(
                "updates.source must be github:owner/repo or an https:// manifest URL".into(),
            );
        }
        Ok(())
    }
}

impl Settings {
    pub fn from_toml(s: &str) -> Result<Settings, String> {
        let mut st: Settings = toml::from_str(s).map_err(|e| e.to_string())?;
        // A file from before the first-start questions existed is an already set-up unit.
        let has_firstrun = toml::from_str::<toml::Table>(s)
            .map(|t| t.contains_key("firstrun"))
            .unwrap_or(false);
        if !has_firstrun {
            st.firstrun = crate::firstrun::FirstRun::migrated();
        }
        crate::devices::upgrade_classes(&mut st.midi.devices);
        st.system.normalize();
        Ok(st)
    }
    /// Whether `f` may reach the internet under this unit's network policy.
    pub fn net_allows(&self, f: crate::netpolicy::Feature) -> Result<(), String> {
        use crate::netpolicy::Feature;
        if !self.firstrun.done
            && matches!(
                f,
                Feature::RadioArt
                    | Feature::ArtworkLookup
                    | Feature::RadioDirectory
                    | Feature::FirmwareRelease
                    | Feature::Updates
            )
        {
            return Err("Not set up yet: answer the welcome questions in the console first (cover art, artwork lookup, the station directory and update checks stay off until then)".into());
        }
        self.network.allows(f, self.radio_checks_on())
    }
    /// Background station re-checks (`radio.background_check`); off until the owner turns it on.
    pub fn radio_checks_on(&self) -> bool {
        self.radio.period_s().is_some()
    }
    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string_pretty(self).map_err(|e| e.to_string())
    }
    /// Human status of the archive switch for the console.
    pub fn archive_status(&self) -> (&'static str, String) {
        let a = &self.archive;
        match (a.enabled, a.configured) {
            (false, _) => ("off", "Off. Recordings stay on this device only.".into()),
            (true, _) if a.target.trim().is_empty() => (
                "not-configured",
                "Not configured: set a target share (for example //nas-host/Recordings). Nothing is mounted or copied.".into(),
            ),
            (true, false) => (
                "not-configured",
                format!(
                    "Not configured: the NAS account {} for {} has not been set up yet. Nothing is mounted or copied.",
                    a.account, a.target
                ),
            ),
            (true, true) => ("ready", format!("Ready: {} mode to {} as {}.", a.mode, a.target, a.account)),
        }
    }
}

#[cfg(test)]
mod radio_tests {
    use super::*;

    #[test]
    fn radio_background_check_defaults_to_off_and_rejects_others() {
        let d = Settings::default();
        assert_eq!(d.radio.background_check, "off");
        assert_eq!(d.radio.period_s(), None);
        let s: Settings = toml::from_str("").unwrap();
        assert_eq!(s.radio.background_check, "off");
        for (v, p) in [
            ("off", None),
            ("daily", Some(86400)),
            ("weekly", Some(7 * 86400)),
        ] {
            let r = Radio {
                background_check: v.into(),
            };
            assert!(r.validate().is_ok());
            assert_eq!(r.period_s(), p);
        }
        for v in ["", "hourly", "Weekly", "monthly"] {
            assert!(
                Radio {
                    background_check: v.into()
                }
                .validate()
                .is_err(),
                "{v}"
            );
        }
        let s: Settings = toml::from_str("[radio]\nbackground_check = \"daily\"\n").unwrap();
        assert_eq!(s.radio.background_check, "daily");
    }
}

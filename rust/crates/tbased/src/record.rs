// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Local recording (32-bit float WAV) with a small record card (`record.toml`) per take.
//!
//! A take records what is playing. When the player (Music, Radio or Spoken) is playing as the
//! take starts, it records the player's stream: a PipeWire capture (`music_out::REC_NODE`)
//! that the output loop links to every player stream, so it is the signal the speakers get
//! (after the player volume). Otherwise it records the synth master (post limiter), and when
//! input sources are armed, each one is also written as a stem (`stem-<id>.wav`) in the same
//! folder as the master (`<id>.wav`). Recordings are masters until filed to the NAS Archive.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::audio::RtShared;
use crate::timefmt;
use tbase_core::input::{stem_filename, INPUT_SLOTS};

/// Stop before a WAV reaches the 4 GiB RIFF limit.
const MAX_BYTES: u64 = 3_500_000_000;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StemCard {
    pub id: String,
    pub label: String,
    pub path: String,
    pub channels: u16,
    pub sample_rate: u32,
    pub format: String,
    pub bytes: u64,
    pub duration_s: f64,
    pub dropped_frames: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RecordCard {
    pub id: String,
    pub created: String,
    pub created_unix: i64,
    pub duration_s: f64,
    pub sample_rate: u32,
    pub channels: u16,
    pub format: String,
    pub bytes: u64,
    pub source: String,
    pub scene: String,
    /// "master" until a verified copy is filed on the NAS Archive.
    pub role: String,
    pub filed: bool,
    pub filed_to: String,
    /// SPDX id or LicenseRef-*; never guessed.
    pub rights: String,
    pub dropped_frames: u64,
    /// Per-armed-input stems written next to the master WAV. Empty on older takes.
    pub stems: Vec<StemCard>,
    /// "player" (Music, Radio or Spoken) or "synth". Empty on older takes (synth).
    pub what: String,
    /// What the player was playing when the take started (title, station).
    pub playing: String,
    /// Where a player take was recorded: "source" (the player's stream, before any EQ) or
    /// "heard" (after the speaker's Output chain). Empty on older takes and synth takes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tap: String,
    /// Loudest sample of the master, dBFS (-120 for a silent take). Absent on older takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_dbfs: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RecState {
    pub recording: bool,
    /// "player" or "synth" while recording.
    pub what: String,
    pub id: String,
    pub seconds: f64,
    pub path: String,
    pub last_error: String,
}

/// An armed input to snapshot when a take starts.
#[derive(Clone, Debug)]
pub struct StemSpec {
    pub slot: usize,
    pub id: String,
    pub label: String,
}

struct StemWriter {
    spec: StemSpec,
    file: File,
    frames: u64,
    dropped: u64,
}

struct Active {
    file: File,
    dir: PathBuf,
    card: RecordCard,
    frames: u64,
    stems: Vec<StemWriter>,
    /// Loudest synth-master sample so far (linear).
    peak: f32,
    /// The player capture, when the take records the player.
    cap: Option<Cap>,
}

/// The player capture: `pw-cat --record` writing raw float frames, copied into the take's WAV
/// by a reader thread.
struct Cap {
    child: Child,
    thread: Option<std::thread::JoinHandle<()>>,
    frames: Arc<AtomicU64>,
    peak: Arc<AtomicU32>,
}

impl Cap {
    fn start(file: &File, sr: u32, last_error: Arc<Mutex<String>>) -> Result<Cap, String> {
        let props = format!(
            "{{ node.name = \"{}\" node.description = \"Recorder (what is playing)\" application.name = \"Trillium Base recorder\" node.autoconnect = false }}",
            crate::music_out::REC_NODE
        );
        let mut child = Command::new("taskset")
            .args([
                "-c",
                "0-2",
                "pw-cat",
                "--record",
                "--raw",
                "--format",
                "f32",
                "--channels",
                "2",
                "--rate",
            ])
            .arg(sr.to_string())
            .arg("-P")
            .arg(props)
            .arg("-")
            .env_remove("PIPEWIRE_LATENCY")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not start the player capture (pw-cat): {e}"))?;
        let mut out = child.stdout.take().ok_or("player capture: no output")?;
        let mut f = file.try_clone().map_err(|e| e.to_string())?;
        let frames = Arc::new(AtomicU64::new(0));
        let peak = Arc::new(AtomicU32::new(0));
        let (fr, pk) = (frames.clone(), peak.clone());
        let thread = std::thread::Builder::new()
            .name("rec-player".into())
            .spawn(move || {
                let mut buf = vec![0u8; 32768];
                let mut carry: Vec<u8> = Vec::new();
                loop {
                    let n = match out.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    carry.extend_from_slice(&buf[..n]);
                    let whole = carry.len() - carry.len() % 8;
                    if whole == 0 {
                        continue;
                    }
                    let mut p = f32::from_bits(pk.load(Ordering::Relaxed));
                    for c in carry[..whole].chunks_exact(4) {
                        let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]).abs();
                        if v.is_finite() && v > p {
                            p = v;
                        }
                    }
                    pk.store(p.to_bits(), Ordering::Relaxed);
                    if let Err(e) = f.write_all(&carry[..whole]) {
                        *last_error.lock().unwrap() = format!("write failed: {e}");
                        break;
                    }
                    fr.fetch_add((whole / 8) as u64, Ordering::Relaxed);
                    carry.drain(..whole);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Cap {
            child,
            thread: Some(thread),
            frames,
            peak,
        })
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Peak level a take at or below this is digital silence.
pub const SILENT_DB: f64 = -120.0;

/// dBFS of a linear peak, rounded to 0.1 dB (SILENT_DB for silence).
pub fn peak_db(p: f32) -> f64 {
    if p <= 1e-6 {
        SILENT_DB
    } else {
        ((20.0 * (p as f64).log10()) * 10.0).round() / 10.0
    }
}

pub struct Recorder {
    shared: Arc<RtShared>,
    sr: u32,
    active: Mutex<Option<Active>>,
    last_error: Arc<Mutex<String>>,
}

fn wav_header(f: &mut File, sr: u32, data_bytes: u32) -> std::io::Result<()> {
    let ch = 2u16;
    let bits = 32u16;
    let block = ch * bits / 8;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_bytes).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&3u16.to_le_bytes())?; // IEEE float
    f.write_all(&ch.to_le_bytes())?;
    f.write_all(&sr.to_le_bytes())?;
    f.write_all(&(sr * block as u32).to_le_bytes())?;
    f.write_all(&block.to_le_bytes())?;
    f.write_all(&bits.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;
    Ok(())
}

fn write_samples(file: &mut File, s1: &[f32], s2: &[f32], peak: &mut f32) -> std::io::Result<u64> {
    let mut buf = Vec::with_capacity((s1.len() + s2.len()) * 4);
    for v in s1.iter().chain(s2.iter()) {
        let a = v.abs();
        if a.is_finite() && a > *peak {
            *peak = a;
        }
        buf.extend_from_slice(&v.to_le_bytes());
    }
    file.write_all(&buf)?;
    Ok(((s1.len() + s2.len()) / 2) as u64)
}

impl Recorder {
    pub fn new(shared: Arc<RtShared>, sr: u32) -> Recorder {
        Recorder {
            shared,
            sr,
            active: Mutex::new(None),
            last_error: Arc::new(Mutex::new(String::new())),
        }
    }

    pub fn is_recording(&self) -> bool {
        self.active.lock().unwrap().is_some()
    }

    pub fn state(&self) -> RecState {
        let a = self.active.lock().unwrap();
        RecState {
            recording: a.is_some(),
            what: a.as_ref().map(|x| x.card.what.clone()).unwrap_or_default(),
            id: a.as_ref().map(|x| x.card.id.clone()).unwrap_or_default(),
            seconds: a
                .as_ref()
                .map(|x| x.frames() as f64 / self.sr as f64)
                .unwrap_or(0.0),
            path: a
                .as_ref()
                .map(|x| x.dir.display().to_string())
                .unwrap_or_default(),
            last_error: self.last_error.lock().unwrap().clone(),
        }
    }

    /// Start a take. `player`: record the player (Music, Radio, Spoken; `playing` names what it
    /// plays) instead of the synth master; armed input stems are only taken with the synth.
    pub fn start(
        &self,
        base: &Path,
        scene: &str,
        source: &str,
        stems: Vec<StemSpec>,
        player: bool,
        playing: &str,
    ) -> Result<String, String> {
        let stems = if player { vec![] } else { stems };
        let mut a = self.active.lock().unwrap();
        if a.is_some() {
            return Err("already recording".into());
        }
        let now = timefmt::now_secs();
        let id = format!("{}{}", tbase_core::legacy::REC_PREFIX, timefmt::stamp(now));
        let dir = base.join(&id);
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut file = File::create(dir.join(format!("{id}.wav"))).map_err(|e| e.to_string())?;
        wav_header(&mut file, self.sr, 0).map_err(|e| e.to_string())?;
        let mut stem_writers = Vec::new();
        let mut stem_cards = Vec::new();
        for spec in stems {
            if spec.slot >= INPUT_SLOTS {
                continue;
            }
            let name = stem_filename(&spec.id);
            let path = dir.join(&name);
            let mut f = File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            wav_header(&mut f, self.sr, 0).map_err(|e| e.to_string())?;
            stem_cards.push(StemCard {
                id: spec.id.clone(),
                label: spec.label.clone(),
                path: name,
                channels: 2,
                sample_rate: self.sr,
                format: "wav-f32le".into(),
                ..Default::default()
            });
            stem_writers.push(StemWriter {
                spec,
                file: f,
                frames: 0,
                dropped: 0,
            });
        }
        let cap = if player {
            match Cap::start(&file, self.sr, self.last_error.clone()) {
                Ok(c) => Some(c),
                Err(e) => {
                    let _ = fs::remove_dir_all(&dir);
                    return Err(e);
                }
            }
        } else {
            None
        };
        let card = RecordCard {
            id: id.clone(),
            what: if player { "player" } else { "synth" }.into(),
            playing: playing.to_string(),
            tap: if player {
                crate::eq::tap_in_use()
            } else {
                String::new()
            },
            created: timefmt::iso_local(now),
            created_unix: now,
            sample_rate: self.sr,
            channels: 2,
            format: "wav-f32le".into(),
            source: source.to_string(),
            scene: scene.to_string(),
            role: "master".into(),
            filed: false,
            rights: "LicenseRef-proprietary".into(),
            stems: stem_cards,
            ..Default::default()
        };
        self.shared.rec_dropped.store(0, Ordering::Relaxed);
        *a = Some(Active {
            file,
            dir,
            card,
            frames: 0,
            stems: stem_writers,
            peak: 0.0,
            cap,
        });
        self.shared.rec_armed.store(true, Ordering::Release);
        *self.last_error.lock().unwrap() = String::new();
        Ok(id)
    }

    /// Drains the master ring and any armed stem rings into their open files.
    /// Call often (every ~50 ms). `stem_rx[slot]` is the ring for that input slot.
    pub fn drain(&self, rx: &mut rtrb::Consumer<f32>, stem_rx: &mut [rtrb::Consumer<f32>]) {
        let mut a = self.active.lock().unwrap();
        // A take of the player keeps none of the synth.
        let synth = a
            .as_mut()
            .filter(|act| act.cap.is_none())
            .map(|act| (&mut act.file, &mut act.frames, &mut act.peak));
        drain_into(rx, synth, &self.last_error);
        if let Some(act) = a.as_mut() {
            for st in &mut act.stems {
                if st.spec.slot >= stem_rx.len() {
                    continue;
                }
                let err = Mutex::new(String::new());
                let mut pk = 0.0f32;
                drain_into(
                    &mut stem_rx[st.spec.slot],
                    Some((&mut st.file, &mut st.frames, &mut pk)),
                    &err,
                );
                let e = err.lock().unwrap().clone();
                if !e.is_empty() {
                    *self.last_error.lock().unwrap() = format!("stem {}: {e}", st.spec.id);
                }
            }
        }
    }

    /// Bytes written so far by the open take (0 if idle).
    pub fn bytes(&self) -> u64 {
        self.active
            .lock()
            .unwrap()
            .as_ref()
            .map(|a| a.frames() * 8)
            .unwrap_or(0)
    }

    pub fn too_big(&self) -> bool {
        self.bytes() >= MAX_BYTES
    }

    pub fn stop(
        &self,
        rx: &mut rtrb::Consumer<f32>,
        stem_rx: &mut [rtrb::Consumer<f32>],
    ) -> Result<RecordCard, String> {
        self.shared.rec_armed.store(false, Ordering::Release);
        std::thread::sleep(std::time::Duration::from_millis(30));
        self.drain(rx, stem_rx);
        let mut a = self.active.lock().unwrap();
        let Some(mut act) = a.take() else {
            return Err("not recording".into());
        };
        if let Some(c) = act.cap.as_mut() {
            c.stop();
            act.frames = c.frames.load(Ordering::Relaxed);
            act.peak = f32::from_bits(c.peak.load(Ordering::Relaxed));
        }
        finish_wav(&mut act.file, self.sr, act.frames)?;
        act.card.duration_s = act.frames as f64 / self.sr as f64;
        act.card.bytes = act.frames * 8 + 44;
        act.card.peak_dbfs = Some(peak_db(act.peak));
        act.card.dropped_frames = self.shared.rec_dropped.load(Ordering::Relaxed);
        for (i, st) in act.stems.iter_mut().enumerate() {
            finish_wav(&mut st.file, self.sr, st.frames)?;
            if let Some(c) = act.card.stems.get_mut(i) {
                c.duration_s = st.frames as f64 / self.sr as f64;
                c.bytes = st.frames * 8 + 44;
                c.dropped_frames = st.dropped;
            }
        }
        let body = toml::to_string_pretty(&act.card).map_err(|e| e.to_string())?;
        fs::write(
            act.dir.join("record.toml"),
            format!("# Trillium Base recording card (Dublin Core-style catalog fields)\n{body}"),
        )
        .map_err(|e| e.to_string())?;
        Ok(act.card)
    }

    pub fn set_error(&self, e: String) {
        *self.last_error.lock().unwrap() = e;
    }
}

impl Active {
    fn frames(&self) -> u64 {
        self.cap
            .as_ref()
            .map(|c| c.frames.load(Ordering::Relaxed))
            .unwrap_or(self.frames)
    }
}

fn drain_into(
    rx: &mut rtrb::Consumer<f32>,
    dest: Option<(&mut File, &mut u64, &mut f32)>,
    last_error: &Mutex<String>,
) {
    let n = rx.slots();
    if n == 0 {
        return;
    }
    let Ok(chunk) = rx.read_chunk(n - n % 2) else {
        return;
    };
    if let Some((file, frames, peak)) = dest {
        let (s1, s2) = chunk.as_slices();
        match write_samples(file, s1, s2, peak) {
            Ok(f) => *frames += f,
            Err(e) => *last_error.lock().unwrap() = format!("write failed: {e}"),
        }
    }
    chunk.commit_all();
}

fn finish_wav(file: &mut File, sr: u32, frames: u64) -> Result<(), String> {
    let data = (frames * 8).min(u32::MAX as u64 - 64) as u32;
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    wav_header(file, sr, data).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())
}

/// All record cards under `base`, newest first.
pub fn list(base: &Path) -> Vec<RecordCard> {
    let mut v = vec![];
    if let Ok(rd) = fs::read_dir(base) {
        for e in rd.flatten() {
            let p = e.path().join("record.toml");
            if let Ok(s) = fs::read_to_string(&p) {
                if let Ok(c) = toml::from_str::<RecordCard>(&s) {
                    v.push(c);
                }
            }
        }
    }
    v.sort_by_key(|x| std::cmp::Reverse(x.created_unix));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_stereo(p: &mut rtrb::Producer<f32>, frames: usize, l: f32, r: f32) {
        for _ in 0..frames {
            assert!(p.push(l).is_ok());
            assert!(p.push(r).is_ok());
        }
    }

    #[test]
    fn take_writes_master_and_per_input_stems() {
        let shared = Arc::new(RtShared::default());
        let rec = Recorder::new(shared.clone(), 48000);
        let dir = tempfile_dir();
        let (mut m_tx, mut m_rx) = rtrb::RingBuffer::new(4096);
        let mut stem_pairs: Vec<(rtrb::Producer<f32>, rtrb::Consumer<f32>)> = (0..INPUT_SLOTS)
            .map(|_| rtrb::RingBuffer::new(4096))
            .collect();
        let stems = vec![
            StemSpec {
                slot: 0,
                id: "yeti-nano".into(),
                label: "Yeti Nano".into(),
            },
            StemSpec {
                slot: 1,
                id: "nordic".into(),
                label: "USB capture (Nordic, 8 kHz mono)".into(),
            },
        ];
        let id = rec
            .start(&dir, "default", "master and stems", stems, false, "")
            .unwrap();
        push_stereo(&mut m_tx, 4, 0.25, -0.25);
        push_stereo(&mut stem_pairs[0].0, 4, 0.5, 0.5);
        push_stereo(&mut stem_pairs[1].0, 4, 0.1, 0.0);
        let mut stem_rx: Vec<rtrb::Consumer<f32>> =
            stem_pairs.into_iter().map(|(_, rx)| rx).collect();
        rec.drain(&mut m_rx, &mut stem_rx);
        let card = rec.stop(&mut m_rx, &mut stem_rx).unwrap();
        assert_eq!(card.id, id);
        assert_eq!(card.channels, 2);
        assert_eq!(card.stems.len(), 2);
        assert_eq!(card.stems[0].path, "stem-yeti-nano.wav");
        assert_eq!(card.stems[1].path, "stem-nordic.wav");
        assert_eq!((card.what.as_str(), card.peak_dbfs), ("synth", Some(-12.0)));
        let take = dir.join(&id);
        assert!(take.join(format!("{id}.wav")).is_file());
        assert!(take.join("stem-yeti-nano.wav").is_file());
        assert!(take.join("stem-nordic.wav").is_file());
        let listed = list(&dir);
        assert_eq!(listed[0].stems.len(), 2);
        // Older cards without a stems field still load.
        let old = "id = \"x\"\ncreated = \"t\"\ncreated_unix = 1\nduration_s = 1.0\nsample_rate = 48000\nchannels = 2\nformat = \"wav-f32le\"\nbytes = 44\nsource = \"s\"\nscene = \"d\"\nrole = \"master\"\nfiled = false\nfiled_to = \"\"\nrights = \"LicenseRef-proprietary\"\ndropped_frames = 0\n";
        let c: RecordCard = toml::from_str(old).unwrap();
        assert!(c.stems.is_empty());
        assert!(c.peak_dbfs.is_none() && c.what.is_empty());
        assert_eq!(peak_db(0.0), SILENT_DB);
    }

    fn tempfile_dir() -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("tbase-rec-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        p
    }
}

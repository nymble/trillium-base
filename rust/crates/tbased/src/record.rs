// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Local recording of the synth output (32-bit float WAV) with a small record card
//! (`record.toml`) per take. When input sources are armed, each one is also written
//! as a stem (`stem-<id>.wav`) in the same folder as the master mix (`<id>.wav`).
//! Recordings are masters until filed to the NAS Archive.

use std::fs::{self, File};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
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
}

#[derive(Clone, Debug, Serialize)]
pub struct RecState {
    pub recording: bool,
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
}

pub struct Recorder {
    shared: Arc<RtShared>,
    sr: u32,
    active: Mutex<Option<Active>>,
    last_error: Mutex<String>,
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

fn write_samples(file: &mut File, s1: &[f32], s2: &[f32]) -> std::io::Result<u64> {
    let mut buf = Vec::with_capacity((s1.len() + s2.len()) * 4);
    for v in s1.iter().chain(s2.iter()) {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    file.write_all(&buf)?;
    Ok(((s1.len() + s2.len()) / 2) as u64)
}

impl Recorder {
    pub fn new(shared: Arc<RtShared>, sr: u32) -> Recorder {
        Recorder { shared, sr, active: Mutex::new(None), last_error: Mutex::new(String::new()) }
    }

    pub fn is_recording(&self) -> bool {
        self.active.lock().unwrap().is_some()
    }

    pub fn state(&self) -> RecState {
        let a = self.active.lock().unwrap();
        RecState {
            recording: a.is_some(),
            id: a.as_ref().map(|x| x.card.id.clone()).unwrap_or_default(),
            seconds: a.as_ref().map(|x| x.frames as f64 / self.sr as f64).unwrap_or(0.0),
            path: a.as_ref().map(|x| x.dir.display().to_string()).unwrap_or_default(),
            last_error: self.last_error.lock().unwrap().clone(),
        }
    }

    pub fn start(&self, base: &Path, scene: &str, source: &str, stems: Vec<StemSpec>) -> Result<String, String> {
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
            stem_writers.push(StemWriter { spec, file: f, frames: 0, dropped: 0 });
        }
        let card = RecordCard {
            id: id.clone(),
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
        *a = Some(Active { file, dir, card, frames: 0, stems: stem_writers });
        self.shared.rec_armed.store(true, Ordering::Release);
        *self.last_error.lock().unwrap() = String::new();
        Ok(id)
    }

    /// Drains the master ring and any armed stem rings into their open files.
    /// Call often (every ~50 ms). `stem_rx[slot]` is the ring for that input slot.
    pub fn drain(&self, rx: &mut rtrb::Consumer<f32>, stem_rx: &mut [rtrb::Consumer<f32>]) {
        let mut a = self.active.lock().unwrap();
        drain_into(rx, a.as_mut().map(|act| (&mut act.file, &mut act.frames)), &self.last_error);
        if let Some(act) = a.as_mut() {
            for st in &mut act.stems {
                if st.spec.slot >= stem_rx.len() {
                    continue;
                }
                let err = Mutex::new(String::new());
                drain_into(&mut stem_rx[st.spec.slot], Some((&mut st.file, &mut st.frames)), &err);
                let e = err.lock().unwrap().clone();
                if !e.is_empty() {
                    *self.last_error.lock().unwrap() = format!("stem {}: {e}", st.spec.id);
                }
            }
        }
    }

    /// Bytes written so far by the open take (0 if idle).
    pub fn bytes(&self) -> u64 {
        self.active.lock().unwrap().as_ref().map(|a| a.frames * 8).unwrap_or(0)
    }

    pub fn too_big(&self) -> bool {
        self.bytes() >= MAX_BYTES
    }

    pub fn stop(&self, rx: &mut rtrb::Consumer<f32>, stem_rx: &mut [rtrb::Consumer<f32>]) -> Result<RecordCard, String> {
        self.shared.rec_armed.store(false, Ordering::Release);
        std::thread::sleep(std::time::Duration::from_millis(30));
        self.drain(rx, stem_rx);
        let mut a = self.active.lock().unwrap();
        let Some(mut act) = a.take() else { return Err("not recording".into()) };
        finish_wav(&mut act.file, self.sr, act.frames)?;
        act.card.duration_s = act.frames as f64 / self.sr as f64;
        act.card.bytes = act.frames * 8 + 44;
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
        fs::write(act.dir.join("record.toml"), format!("# Trillium Base recording card (Dublin Core-style catalog fields)\n{body}")).map_err(|e| e.to_string())?;
        Ok(act.card)
    }

    pub fn set_error(&self, e: String) {
        *self.last_error.lock().unwrap() = e;
    }
}

fn drain_into(rx: &mut rtrb::Consumer<f32>, dest: Option<(&mut File, &mut u64)>, last_error: &Mutex<String>) {
    let n = rx.slots();
    if n == 0 {
        return;
    }
    let Ok(chunk) = rx.read_chunk(n - n % 2) else { return };
    if let Some((file, frames)) = dest {
        let (s1, s2) = chunk.as_slices();
        match write_samples(file, s1, s2) {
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
    v.sort_by(|a, b| b.created_unix.cmp(&a.created_unix));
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
        let mut stem_pairs: Vec<(rtrb::Producer<f32>, rtrb::Consumer<f32>)> =
            (0..INPUT_SLOTS).map(|_| rtrb::RingBuffer::new(4096)).collect();
        let stems = vec![
            StemSpec { slot: 0, id: "yeti-nano".into(), label: "Yeti Nano".into() },
            StemSpec { slot: 1, id: "nordic".into(), label: "USB capture (Nordic, 8 kHz mono)".into() },
        ];
        let id = rec.start(&dir, "default", "master and stems", stems).unwrap();
        push_stereo(&mut m_tx, 4, 0.25, -0.25);
        push_stereo(&mut stem_pairs[0].0, 4, 0.5, 0.5);
        push_stereo(&mut stem_pairs[1].0, 4, 0.1, 0.0);
        let mut stem_rx: Vec<rtrb::Consumer<f32>> = stem_pairs.into_iter().map(|(_, rx)| rx).collect();
        rec.drain(&mut m_rx, &mut stem_rx);
        let card = rec.stop(&mut m_rx, &mut stem_rx).unwrap();
        assert_eq!(card.id, id);
        assert_eq!(card.channels, 2);
        assert_eq!(card.stems.len(), 2);
        assert_eq!(card.stems[0].path, "stem-yeti-nano.wav");
        assert_eq!(card.stems[1].path, "stem-nordic.wav");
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
    }

    fn tempfile_dir() -> PathBuf {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!("tbase-rec-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        p
    }
}

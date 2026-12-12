// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The Spoken player: decode (Symphonia) -> time-stretch (WSOLA, pitch kept) -> gain -> a
//! PipeWire playback stream.
//!
//! The stream is a `pw-cat` child process fed raw f32 on stdin, created with
//! `node.autoconnect = false` and named `tbase.spoken`, so it never links itself: the
//! console's output router links it to the outputs chosen on the Music page (the DAC, AirPlay
//! speakers, ...) exactly like the music player. No device level is touched; the player's own
//! gain is applied to the samples here. The thread runs at normal priority on the service's
//! CPUs (0-2); nothing here goes near the synth's isolated CPU.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::decode::Decoder;
use crate::stretch::Wsola;

/// PipeWire node name of the Spoken player's stream.
pub const NODE_NAME: &str = "tbase.spoken";
/// Requested stream latency; position reports subtract it (times the speed).
const LATENCY_S: f64 = 0.15;

#[derive(Clone, Debug)]
pub struct PlayFile {
    pub path: PathBuf,
    /// Start of this file on the item's timeline.
    pub start_ms: u64,
    pub duration_ms: u64,
}

impl PlayFile {
    /// A file of an indexed item, at `path` (the caller resolves it against the library root).
    pub fn from_entry(path: PathBuf, f: &tbase_spoken_model::FileEntry) -> PlayFile {
        PlayFile {
            path,
            start_ms: f.start_ms,
            duration_ms: f.duration_ms,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlayRequest {
    pub files: Vec<PlayFile>,
    /// Item timeline position to start at.
    pub pos_ms: u64,
    pub speed: f64,
    /// Linear gain, 0..1.
    pub gain: f32,
    /// Chapter boundaries on the item timeline (sorted), for "sleep at end of chapter".
    pub chapter_ends: Vec<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sleep {
    Off,
    At(Instant),
    EndOfChapter,
}

/// Why a run ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Ended {
    Running,
    Stopped,
    EndOfItem,
    Sleep,
    Error(String),
}

pub struct Shared {
    pub pos_ms: AtomicU64,
    gain_bits: AtomicU32,
    pub rate: AtomicU32,
    pub sleep: Mutex<Sleep>,
    pub ended: Mutex<Ended>,
}

impl Shared {
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.gain_bits.load(Ordering::Relaxed))
    }
}

struct Run {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

pub struct Engine {
    pub sh: Arc<Shared>,
    run: Mutex<Option<Run>>,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

impl Engine {
    pub fn new() -> Engine {
        Engine {
            sh: Arc::new(Shared {
                pos_ms: AtomicU64::new(0),
                gain_bits: AtomicU32::new(0.25f32.to_bits()),
                rate: AtomicU32::new(0),
                sleep: Mutex::new(Sleep::Off),
                ended: Mutex::new(Ended::Stopped),
            }),
            run: Mutex::new(None),
        }
    }

    pub fn is_running(&self) -> bool {
        *self.sh.ended.lock().unwrap() == Ended::Running
    }

    pub fn set_gain(&self, g: f32) {
        self.sh
            .gain_bits
            .store(g.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_sleep(&self, s: Sleep) {
        *self.sh.sleep.lock().unwrap() = s;
    }

    /// Stop the current run (fades out, waits for it to finish) and return the position.
    pub fn stop(&self) -> u64 {
        let run = self.run.lock().unwrap().take();
        if let Some(r) = run {
            r.stop.store(true, Ordering::SeqCst);
            let _ = r.thread.join();
        }
        let mut e = self.sh.ended.lock().unwrap();
        if *e == Ended::Running {
            *e = Ended::Stopped;
        }
        self.sh.pos_ms.load(Ordering::Relaxed)
    }

    pub fn play(&self, req: PlayRequest) {
        self.stop();
        self.set_gain(req.gain);
        self.sh.pos_ms.store(req.pos_ms, Ordering::Relaxed);
        self.sh.rate.store(0, Ordering::Relaxed);
        *self.sh.ended.lock().unwrap() = Ended::Running;
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sh) = (stop.clone(), self.sh.clone());
        let thread = std::thread::Builder::new()
            .name("spoken-play".into())
            .spawn(move || {
                let r = run(&req, &st, &sh);
                *sh.ended.lock().unwrap() = match r {
                    Ok(e) => e,
                    Err(e) => {
                        eprintln!("[error] spoken: {e}");
                        Ended::Error(e)
                    }
                };
            })
            .expect("spawn spoken player");
        *self.run.lock().unwrap() = Some(Run { stop, thread });
    }
}

struct Sink {
    child: Child,
    stdin: Option<ChildStdin>,
    rate: u32,
    bytes: Vec<u8>,
}

impl Sink {
    fn open(rate: u32) -> Result<Sink, String> {
        let props = format!(
            "{{ node.name = \"{NODE_NAME}\" node.description = \"Spoken player\" media.role = \"Music\" application.name = \"Trillium Base Spoken\" node.autoconnect = false }}"
        );
        let mut child = Command::new("pw-cat")
            .args([
                "--playback",
                "--raw",
                "--format",
                "f32",
                "--channels",
                "2",
                "--target",
                "0",
            ])
            .arg("--rate")
            .arg(rate.to_string())
            .arg("--latency")
            .arg(format!("{}ms", (LATENCY_S * 1000.0) as u32))
            .arg("-P")
            .arg(props)
            .arg("-")
            // The service's own low-latency request is for the synth, not for this stream.
            .env_remove("PIPEWIRE_LATENCY")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("pw-cat: {e}"))?;
        let stdin = child.stdin.take();
        if let Some(s) = &stdin {
            // A small pipe keeps pause and position close to what is heard (about 50 ms).
            use std::os::unix::io::AsRawFd;
            let want = ((rate as usize * 8) / 20).clamp(4096, 1 << 16) as libc::c_int;
            unsafe {
                libc::fcntl(s.as_raw_fd(), libc::F_SETPIPE_SZ, want);
            }
        }
        Ok(Sink {
            child,
            stdin,
            rate,
            bytes: Vec::new(),
        })
    }

    fn write(&mut self, frames: &[f32]) -> Result<(), String> {
        self.bytes.clear();
        self.bytes.reserve(frames.len() * 4);
        for x in frames {
            self.bytes.extend_from_slice(&x.to_le_bytes());
        }
        match self.stdin.as_mut() {
            Some(s) => s
                .write_all(&self.bytes)
                .map_err(|e| format!("audio stream closed: {e}")),
            None => Err("audio stream closed".into()),
        }
    }

    /// End of stream: let PipeWire play what is buffered, then make sure the child is gone.
    fn close(mut self) {
        drop(self.stdin.take());
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(800) {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn file_at(files: &[PlayFile], pos_ms: u64) -> usize {
    files
        .iter()
        .rposition(|f| f.start_ms <= pos_ms)
        .unwrap_or(0)
}

fn run(req: &PlayRequest, stop: &AtomicBool, sh: &Shared) -> Result<Ended, String> {
    if req.files.is_empty() {
        return Ok(Ended::EndOfItem);
    }
    let speed = req.speed.clamp(0.5, 3.0);
    let mut sink: Option<Sink> = None;
    let mut gain = 0.0f32; // fade in on the first block
    let mut idx = file_at(&req.files, req.pos_ms);
    let mut offset_ms = req.pos_ms.saturating_sub(req.files[idx].start_ms);
    let mut chapter_end_armed: Option<u64> = None;
    let mut dec_buf: Vec<f32> = Vec::with_capacity(16384);
    let mut out: Vec<f32> = Vec::with_capacity(32768);
    loop {
        let f = &req.files[idx];
        let mut dec = Decoder::open(&f.path, offset_ms as f64 / 1000.0)?;
        let rate = dec.rate.max(8000);
        if sink.as_ref().map(|s| s.rate) != Some(rate) {
            if let Some(s) = sink.take() {
                s.close();
            }
            sink = Some(Sink::open(rate)?);
            sh.rate.store(rate, Ordering::Relaxed);
        }
        let mut st = if (speed - 1.0).abs() > 0.01 {
            Some(Wsola::new(rate, speed))
        } else {
            None
        };
        let base_ms = f.start_ms + offset_ms;
        let mut src_frames: f64 = 0.0;
        let mut more = true;
        while more {
            dec_buf.clear();
            out.clear();
            more = dec.next_into(&mut dec_buf)?;
            match st.as_mut() {
                Some(w) => {
                    w.push(&dec_buf);
                    if more {
                        w.pull_into(&mut out)
                    } else {
                        w.flush(&mut out)
                    }
                    src_frames = w.source_frames();
                }
                None => {
                    out.extend_from_slice(&dec_buf);
                    src_frames += (dec_buf.len() / 2) as f64;
                }
            }
            // Position heard now: what was written, less the stream latency.
            let written_ms = base_ms + (src_frames * 1000.0 / rate as f64) as u64;
            let heard = written_ms
                .saturating_sub((LATENCY_S * 1000.0 * speed) as u64)
                .max(base_ms.min(written_ms));
            sh.pos_ms.store(
                heard.min(f.start_ms + f.duration_ms.max(1)),
                Ordering::Relaxed,
            );

            // Sleep timer: fade over the last 8 s, then stop; or stop at the chapter's end.
            let mut sleep_gain = 1.0f32;
            let mut sleep_now = false;
            let sl = *sh.sleep.lock().unwrap();
            match sl {
                Sleep::At(t) => {
                    let left = t.saturating_duration_since(Instant::now()).as_secs_f32();
                    if left <= 0.0 {
                        sleep_now = true;
                    } else if left < 8.0 {
                        sleep_gain = left / 8.0;
                    }
                }
                Sleep::EndOfChapter => {
                    let end = *chapter_end_armed.get_or_insert_with(|| {
                        req.chapter_ends
                            .iter()
                            .copied()
                            .find(|&e| e > heard + 500)
                            .unwrap_or(u64::MAX)
                    });
                    if written_ms >= end {
                        sleep_now = true;
                    }
                }
                Sleep::Off => chapter_end_armed = None,
            }
            let stopping = stop.load(Ordering::SeqCst) || sleep_now;
            let target = if stopping {
                0.0
            } else {
                sh.gain() * sleep_gain
            };
            // Ramp to the target over this block (a fade when stopping).
            let frames = out.len() / 2;
            if frames > 0 {
                let ramp = if stopping {
                    frames.min((rate as usize) / 40).max(1)
                } else {
                    frames
                };
                for i in 0..frames {
                    let g = if i < ramp {
                        gain + (target - gain) * (i as f32 + 1.0) / ramp as f32
                    } else {
                        target
                    };
                    out[i * 2] *= g;
                    out[i * 2 + 1] *= g;
                }
                gain = target;
                if let Some(s) = sink.as_mut() {
                    s.write(&out)?;
                }
            }
            if stopping {
                if let Some(mut s) = sink.take() {
                    let _ = s.write(&vec![0.0f32; (rate as usize / 10) * 2]);
                    s.close();
                }
                if sleep_now {
                    *sh.sleep.lock().unwrap() = Sleep::Off;
                    return Ok(Ended::Sleep);
                }
                return Ok(Ended::Stopped);
            }
        }
        idx += 1;
        offset_ms = 0;
        if idx >= req.files.len() {
            if let Some(s) = sink.take() {
                s.close();
            }
            let last = req
                .files
                .last()
                .map(|f| f.start_ms + f.duration_ms)
                .unwrap_or(0);
            sh.pos_ms.store(last, Ordering::Relaxed);
            return Ok(Ended::EndOfItem);
        }
    }
}

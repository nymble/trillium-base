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
//!
//! Lifecycle (one player, never two): every start and stop goes through one lifecycle lock
//! held across the whole "stop -> kill the stream -> bounded join -> spawn -> store" step, so
//! two requests at once can never leave two worker threads or two streams. Each run has a
//! generation; only the current generation may write the shared run state, so a worker that
//! exits late can never change what the next run reports. Stop kills the run's stream at once
//! (which also frees a worker blocked writing to it), reaps it, and waits a bounded time for
//! the worker.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::decode::Decoder;
use crate::stretch::Wsola;

/// PipeWire node name of the Spoken player's stream.
pub const NODE_NAME: &str = "tbase.spoken";
/// Requested stream latency; position reports subtract it (times the speed).
const LATENCY_S: f64 = 0.15;
/// Longest wait for a stopped worker to finish once its stream is gone.
const JOIN_WAIT: Duration = Duration::from_secs(3);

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
    /// Generation of the current run (0: none). Only that run may write `pos_ms`, `rate` and
    /// `ended`.
    generation: AtomicU64,
    /// Worker threads alive right now (at most one outside a stop).
    pub workers: AtomicUsize,
    /// Stream processes alive right now (spawned and not yet reaped).
    pub streams: AtomicUsize,
}

impl Shared {
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.gain_bits.load(Ordering::Relaxed))
    }

    /// The current run's generation (0 when nothing has played).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
    }
}

/// How the stream process is made, for a sample rate. The player uses `pw-cat`; tests use a
/// stand-in that needs no audio hardware.
pub type StreamCommand = Arc<dyn Fn(u32) -> Command + Send + Sync>;

/// The stream process of one run, reachable from `stop()` so it can be killed at once.
#[derive(Default)]
struct Slot {
    child: Option<Child>,
}

struct Ctl {
    generation: u64,
    stop: AtomicBool,
    slot: Mutex<Slot>,
}

impl Ctl {
    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Kill and reap the stream process, if any. Safe to call more than once.
    fn kill_stream(&self, sh: &Shared) {
        let child = self.slot.lock().unwrap().child.take();
        if let Some(mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
            sh.streams.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

struct Run {
    ctl: Arc<Ctl>,
    thread: JoinHandle<()>,
}

pub struct Engine {
    pub sh: Arc<Shared>,
    /// The lifecycle lock: held across every whole start and stop.
    life: Mutex<Option<Run>>,
    next_gen: AtomicU64,
    command: StreamCommand,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

/// The `pw-cat` playback stream command for a sample rate.
pub fn pw_cat_command(rate: u32) -> Command {
    let props = format!(
        "{{ node.name = \"{NODE_NAME}\" node.description = \"Spoken player\" media.role = \"Music\" application.name = \"Trillium Base Spoken\" node.autoconnect = false }}"
    );
    let mut c = Command::new("pw-cat");
    c.args([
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
    .env_remove("PIPEWIRE_LATENCY");
    c
}

impl Engine {
    pub fn new() -> Engine {
        Engine::with_command(Arc::new(pw_cat_command))
    }

    /// A player whose stream process is made by `command` (tests).
    pub fn with_command(command: StreamCommand) -> Engine {
        Engine {
            sh: Arc::new(Shared {
                pos_ms: AtomicU64::new(0),
                gain_bits: AtomicU32::new(0.25f32.to_bits()),
                rate: AtomicU32::new(0),
                sleep: Mutex::new(Sleep::Off),
                ended: Mutex::new(Ended::Stopped),
                generation: AtomicU64::new(0),
                workers: AtomicUsize::new(0),
                streams: AtomicUsize::new(0),
            }),
            life: Mutex::new(None),
            next_gen: AtomicU64::new(1),
            command,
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

    /// Stop the current run and return the position: the stream is killed and reaped and the
    /// worker joined (bounded). Never leaves a worker or a stream behind.
    pub fn stop(&self) -> u64 {
        let mut life = self.life.lock().unwrap();
        self.stop_locked(&mut life);
        self.sh.pos_ms.load(Ordering::Relaxed)
    }

    fn stop_locked(&self, life: &mut Option<Run>) {
        if let Some(r) = life.take() {
            // From here on the old run may not write the shared state.
            self.sh.generation.store(0, Ordering::SeqCst);
            r.ctl.stop.store(true, Ordering::SeqCst);
            // A short fade first when the worker is free to write it; then the stream goes.
            let t0 = Instant::now();
            while !r.thread.is_finished() && t0.elapsed() < Duration::from_millis(250) {
                std::thread::sleep(Duration::from_millis(5));
            }
            r.ctl.kill_stream(&self.sh);
            while !r.thread.is_finished() && t0.elapsed() < JOIN_WAIT {
                std::thread::sleep(Duration::from_millis(5));
            }
            if r.thread.is_finished() {
                let _ = r.thread.join();
            } else {
                // Blocked outside the stream (a file on a stalled network mount): it is
                // stopped, has no stream, cannot open one and cannot write shared state; it
                // exits when the read returns.
                eprintln!(
                    "[warn] spoken: worker {} still busy after stop; detached",
                    r.ctl.generation
                );
            }
        }
        let mut e = self.sh.ended.lock().unwrap();
        if *e == Ended::Running {
            *e = Ended::Stopped;
        }
    }

    pub fn play(&self, req: PlayRequest) {
        let mut life = self.life.lock().unwrap();
        self.stop_locked(&mut life);
        let generation = self.next_gen.fetch_add(1, Ordering::SeqCst);
        self.set_gain(req.gain);
        self.sh.pos_ms.store(req.pos_ms, Ordering::Relaxed);
        self.sh.rate.store(0, Ordering::Relaxed);
        *self.sh.ended.lock().unwrap() = Ended::Running;
        self.sh.generation.store(generation, Ordering::SeqCst);
        let ctl = Arc::new(Ctl {
            generation,
            stop: AtomicBool::new(false),
            slot: Mutex::new(Slot::default()),
        });
        let (c, sh, cmd) = (ctl.clone(), self.sh.clone(), self.command.clone());
        sh.workers.fetch_add(1, Ordering::SeqCst);
        let spawned = std::thread::Builder::new()
            .name("spoken-play".into())
            .spawn(move || {
                let r = run(&req, &c, &sh, &cmd);
                // Whatever happened, the stream of this run is gone when the worker is.
                c.kill_stream(&sh);
                {
                    let mut e = sh.ended.lock().unwrap();
                    if sh.is_current(c.generation) {
                        *e = match r {
                            Ok(x) => x,
                            Err(err) => {
                                eprintln!("[error] spoken: {err}");
                                Ended::Error(err)
                            }
                        };
                    }
                }
                sh.workers.fetch_sub(1, Ordering::SeqCst);
            });
        match spawned {
            Ok(thread) => *life = Some(Run { ctl, thread }),
            Err(e) => {
                self.sh.workers.fetch_sub(1, Ordering::SeqCst);
                self.sh.generation.store(0, Ordering::SeqCst);
                *self.sh.ended.lock().unwrap() = Ended::Error(format!("spawn: {e}"));
            }
        }
    }
}

struct Sink {
    stdin: Option<ChildStdin>,
    rate: u32,
    bytes: Vec<u8>,
}

impl Sink {
    /// Start the stream process for this run, unless the run is stopping.
    fn open(
        rate: u32,
        ctl: &Ctl,
        sh: &Shared,
        cmd: &StreamCommand,
    ) -> Result<Option<Sink>, String> {
        // Checked and spawned under the slot lock: stop() sets the flag and then takes this
        // lock to kill, so a stopped run can never start a new stream.
        let mut slot = ctl.slot.lock().unwrap();
        if ctl.stopping() {
            return Ok(None);
        }
        let mut child = cmd(rate)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("pw-cat: {e}"))?;
        sh.streams.fetch_add(1, Ordering::SeqCst);
        let stdin = child.stdin.take();
        if let Some(s) = &stdin {
            // A small pipe keeps pause and position close to what is heard (about 50 ms).
            use std::os::unix::io::AsRawFd;
            let want = ((rate as usize * 8) / 20).clamp(4096, 1 << 16) as libc::c_int;
            unsafe {
                libc::fcntl(s.as_raw_fd(), libc::F_SETPIPE_SZ, want);
            }
        }
        slot.child = Some(child);
        Ok(Some(Sink {
            stdin,
            rate,
            bytes: Vec::new(),
        }))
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

    /// End of stream: let PipeWire play what is buffered, then make sure the process is gone.
    fn close(mut self, ctl: &Ctl, sh: &Shared) {
        drop(self.stdin.take());
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(800) && !ctl.stopping() {
            let done = {
                let mut slot = ctl.slot.lock().unwrap();
                match slot.child.as_mut().map(|c| c.try_wait()) {
                    Some(Ok(Some(_))) | None => {
                        if slot.child.take().is_some() {
                            sh.streams.fetch_sub(1, Ordering::SeqCst);
                        }
                        true
                    }
                    _ => false,
                }
            };
            if done {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        ctl.kill_stream(sh);
    }
}

fn file_at(files: &[PlayFile], pos_ms: u64) -> usize {
    files
        .iter()
        .rposition(|f| f.start_ms <= pos_ms)
        .unwrap_or(0)
}

fn run(req: &PlayRequest, ctl: &Ctl, sh: &Shared, cmd: &StreamCommand) -> Result<Ended, String> {
    if req.files.is_empty() {
        return Ok(Ended::EndOfItem);
    }
    let mine = |v: u64, a: &AtomicU64| {
        if sh.is_current(ctl.generation) {
            a.store(v, Ordering::Relaxed);
        }
    };
    let speed = req.speed.clamp(0.5, 3.0);
    let mut sink: Option<Sink> = None;
    let mut gain = 0.0f32; // fade in on the first block
    let mut idx = file_at(&req.files, req.pos_ms);
    let mut offset_ms = req.pos_ms.saturating_sub(req.files[idx].start_ms);
    let mut chapter_end_armed: Option<u64> = None;
    let mut dec_buf: Vec<f32> = Vec::with_capacity(16384);
    let mut out: Vec<f32> = Vec::with_capacity(32768);
    loop {
        if ctl.stopping() {
            return Ok(Ended::Stopped);
        }
        let f = &req.files[idx];
        let mut dec = Decoder::open(&f.path, offset_ms as f64 / 1000.0)?;
        let rate = dec.rate.max(8000);
        if sink.as_ref().map(|s| s.rate) != Some(rate) {
            if let Some(s) = sink.take() {
                s.close(ctl, sh);
            }
            match Sink::open(rate, ctl, sh, cmd)? {
                Some(s) => sink = Some(s),
                None => return Ok(Ended::Stopped),
            }
            if sh.is_current(ctl.generation) {
                sh.rate.store(rate, Ordering::Relaxed);
            }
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
            mine(heard.min(f.start_ms + f.duration_ms.max(1)), &sh.pos_ms);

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
            let stopping = ctl.stopping() || sleep_now;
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
                    if let Err(e) = s.write(&out) {
                        // The stream was killed by stop(): a stop, not an error.
                        if ctl.stopping() {
                            return Ok(Ended::Stopped);
                        }
                        return Err(e);
                    }
                }
            }
            if stopping {
                if let Some(mut s) = sink.take() {
                    let _ = s.write(&vec![0.0f32; (rate as usize / 10) * 2]);
                    s.close(ctl, sh);
                }
                if sleep_now && sh.is_current(ctl.generation) {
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
                s.close(ctl, sh);
            }
            let last = req
                .files
                .last()
                .map(|f| f.start_ms + f.duration_ms)
                .unwrap_or(0);
            mine(last, &sh.pos_ms);
            return Ok(Ended::EndOfItem);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16-bit stereo WAV of silence, `secs` long.
    fn wav(dir: &std::path::Path, name: &str, rate: u32, secs: u32) -> PathBuf {
        let frames = rate * secs;
        let data = frames * 4;
        let mut b: Vec<u8> = Vec::with_capacity(44 + data as usize);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        b.resize(44 + data as usize, 0);
        let p = dir.join(name);
        std::fs::write(&p, b).unwrap();
        p
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "tbase-spoken-engine-{tag}-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A stream that never reads its input, like a stalled PipeWire stream: the worker's
    /// writes block once the small pipe is full.
    fn stalled() -> StreamCommand {
        Arc::new(|_rate| {
            let mut c = Command::new("sleep");
            c.arg("60");
            c
        })
    }

    fn req(path: PathBuf, secs: u64) -> PlayRequest {
        PlayRequest {
            files: vec![PlayFile {
                path,
                start_ms: 0,
                duration_ms: secs * 1000,
            }],
            pos_ms: 0,
            speed: 1.0,
            gain: 0.0,
            chapter_ends: vec![],
        }
    }

    fn settle(sh: &Shared, workers: usize, streams: usize) -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(5) {
            if sh.workers.load(Ordering::SeqCst) == workers
                && sh.streams.load(Ordering::SeqCst) == streams
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn concurrent_plays_leave_exactly_one_worker_and_one_stream() {
        let d = tmpdir("conc");
        let a = wav(&d, "a.wav", 44100, 20);
        let b = wav(&d, "b.wav", 16000, 20);
        let e = Arc::new(Engine::with_command(stalled()));
        let mut hs = vec![];
        for i in 0..10 {
            let (e, p) = (e.clone(), if i % 2 == 0 { a.clone() } else { b.clone() });
            hs.push(std::thread::spawn(move || e.play(req(p, 20))));
        }
        for h in hs {
            h.join().unwrap();
        }
        assert!(
            settle(&e.sh, 1, 1),
            "workers {} streams {}",
            e.sh.workers.load(Ordering::SeqCst),
            e.sh.streams.load(Ordering::SeqCst)
        );
        assert!(e.is_running());
        let t0 = Instant::now();
        e.stop();
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "stop must not hang on a stalled stream"
        );
        assert!(settle(&e.sh, 0, 0));
        assert!(!e.is_running());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn plays_and_stops_racing_never_leak() {
        let d = tmpdir("race");
        let a = wav(&d, "a.wav", 22050, 20);
        let e = Arc::new(Engine::with_command(stalled()));
        let mut hs = vec![];
        for i in 0..24 {
            let (e, p) = (e.clone(), a.clone());
            hs.push(std::thread::spawn(move || {
                if i % 3 == 0 {
                    e.stop();
                } else {
                    e.play(req(p, 20));
                }
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        e.stop();
        assert!(settle(&e.sh, 0, 0));
        assert_eq!(*e.sh.ended.lock().unwrap(), Ended::Stopped);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_stopped_run_never_writes_the_next_runs_state() {
        let d = tmpdir("gen");
        let a = wav(&d, "a.wav", 8000, 20);
        let e = Engine::with_command(stalled());
        e.play(req(a.clone(), 20));
        let g1 = e.sh.generation();
        e.play(req(a, 20));
        let g2 = e.sh.generation();
        assert!(g2 > g1 && g1 > 0);
        assert!(settle(&e.sh, 1, 1));
        // The first run is gone; the state is the second run's.
        assert!(e.is_running());
        e.stop();
        assert_eq!(e.sh.generation(), 0);
        assert!(settle(&e.sh, 0, 0));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_short_item_ends_by_itself_and_reaps_its_stream() {
        let d = tmpdir("end");
        let a = wav(&d, "a.wav", 8000, 1);
        // A stream that reads everything at once.
        let e = Engine::with_command(Arc::new(|_r| {
            let mut c = Command::new("sh");
            c.args(["-c", "cat >/dev/null"]);
            c
        }));
        e.play(req(a, 1));
        assert!(settle(&e.sh, 0, 0));
        assert_eq!(*e.sh.ended.lock().unwrap(), Ended::EndOfItem);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn stop_with_nothing_playing_is_harmless() {
        let e = Engine::with_command(stalled());
        e.stop();
        e.stop();
        assert_eq!(*e.sh.ended.lock().unwrap(), Ended::Stopped);
    }
}

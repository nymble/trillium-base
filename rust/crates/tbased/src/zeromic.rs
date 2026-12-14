// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Brings the Trillium Zero 16 kHz PCM test stream into PipeWire as a capture
//! source named "Trillium Zero Mic", resampled to 48 kHz. Not auto-routed to the
//! DAC. The process callback only reads a pre-filled ring; serial I/O stays off
//! the audio thread and off CPU 3.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use tbase_core::pcm::{self, DEVICE_HZ};

/// JACK / PipeWire client name (appears as a source on the patch panel).
pub const CLIENT_NAME: &str = "Trillium Zero Mic";
/// Default device node (udev symlink).
pub const DEVICE: &str = "/dev/trillium-zero-pcm";
const RING: usize = 48_000; // 1 s at 48 kHz

/// Running capture into PipeWire.
pub struct Bridge {
    stop: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
    peak: Arc<AtomicU32>,
    reader: Option<JoinHandle<()>>,
    // Held so the JACK client stays active.
    _client: Option<jack::AsyncClient<(), Proc>>,
}

struct Proc {
    rx: rtrb::Consumer<f32>,
    dropped: Arc<AtomicU64>,
    peak: Arc<AtomicU32>,
    ports: Vec<jack::Port<jack::AudioOut>>,
    scratch: [f32; 2048],
}

impl jack::ProcessHandler for Proc {
    fn process(&mut self, _: &jack::Client, ps: &jack::ProcessScope) -> jack::Control {
        let n = ps.n_frames() as usize;
        let avail = self.rx.slots();
        if avail < n || n > self.scratch.len() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            for p in &mut self.ports {
                p.as_mut_slice(ps).fill(0.0);
            }
            return jack::Control::Continue;
        }
        let mut pk = 0.0f32;
        for s in self.scratch[..n].iter_mut() {
            let v = self.rx.pop().unwrap_or(0.0);
            *s = v;
            pk = pk.max(v.abs());
        }
        self.peak.fetch_max(pk.to_bits(), Ordering::Relaxed);
        for p in &mut self.ports {
            p.as_mut_slice(ps)[..n].copy_from_slice(&self.scratch[..n]);
        }
        jack::Control::Continue
    }
}

impl Bridge {
    /// Opens `device` (raw CDC ACM) and publishes stereo 48 kHz ports.
    pub fn start(device: &Path) -> Result<Bridge, String> {
        let path = device.to_path_buf();
        if !path.exists() {
            return Err(format!(
                "{} is not present (is the Zero plugged in?)",
                path.display()
            ));
        }
        let (client, _st) = jack::Client::new(CLIENT_NAME, jack::ClientOptions::NO_START_SERVER)
            .map_err(|e| format!("PipeWire client: {e:?}"))?;
        if client.sample_rate() != pcm::HOST_HZ {
            return Err(format!(
                "graph is {} Hz, expected {}",
                client.sample_rate(),
                pcm::HOST_HZ
            ));
        }
        let fl = client
            .register_port("capture_FL", jack::AudioOut::default())
            .map_err(|e| format!("{e:?}"))?;
        let fr = client
            .register_port("capture_FR", jack::AudioOut::default())
            .map_err(|e| format!("{e:?}"))?;
        let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(RING);
        let stop = Arc::new(AtomicBool::new(false));
        let dropped = Arc::new(AtomicU64::new(0));
        let peak = Arc::new(AtomicU32::new(0));
        let active = client
            .activate_async(
                (),
                Proc {
                    rx,
                    dropped: dropped.clone(),
                    peak: peak.clone(),
                    ports: vec![fl, fr],
                    scratch: [0.0; 2048],
                },
            )
            .map_err(|e| format!("activate: {e:?}"))?;
        let stop_r = stop.clone();
        let reader = std::thread::Builder::new()
            .name("zero-mic".into())
            .spawn(move || read_loop(path, &mut tx, &stop_r))
            .map_err(|e| e.to_string())?;
        Ok(Bridge {
            stop,
            dropped,
            peak,
            reader: Some(reader),
            _client: Some(active),
        })
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Linear peak since the last call (max of both published channels).
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Relaxed))
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.reader.take() {
            let _ = h.join();
        }
        if let Some(c) = self._client.take() {
            let _ = c.deactivate();
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop();
    }
}

/// How long one wait for serial data may take before the stop flag is checked
/// again. Bounds `Bridge::stop` (and so every caller holding the bridge lock).
const POLL_MS: i32 = 50;

/// Opens the CDC ACM node non-blocking. It stays non-blocking for its whole life:
/// a blocking `read` on an idle port never returns, and the Zero sends nothing on
/// this port once its microphone is off.
fn open_port(path: &Path) -> std::io::Result<std::fs::File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(path)
}

/// Waits up to `POLL_MS` for the port to become readable (or hang up).
fn wait_readable(file: &std::fs::File) -> bool {
    let mut pfd = libc::pollfd {
        fd: std::os::unix::io::AsRawFd::as_raw_fd(file),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd for the duration of the call.
    let n = unsafe { libc::poll(&mut pfd, 1, POLL_MS) };
    n > 0
}

fn read_loop(path: PathBuf, tx: &mut rtrb::Producer<f32>, stop: &AtomicBool) {
    let mut file = loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match open_port(&path) {
            Ok(f) => break f,
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    };
    let mut buf = [0u8; 1024];
    let mut parser = pcm::Parser::new();
    let mut prev = 0i16;
    while !stop.load(Ordering::Relaxed) {
        if !wait_readable(&file) {
            continue;
        }
        match file.read(&mut buf) {
            Ok(0) => std::thread::sleep(Duration::from_millis(5)),
            Ok(n) => {
                for frame in parser.push(&buf[..n]) {
                    if frame.sample_rate != 0 && frame.sample_rate != DEVICE_HZ {
                        continue;
                    }
                    let up = pcm::upsample_16k_to_48k(&frame.samples, &mut prev);
                    for s in up {
                        if tx.push(s).is_err() {
                            // Ring full: drop this sample; the process side counts underruns separately.
                            break;
                        }
                    }
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::Interrupted =>
            {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
                if let Ok(f) = open_port(&path) {
                    file = f;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::io::Write;
    use std::os::unix::io::FromRawFd;
    use std::time::Instant;

    /// A pseudo-terminal stands in for the CDC ACM node: reads on it block
    /// while nothing is written, like the Zero's PCM port with the mic off.
    fn pty() -> (std::fs::File, PathBuf) {
        let (mut master, mut slave) = (0, 0);
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: valid out-pointers; default termios and window size.
        let r = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                name.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert_eq!(r, 0, "openpty");
        // SAFETY: the slave is reopened by path below; this fd is not needed.
        unsafe { libc::close(slave) };
        // SAFETY: openpty wrote a NUL-terminated path.
        let path = unsafe { CStr::from_ptr(name.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: master is a fresh fd owned by the returned File.
        (
            unsafe { std::fs::File::from_raw_fd(master) },
            PathBuf::from(path),
        )
    }

    #[test]
    fn stop_returns_promptly_on_an_idle_port() {
        let (_master, path) = pty();
        let (mut tx, _rx) = rtrb::RingBuffer::<f32>::new(RING);
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let h = std::thread::spawn(move || read_loop(path, &mut tx, &s));
        std::thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        stop.store(true, Ordering::Relaxed);
        h.join().unwrap();
        assert!(
            t.elapsed() < Duration::from_millis(500),
            "stop took {:?}",
            t.elapsed()
        );
    }

    #[test]
    fn stop_returns_promptly_after_the_stream_goes_quiet() {
        // Mic on (frames arrive), then mic off (silence), then stop: repeated.
        for _ in 0..5 {
            let (mut master, path) = pty();
            // Bytes end in a newline so the pty's default line discipline passes them on.
            let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(RING);
            let stop = Arc::new(AtomicBool::new(false));
            let s = stop.clone();
            let h = std::thread::spawn(move || read_loop(path, &mut tx, &s));
            std::thread::sleep(Duration::from_millis(100));
            let _ = master.write_all(b"noise\n");
            std::thread::sleep(Duration::from_millis(150));
            let t = Instant::now();
            stop.store(true, Ordering::Relaxed);
            h.join().unwrap();
            assert!(
                t.elapsed() < Duration::from_millis(500),
                "stop took {:?}",
                t.elapsed()
            );
            drop(rx);
        }
    }
}

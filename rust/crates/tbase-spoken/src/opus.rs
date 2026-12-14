// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Ogg Opus decoding (`ogg` + `opus-rs`, both BSD-3-Clause, pure Rust). Output is
//! interleaved stereo f32 at 48 kHz (the Opus decode rate). Mono is copied to both channels.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use ogg::PacketReader;
use opus_rs::OpusDecoder;

/// Maximum Opus packet duration is 120 ms at 48 kHz = 5760 samples per channel.
const MAX_FRAME: usize = 5760;
const RATE: u32 = 48_000;

pub fn is_opus_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("opus"))
        .unwrap_or(false)
}

pub struct OpusFile {
    rdr: PacketReader<BufReader<File>>,
    dec: OpusDecoder,
    pub rate: u32,
    channels: usize,
    /// Samples already consumed at 48 kHz, including pre-skip (Opus granule units).
    cursor: u64,
    serial: u32,
    ready: bool,
    skip: u64,
    pcm: Vec<f32>,
}

impl OpusFile {
    pub fn open(path: &Path, start_secs: f64) -> Result<OpusFile, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut rdr = PacketReader::new(BufReader::new(file));
        let head = rdr
            .read_packet()
            .map_err(|e| format!("{}: {e}", path.display()))?
            .ok_or_else(|| format!("{}: empty file", path.display()))?;
        if !head.data.starts_with(b"OpusHead") || head.data.len() < 19 {
            return Err(format!("{}: not an Ogg Opus file", path.display()));
        }
        let version = head.data[8];
        if version != 0 && version != 1 {
            return Err(format!(
                "{}: unsupported OpusHead version {version}",
                path.display()
            ));
        }
        let channels = head.data[9] as usize;
        if channels == 0 || channels > 2 {
            return Err(format!(
                "{}: Opus channel count {channels} is not supported yet",
                path.display()
            ));
        }
        let pre_skip = u16::from_le_bytes([head.data[10], head.data[11]]) as u32;
        let serial = head.stream_serial();
        let tags = rdr
            .read_packet()
            .map_err(|e| format!("{}: {e}", path.display()))?
            .ok_or("truncated Opus comments")?;
        if !tags.data.starts_with(b"OpusTags") {
            return Err(format!("{}: missing OpusTags packet", path.display()));
        }
        let dec = OpusDecoder::new(RATE as i32, channels)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let start = if start_secs > 0.05 {
            (start_secs * RATE as f64).round().max(0.0) as u64
        } else {
            0
        };
        let mut f = OpusFile {
            rdr,
            dec,
            rate: RATE,
            channels,
            cursor: 0,
            serial,
            ready: true,
            skip: pre_skip as u64 + start,
            pcm: vec![0.0; MAX_FRAME * channels],
        };
        // Seek by granule when we can: the Opus granule is samples at 48 kHz, including pre-skip.
        if start > 0 {
            let goal = pre_skip as u64 + start;
            if f.rdr.seek_absgp(Some(serial), goal).is_ok() {
                // Granule of the landed page may be ahead of or behind `goal`; drop or accept.
                f.cursor = 0;
                f.skip = goal;
            }
        }
        Ok(f)
    }

    /// Decode the next packet and append stereo frames to `out`. `Ok(false)` at the end.
    pub fn next_into(&mut self, out: &mut Vec<f32>) -> Result<bool, String> {
        if !self.ready {
            return Ok(false);
        }
        loop {
            let pkt = match self.rdr.read_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.ready = false;
                    return Ok(false);
                }
                Err(e) => return Err(e.to_string()),
            };
            if pkt.stream_serial() != self.serial {
                continue;
            }
            if pkt.data.starts_with(b"OpusHead") || pkt.data.starts_with(b"OpusTags") {
                continue;
            }
            let n = self
                .dec
                .decode(&pkt.data, MAX_FRAME, &mut self.pcm)
                .map_err(|e| e.to_string())?;
            if n == 0 {
                continue;
            }
            let ch = self.channels;
            let mut frames = n;
            let mut off = 0usize;
            // Pre-skip and a start offset are a sample count at the start of the stream.
            if self.skip > 0 {
                let drop = (self.skip as usize).min(frames);
                off = drop;
                frames -= drop;
                self.skip -= drop as u64;
            }
            self.cursor += n as u64;
            if frames == 0 {
                continue;
            }
            out.reserve(frames * 2);
            for i in 0..frames {
                let l = self.pcm[(off + i) * ch];
                let r = if ch > 1 {
                    self.pcm[(off + i) * ch + 1]
                } else {
                    l
                };
                out.push(l);
                out.push(r);
            }
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_rs::{Application, OpusEncoder};

    #[test]
    fn roundtrip_speech_like_frame() {
        let mut enc = OpusEncoder::new(RATE as i32, 1, Application::Audio).expect("enc");
        let mut dec = OpusDecoder::new(RATE as i32, 1).expect("dec");
        // 20 ms of a 440 Hz tone at 48 kHz.
        let n = 960;
        let pcm: Vec<f32> = (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / RATE as f32).sin() * 0.5)
            .collect();
        let mut pkt = vec![0u8; 4000];
        let bytes = enc.encode(&pcm, n, &mut pkt).expect("encode");
        let mut out = vec![0.0f32; MAX_FRAME];
        let got = dec
            .decode(&pkt[..bytes], MAX_FRAME, &mut out)
            .expect("decode");
        assert!(got >= n / 2, "decoded {got} samples");
        let energy: f32 = out[..got].iter().map(|s| s * s).sum::<f32>() / got as f32;
        assert!(energy > 0.01, "decoded energy too low: {energy}");
    }
}

// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! File decoding to interleaved stereo f32 (Symphonia, MPL-2.0, pure Rust), with an accurate
//! start offset. Mono is copied to both channels; more than two channels keep the first two.

use std::fs::File;
use std::path::Path;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

pub struct Decoder {
    format: Box<dyn FormatReader>,
    dec: Box<dyn AudioDecoder>,
    track_id: u32,
    pub rate: u32,
    tb: Option<TimeBase>,
    /// Drop decoded audio before this time (seconds), after a seek.
    skip_until: f64,
    scratch: Vec<f32>,
}

impl Decoder {
    pub fn open(path: &Path, start_secs: f64) -> Result<Decoder, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let track = format.default_track(TrackType::Audio).ok_or("no audio track")?;
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("no audio codec parameters")?.clone();
        let track_id = track.id;
        let tb = track.time_base;
        let rate = params.sample_rate.unwrap_or(44100);
        let dec = symphonia::default::get_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut d = Decoder { format, dec, track_id, rate, tb, skip_until: 0.0, scratch: Vec::new() };
        if start_secs > 0.05 {
            d.seek(start_secs)?;
        }
        Ok(d)
    }

    fn seek(&mut self, secs: f64) -> Result<(), String> {
        let time = Time::try_from_secs_f64(secs).ok_or("bad seek time")?;
        match self.format.seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.track_id) }) {
            Ok(_) => {
                self.dec.reset();
                self.skip_until = secs;
                Ok(())
            }
            Err(e) => Err(format!("seek: {e}")),
        }
    }

    /// Decode the next packet and append its frames (stereo) to `out`. `Ok(false)` at the end.
    pub fn next_into(&mut self, out: &mut Vec<f32>) -> Result<bool, String> {
        loop {
            let pkt = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(false),
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(Error::ResetRequired) => return Ok(false),
                Err(e) => return Err(e.to_string()),
            };
            if pkt.track_id != self.track_id {
                continue;
            }
            let pkt_secs = self.tb.and_then(|tb| tb.calc_time(pkt.pts)).map(|t| t.as_secs_f64());
            let buf = match self.dec.decode(&pkt) {
                Ok(b) => b,
                Err(Error::DecodeError(_)) => continue,
                Err(Error::ResetRequired) => {
                    self.dec.reset();
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            };
            let ch = buf.spec().channels().count().max(1);
            let rate = buf.spec().rate();
            if rate > 0 {
                self.rate = rate;
            }
            self.scratch.resize(buf.samples_interleaved(), 0.0);
            buf.copy_to_slice_interleaved(&mut self.scratch);
            let frames = self.scratch.len() / ch;
            let mut skip = 0usize;
            if self.skip_until > 0.0 {
                if let Some(t) = pkt_secs {
                    let end = t + frames as f64 / self.rate as f64;
                    if end <= self.skip_until {
                        continue;
                    }
                    skip = (((self.skip_until - t) * self.rate as f64).round().max(0.0) as usize).min(frames);
                }
                self.skip_until = 0.0;
            }
            out.reserve((frames - skip) * 2);
            for f in skip..frames {
                let l = self.scratch[f * ch];
                let r = if ch > 1 { self.scratch[f * ch + 1] } else { l };
                out.push(l);
                out.push(r);
            }
            return Ok(true);
        }
    }
}

// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! File decoding to interleaved stereo f32, with an accurate start offset. Mono is copied to
//! both channels; more than two channels keep the first two. Most formats go through Symphonia
//! (MPL-2.0). Ogg Opus (`.opus`) goes through `crate::opus` (`ogg` + `opus-rs`, BSD-3-Clause).

use std::fs::File;
use std::path::Path;

use crate::opus::{self, OpusFile};

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

enum Inner {
    Symphonia {
        format: Box<dyn FormatReader>,
        dec: Box<dyn AudioDecoder>,
        track_id: u32,
        tb: Option<TimeBase>,
        skip_until: f64,
        scratch: Vec<f32>,
    },
    Opus(Box<OpusFile>),
}

pub struct Decoder {
    inner: Inner,
    pub rate: u32,
}

impl Decoder {
    pub fn open(path: &Path, start_secs: f64) -> Result<Decoder, String> {
        if opus::is_opus_path(path) {
            return Self::open_opus(path, start_secs);
        }
        match Self::open_symphonia(path, start_secs) {
            Ok(d) => Ok(d),
            Err(e)
                if path.extension().and_then(|x| x.to_str()).is_some_and(|x| {
                    x.eq_ignore_ascii_case("ogg") || x.eq_ignore_ascii_case("oga")
                }) =>
            {
                Self::open_opus(path, start_secs).or(Err(e))
            }
            Err(e) => Err(e),
        }
    }

    fn open_opus(path: &Path, start_secs: f64) -> Result<Decoder, String> {
        let f = OpusFile::open(path, start_secs)?;
        Ok(Decoder {
            rate: f.rate,
            inner: Inner::Opus(Box::new(f)),
        })
    }

    fn open_symphonia(path: &Path, start_secs: f64) -> Result<Decoder, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or("no audio track")?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or("no audio codec parameters")?
            .clone();
        let track_id = track.id;
        let tb = track.time_base;
        let rate = params.sample_rate.unwrap_or(44100);
        let dec = symphonia::default::get_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut d = Decoder {
            rate,
            inner: Inner::Symphonia {
                format,
                dec,
                track_id,
                tb,
                skip_until: 0.0,
                scratch: Vec::new(),
            },
        };
        if start_secs > 0.05 {
            d.seek_symphonia(start_secs)?;
        }
        Ok(d)
    }

    fn seek_symphonia(&mut self, secs: f64) -> Result<(), String> {
        let Inner::Symphonia {
            format,
            dec,
            track_id,
            skip_until,
            ..
        } = &mut self.inner
        else {
            return Ok(());
        };
        let time = Time::try_from_secs_f64(secs).ok_or("bad seek time")?;
        match format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: Some(*track_id),
            },
        ) {
            Ok(_) => {
                dec.reset();
                *skip_until = secs;
                Ok(())
            }
            Err(e) => Err(format!("seek: {e}")),
        }
    }

    /// Decode the next packet and append its frames (stereo) to `out`. `Ok(false)` at the end.
    pub fn next_into(&mut self, out: &mut Vec<f32>) -> Result<bool, String> {
        match &mut self.inner {
            Inner::Opus(f) => {
                let r = f.next_into(out)?;
                self.rate = f.rate;
                Ok(r)
            }
            Inner::Symphonia {
                format,
                dec,
                track_id,
                tb,
                skip_until,
                scratch,
            } => next_symphonia(
                format,
                dec,
                *track_id,
                *tb,
                skip_until,
                scratch,
                &mut self.rate,
                out,
            ),
        }
    }
}

fn next_symphonia(
    format: &mut Box<dyn FormatReader>,
    dec: &mut Box<dyn AudioDecoder>,
    track_id: u32,
    tb: Option<TimeBase>,
    skip_until: &mut f64,
    scratch: &mut Vec<f32>,
    rate_out: &mut u32,
    out: &mut Vec<f32>,
) -> Result<bool, String> {
    loop {
        let pkt = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => return Ok(false),
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(false)
            }
            Err(Error::ResetRequired) => return Ok(false),
            Err(e) => return Err(e.to_string()),
        };
        if pkt.track_id != track_id {
            continue;
        }
        let pkt_secs = tb
            .and_then(|tb| tb.calc_time(pkt.pts))
            .map(|t| t.as_secs_f64());
        let buf = match dec.decode(&pkt) {
            Ok(b) => b,
            Err(Error::DecodeError(_)) => continue,
            Err(Error::ResetRequired) => {
                dec.reset();
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let ch = buf.spec().channels().count().max(1);
        let rate = buf.spec().rate();
        if rate > 0 {
            *rate_out = rate;
        }
        scratch.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut *scratch);
        let frames = scratch.len() / ch;
        let mut skip = 0usize;
        if *skip_until > 0.0 {
            if let Some(t) = pkt_secs {
                let end = t + frames as f64 / *rate_out as f64;
                if end <= *skip_until {
                    continue;
                }
                skip =
                    (((*skip_until - t) * *rate_out as f64).round().max(0.0) as usize).min(frames);
            }
            *skip_until = 0.0;
        }
        out.reserve((frames - skip) * 2);
        for f in skip..frames {
            let l = scratch[f * ch];
            let r = if ch > 1 { scratch[f * ch + 1] } else { l };
            out.push(l);
            out.push(r);
        }
        return Ok(true);
    }
}

// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Pitch-preserving time-stretch for speech: WSOLA (waveform-similarity overlap-add).
//!
//! Written for this project (no third-party DSP code). Stereo interleaved f32 in and out.
//! A 30 ms Hann frame, 50 % overlap on the output side, and a +-10 ms search for the input
//! frame that best continues the previous one (normalized cross-correlation of the mono mix).
//! Speech at 0.5x to 3x keeps its pitch; music works but smears transients, as any WSOLA does.
//! A higher-quality backend (e.g. a Sonic or Signalsmith port) can replace it behind the same
//! three calls: `push`, `pull_into`, `flush`.

pub struct Wsola {
    n: usize,
    ha: usize,
    delta: usize,
    win: Vec<f32>,
    speed: f64,
    /// Interleaved stereo input not yet released.
    inbuf: Vec<f32>,
    /// Absolute input frame index of `inbuf[0]`.
    in_base: i64,
    /// Total input frames pushed (absolute end of `inbuf`).
    in_end: i64,
    /// Nominal (absolute) input position of the next analysis frame.
    ana: f64,
    prev: Option<i64>,
    ola: Vec<f32>,
}

impl Wsola {
    pub fn new(rate: u32, speed: f64) -> Wsola {
        let mut n = ((rate as f64) * 0.030).round() as usize;
        n = n.max(64) & !1;
        let ha = n / 2;
        let delta = (((rate as f64) * 0.010).round() as usize).max(16);
        let win = (0..n)
            .map(|j| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * j as f64 / n as f64).cos()) as f32)
            .collect();
        Wsola {
            n,
            ha,
            delta,
            win,
            speed: speed.clamp(0.25, 4.0),
            inbuf: Vec::new(),
            in_base: 0,
            in_end: 0,
            ana: 0.0,
            prev: None,
            ola: vec![0.0; n * 2],
        }
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Input frames (relative to the first frame pushed) that the output so far stands for.
    pub fn source_frames(&self) -> f64 {
        self.ana.max(0.0)
    }

    pub fn push(&mut self, stereo: &[f32]) {
        self.inbuf.extend_from_slice(stereo);
        self.in_end += (stereo.len() / 2) as i64;
    }

    fn frame(&self, abs: i64, j: usize, c: usize) -> f32 {
        let i = abs + j as i64 - self.in_base;
        if i < 0 || i >= (self.inbuf.len() / 2) as i64 {
            0.0
        } else {
            self.inbuf[i as usize * 2 + c]
        }
    }

    fn mono(&self, abs: i64, j: usize) -> f32 {
        self.frame(abs, j, 0) + self.frame(abs, j, 1)
    }

    /// Best start in [p - delta, p + delta] to continue the previous frame.
    fn search(&self, p: i64) -> i64 {
        let Some(prev) = self.prev else { return p };
        let natural = prev + self.ha as i64;
        let lo = (p - self.delta as i64).max(self.in_base);
        let hi = p + self.delta as i64;
        let step_j = 4;
        let mut best = p.max(lo);
        let mut best_score = f32::MIN;
        let mut c = lo;
        while c <= hi {
            let mut xy = 0.0f32;
            let mut yy = 1e-9f32;
            let mut j = 0;
            while j < self.n {
                let y = self.mono(c, j);
                xy += self.mono(natural, j) * y;
                yy += y * y;
                j += step_j;
            }
            let score = xy / yy.sqrt();
            if score > best_score {
                best_score = score;
                best = c;
            }
            c += 2;
        }
        best
    }

    /// Run as many output hops as the buffered input allows; appends stereo frames to `out`.
    pub fn pull_into(&mut self, out: &mut Vec<f32>) {
        loop {
            let p = self.ana.round() as i64;
            let need = (p + self.delta as i64 + self.n as i64).max(
                self.prev
                    .map(|q| q + self.ha as i64 + self.n as i64)
                    .unwrap_or(0),
            );
            if need > self.in_end {
                break;
            }
            let s = self.search(p);
            for j in 0..self.n {
                let w = self.win[j];
                self.ola[j * 2] += w * self.frame(s, j, 0);
                self.ola[j * 2 + 1] += w * self.frame(s, j, 1);
            }
            out.extend_from_slice(&self.ola[..self.ha * 2]);
            self.ola.copy_within(self.ha * 2.., 0);
            let len = self.ola.len();
            self.ola[len - self.ha * 2..]
                .iter_mut()
                .for_each(|x| *x = 0.0);
            self.prev = Some(s);
            self.ana += self.ha as f64 * self.speed;
            // Release input no later frame can reach.
            let keep_from = ((self.ana.floor() as i64) - self.delta as i64).min(s + self.ha as i64)
                - self.in_base;
            if keep_from > 4096 {
                self.inbuf.drain(..keep_from as usize * 2);
                self.in_base += keep_from;
            }
        }
    }

    /// End of input: pad with silence so the tail comes out.
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        let pad = vec![0.0f32; (self.n + self.delta * 2 + self.ha) * 2];
        let end = self.in_end as f64;
        self.push(&pad);
        while self.ana < end {
            let before = out.len();
            self.pull_into(out);
            if out.len() == before {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, secs: f64, hz: f64) -> Vec<f32> {
        let n = (rate as f64 * secs) as usize;
        let mut v = Vec::with_capacity(n * 2);
        for i in 0..n {
            let x = (2.0 * std::f64::consts::PI * hz * i as f64 / rate as f64).sin() as f32 * 0.5;
            v.push(x);
            v.push(x);
        }
        v
    }

    fn zero_crossings(v: &[f32]) -> usize {
        v.chunks(2)
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|w| (w[0][0] >= 0.0) != (w[1][0] >= 0.0))
            .count()
    }

    #[test]
    fn length_follows_speed_and_pitch_stays() {
        for &speed in &[0.5, 1.5, 2.0, 3.0] {
            let rate = 22050;
            let input = tone(rate, 4.0, 220.0);
            let mut w = Wsola::new(rate, speed);
            let mut out = vec![];
            for c in input.chunks(2048) {
                w.push(c);
                w.pull_into(&mut out);
            }
            w.flush(&mut out);
            let want = input.len() as f64 / speed;
            let got = out.len() as f64;
            assert!(
                (got - want).abs() / want < 0.05,
                "speed {speed}: {got} vs {want}"
            );
            // Pitch: zero crossings per second stay at about 2 x 220.
            let mid = &out[out.len() / 4..out.len() * 3 / 4];
            let zc = zero_crossings(mid) as f64 / (mid.len() as f64 / 2.0 / rate as f64);
            assert!((zc - 440.0).abs() < 25.0, "speed {speed}: {zc} crossings/s");
            assert!(w.source_frames() > (input.len() / 2) as f64 * 0.95);
        }
    }
}

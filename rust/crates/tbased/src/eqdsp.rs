// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Maths for the Output chain and for measurement. Nothing here runs on an audio thread.
//!
//! - Biquad coefficients, the same formulas PipeWire's `filter-chain` builtins use (the
//!   Audio EQ Cookbook with a Q for the shelves too; see `spa/plugins/audioconvert/biquad.c`),
//!   so the curve the console draws is the curve the audio gets. The coefficients are what
//!   tbased hands to PipeWire (`bq_raw`), so any band type can change live.
//! - A radix-2 FFT, an exponential sweep with its inverse filter, and deconvolution of a
//!   recording into an impulse response (Farina's method) for the UMIK-1 measurement flow.
//! - Smoothing and resampling of a magnitude response onto a log-frequency grid.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

pub const RATE: f64 = 48000.0;
/// Coefficient limits of PipeWire's bq_raw controls (-10..10).
pub const COEF_LIMIT: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BandType {
    /// Peaking (bell) filter.
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    Notch,
    AllPass,
}

impl BandType {
    /// Whether the band's gain means anything (peak and shelves).
    pub fn has_gain(self) -> bool {
        matches!(
            self,
            BandType::Peak | BandType::LowShelf | BandType::HighShelf
        )
    }
}

/// Normalised biquad (a0 = 1): y = b0 x + b1 x1 + b2 x2 - a1 y1 - a2 y2.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Coef {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

pub const IDENTITY: Coef = Coef {
    b0: 1.0,
    b1: 0.0,
    b2: 0.0,
    a1: 0.0,
    a2: 0.0,
};

fn norm(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Coef {
    let i = 1.0 / a0;
    Coef {
        b0: b0 * i,
        b1: b1 * i,
        b2: b2 * i,
        a1: a1 * i,
        a2: a2 * i,
    }
}

/// Coefficients for one band at `rate`. `freq` in Hz, `q` > 0, `gain_db` used by peak and shelves.
pub fn coef(t: BandType, freq: f64, q: f64, gain_db: f64, rate: f64) -> Coef {
    let f = (freq / (rate / 2.0)).clamp(0.0, 1.0);
    let q = if q > 0.0 {
        q
    } else {
        std::f64::consts::FRAC_1_SQRT_2
    };
    if f <= 0.0 || f >= 1.0 {
        return IDENTITY;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w0 = PI * f;
    let alpha = w0.sin() / (2.0 * q);
    let k = w0.cos();
    match t {
        BandType::LowPass => norm(
            (1.0 - k) / 2.0,
            1.0 - k,
            (1.0 - k) / 2.0,
            1.0 + alpha,
            -2.0 * k,
            1.0 - alpha,
        ),
        BandType::HighPass => norm(
            (1.0 + k) / 2.0,
            -(1.0 + k),
            (1.0 + k) / 2.0,
            1.0 + alpha,
            -2.0 * k,
            1.0 - alpha,
        ),
        BandType::Peak => norm(
            1.0 + alpha * a,
            -2.0 * k,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * k,
            1.0 - alpha / a,
        ),
        BandType::Notch => norm(1.0, -2.0 * k, 1.0, 1.0 + alpha, -2.0 * k, 1.0 - alpha),
        BandType::AllPass => norm(
            1.0 - alpha,
            -2.0 * k,
            1.0 + alpha,
            1.0 + alpha,
            -2.0 * k,
            1.0 - alpha,
        ),
        BandType::LowShelf => {
            let k2 = 2.0 * a.sqrt() * alpha;
            let (ap, am) = (a + 1.0, a - 1.0);
            norm(
                a * (ap - am * k + k2),
                2.0 * a * (am - ap * k),
                a * (ap - am * k - k2),
                ap + am * k + k2,
                -2.0 * (am + ap * k),
                ap + am * k - k2,
            )
        }
        BandType::HighShelf => {
            let k2 = 2.0 * a.sqrt() * alpha;
            let (ap, am) = (a + 1.0, a - 1.0);
            norm(
                a * (ap + am * k + k2),
                -2.0 * a * (am + ap * k),
                a * (ap + am * k - k2),
                ap - am * k + k2,
                2.0 * (am - ap * k),
                ap - am * k - k2,
            )
        }
    }
}

impl Coef {
    /// Whether the filter is stable (poles inside the unit circle) and within bq_raw's limits.
    pub fn usable(&self) -> bool {
        let all = [self.b0, self.b1, self.b2, self.a1, self.a2];
        all.iter().all(|x| x.is_finite() && x.abs() <= COEF_LIMIT)
            && self.a2.abs() < 1.0
            && self.a1.abs() < 1.0 + self.a2
    }

    /// |H(e^jw)| in dB at `freq`.
    pub fn db(&self, freq: f64, rate: f64) -> f64 {
        let w = 2.0 * PI * freq / rate;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        let n = nr * nr + ni * ni;
        let d = dr * dr + di * di;
        10.0 * (n / d.max(1e-300)).max(1e-300).log10()
    }
}

/// n log-spaced frequencies from lo to hi (inclusive).
pub fn log_grid(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| lo * (hi / lo).powf(i as f64 / (n - 1) as f64))
        .collect()
}

/// Sum of the responses of a set of filters, in dB, on a grid.
pub fn sum_db(filters: &[Coef], grid: &[f64], rate: f64) -> Vec<f64> {
    grid.iter()
        .map(|f| filters.iter().map(|c| c.db(*f, rate)).sum())
        .collect()
}

// ------------------------------------------------------------------------- FFT

#[derive(Clone, Copy, Debug, Default)]
pub struct Cx {
    pub re: f64,
    pub im: f64,
}

impl Cx {
    fn mul(self, o: Cx) -> Cx {
        Cx {
            re: self.re * o.re - self.im * o.im,
            im: self.re * o.im + self.im * o.re,
        }
    }
}

/// In-place radix-2 FFT; `inverse` scales by 1/n. Length must be a power of two.
pub fn fft(x: &mut [Cx], inverse: bool) {
    let n = x.len();
    assert!(n.is_power_of_two());
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            x.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = 2.0 * PI / len as f64 * if inverse { 1.0 } else { -1.0 };
        let wl = Cx {
            re: ang.cos(),
            im: ang.sin(),
        };
        for start in (0..n).step_by(len) {
            let mut w = Cx { re: 1.0, im: 0.0 };
            for k in 0..len / 2 {
                let u = x[start + k];
                let v = x[start + k + len / 2].mul(w);
                x[start + k] = Cx {
                    re: u.re + v.re,
                    im: u.im + v.im,
                };
                x[start + k + len / 2] = Cx {
                    re: u.re - v.re,
                    im: u.im - v.im,
                };
                w = w.mul(wl);
            }
        }
        len <<= 1;
    }
    if inverse {
        let s = 1.0 / n as f64;
        for v in x.iter_mut() {
            v.re *= s;
            v.im *= s;
        }
    }
}

// ------------------------------------------------------------------------- sweep

/// Parameters of the measurement sweep: exponential, `f1` to `f2` over `secs`, at `rate`.
#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    pub f1: f64,
    pub f2: f64,
    pub secs: f64,
    pub rate: f64,
}

impl Sweep {
    pub fn standard() -> Sweep {
        Sweep {
            f1: 20.0,
            f2: 20000.0,
            secs: 8.0,
            rate: RATE,
        }
    }
    pub fn len(&self) -> usize {
        (self.secs * self.rate).round() as usize
    }
    /// The sweep at unit amplitude, with a 20 ms raised-cosine fade at each end.
    pub fn signal(&self) -> Vec<f64> {
        let n = self.len();
        let l = (self.f2 / self.f1).ln();
        let fade = (0.02 * self.rate) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / self.rate;
                let ph = 2.0 * PI * self.f1 * self.secs / l * ((t / self.secs * l).exp() - 1.0);
                let mut s = ph.sin();
                if i < fade {
                    s *= 0.5 - 0.5 * (PI * i as f64 / fade as f64).cos();
                }
                if i + fade > n {
                    s *= 0.5 - 0.5 * (PI * (n - i) as f64 / fade as f64).cos();
                }
                s
            })
            .collect()
    }
    /// The inverse filter: the sweep reversed with a -6 dB/octave envelope, scaled so that
    /// the deconvolved impulse response of an ideal path has unit gain at its peak.
    pub fn inverse(&self) -> Vec<f64> {
        let l = (self.f2 / self.f1).ln();
        let s = self.signal();
        let n = s.len();
        let mut inv: Vec<f64> = (0..n)
            .map(|i| {
                // Highest frequencies come first in the reversed sweep and carry the most
                // amplitude; the envelope falls 6 dB per octave as the reversed time runs on.
                let t = i as f64 / self.rate;
                s[n - 1 - i] * (-t / self.secs * l).exp()
            })
            .collect();
        // Normalise: the sweep convolved with its inverse should peak at 1 for a pure delay.
        let m = self.len() * 2;
        let size = m.next_power_of_two();
        let mut a = vec![Cx::default(); size];
        let mut b = vec![Cx::default(); size];
        for i in 0..n {
            a[i].re = s[i];
            b[i].re = inv[i];
        }
        fft(&mut a, false);
        fft(&mut b, false);
        for i in 0..size {
            a[i] = a[i].mul(b[i]);
        }
        fft(&mut a, true);
        let peak = a.iter().map(|c| c.re.abs()).fold(0.0, f64::max);
        if peak > 0.0 {
            for v in inv.iter_mut() {
                *v /= peak;
            }
        }
        inv
    }
}

/// Impulse response of the path `sweep -> room -> recording` by deconvolution. The returned
/// vector starts at the recording's sample 0 aligned so that index `sweep.len() - 1` is the
/// arrival of the direct sound with zero delay.
pub fn deconvolve(rec: &[f64], sweep: &Sweep) -> Vec<f64> {
    let inv = sweep.inverse();
    let size = (rec.len() + inv.len()).next_power_of_two();
    let mut a = vec![Cx::default(); size];
    let mut b = vec![Cx::default(); size];
    for (i, v) in rec.iter().enumerate() {
        a[i].re = *v;
    }
    for (i, v) in inv.iter().enumerate() {
        b[i].re = *v;
    }
    fft(&mut a, false);
    fft(&mut b, false);
    for i in 0..size {
        a[i] = a[i].mul(b[i]);
    }
    fft(&mut a, true);
    a.into_iter()
        .take(rec.len() + inv.len() - 1)
        .map(|c| c.re)
        .collect()
}

/// A magnitude response from an impulse response: the main arrival's position, then a window
/// from `pre_s` before it to `len_s` after it with a half-Hann tail over the last quarter.
/// Returns (frequencies, dB) for the positive half of the spectrum.
pub struct Spectrum {
    pub freq: Vec<f64>,
    pub db: Vec<f64>,
    #[allow(dead_code)]
    pub peak_index: usize,
    /// Peak of the IR relative to the median absolute value of the IR outside the window, in dB.
    pub snr_db: f64,
}

pub fn spectrum(
    ir: &[f64],
    search_from: usize,
    rate: f64,
    pre_s: f64,
    len_s: f64,
) -> Option<Spectrum> {
    if ir.len() < search_from + 64 {
        return None;
    }
    let (pk, _) = ir[search_from..]
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().partial_cmp(&b.1.abs()).unwrap())?;
    let pk = pk + search_from;
    let pre = (pre_s * rate) as usize;
    let n = (len_s * rate) as usize;
    let start = pk.saturating_sub(pre);
    let end = (pk + n).min(ir.len());
    if end <= start + 32 {
        return None;
    }
    let seg = &ir[start..end];
    let taper = seg.len() / 4;
    let size = seg.len().next_power_of_two().max(4096) * 2;
    let mut x = vec![Cx::default(); size];
    for (i, v) in seg.iter().enumerate() {
        let w = if i + taper > seg.len() {
            0.5 + 0.5 * (PI * (i + taper - seg.len()) as f64 / taper as f64).cos()
        } else {
            1.0
        };
        x[i].re = v * w;
    }
    fft(&mut x, false);
    let freq: Vec<f64> = (0..size / 2)
        .map(|i| i as f64 * rate / size as f64)
        .collect();
    let db: Vec<f64> = x
        .iter()
        .take(size / 2)
        .map(|c| 10.0 * (c.re * c.re + c.im * c.im).max(1e-30).log10())
        .collect();
    // Noise estimate: the median |IR| in the part before the window (or after it).
    let mut noise: Vec<f64> = if start > 2000 {
        ir[..start - 1000].iter().map(|v| v.abs()).collect()
    } else {
        ir[end..].iter().map(|v| v.abs()).collect()
    };
    let snr = if noise.is_empty() {
        0.0
    } else {
        noise.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = noise[noise.len() / 2].max(1e-12);
        20.0 * (ir[pk].abs() / med).log10()
    };
    Some(Spectrum {
        freq,
        db,
        peak_index: pk,
        snr_db: snr,
    })
}

/// Linear interpolation of a (freq, dB) table, flat beyond its ends. `table` is sorted by freq.
pub fn interp(table: &[(f64, f64)], f: f64) -> f64 {
    if table.is_empty() {
        return 0.0;
    }
    if f <= table[0].0 {
        return table[0].1;
    }
    if f >= table[table.len() - 1].0 {
        return table[table.len() - 1].1;
    }
    let i = table.partition_point(|p| p.0 <= f);
    let (a, b) = (table[i - 1], table[i]);
    let t = (f.ln() - a.0.ln()) / (b.0.ln() - a.0.ln());
    a.1 + (b.1 - a.1) * t
}

/// Resample a magnitude response (dB, linear frequency axis) onto `grid`, averaging power in
/// a 1/`oct_frac`-octave band around each point (fractional-octave smoothing).
pub fn smooth_to_grid(freq: &[f64], db: &[f64], grid: &[f64], oct_frac: f64) -> Vec<f64> {
    let half = 2f64.powf(0.5 / oct_frac);
    grid.iter()
        .map(|g| {
            let lo = g / half;
            let hi = g * half;
            let i0 = freq.partition_point(|f| *f < lo);
            let i1 = freq
                .partition_point(|f| *f <= hi)
                .max(i0 + 1)
                .min(freq.len());
            let i0 = i0.min(i1 - 1);
            let p: f64 =
                db[i0..i1].iter().map(|d| 10f64.powf(d / 10.0)).sum::<f64>() / (i1 - i0) as f64;
            10.0 * p.max(1e-30).log10()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_gain_is_identity_for_peak_and_shelves() {
        for t in [BandType::Peak, BandType::LowShelf, BandType::HighShelf] {
            let c = coef(t, 1000.0, 1.0, 0.0, RATE);
            for f in [20.0, 100.0, 1000.0, 10000.0] {
                assert!(c.db(f, RATE).abs() < 1e-9, "{t:?} at {f}");
            }
        }
    }

    #[test]
    fn peak_has_its_gain_at_the_centre() {
        let c = coef(BandType::Peak, 1000.0, 2.0, -6.0, RATE);
        assert!((c.db(1000.0, RATE) + 6.0).abs() < 1e-6);
        assert!(c.db(30.0, RATE).abs() < 0.05);
        assert!(c.usable());
    }

    #[test]
    fn shelves_reach_their_gain() {
        let lo = coef(BandType::LowShelf, 200.0, 0.707, 6.0, RATE);
        assert!((lo.db(20.0, RATE) - 6.0).abs() < 0.1);
        assert!(lo.db(10000.0, RATE).abs() < 0.1);
        let hi = coef(BandType::HighShelf, 4000.0, 0.707, -4.0, RATE);
        assert!((hi.db(20000.0, RATE) + 4.0).abs() < 0.3);
        assert!(hi.db(100.0, RATE).abs() < 0.1);
    }

    #[test]
    fn pass_filters_are_minus_three_db_at_the_corner() {
        let hp = coef(
            BandType::HighPass,
            80.0,
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
            RATE,
        );
        assert!((hp.db(80.0, RATE) + 3.0103).abs() < 0.01);
        assert!(hp.db(8.0, RATE) < -35.0);
        let lp = coef(
            BandType::LowPass,
            5000.0,
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
            RATE,
        );
        assert!((lp.db(5000.0, RATE) + 3.0103).abs() < 0.01);
        assert!(lp.db(20000.0, RATE) < -20.0);
    }

    #[test]
    fn notch_and_allpass() {
        let n = coef(BandType::Notch, 1000.0, 5.0, 0.0, RATE);
        assert!(n.db(1000.0, RATE) < -60.0);
        let ap = coef(BandType::AllPass, 1000.0, 1.0, 0.0, RATE);
        for f in [50.0, 1000.0, 15000.0] {
            assert!(ap.db(f, RATE).abs() < 1e-6);
        }
    }

    #[test]
    fn edge_frequencies_are_identity_like_pipewire() {
        assert_eq!(coef(BandType::HighPass, 0.0, 1.0, 0.0, RATE), IDENTITY);
        assert_eq!(coef(BandType::LowPass, 24000.0, 1.0, 0.0, RATE), IDENTITY);
    }

    #[test]
    fn fft_round_trip() {
        let mut x: Vec<Cx> = (0..1024)
            .map(|i| Cx {
                re: (i as f64 * 0.37).sin(),
                im: 0.0,
            })
            .collect();
        let orig: Vec<f64> = x.iter().map(|c| c.re).collect();
        fft(&mut x, false);
        fft(&mut x, true);
        for (a, b) in x.iter().zip(orig) {
            assert!((a.re - b).abs() < 1e-9 && a.im.abs() < 1e-9);
        }
    }

    /// Run a signal through a biquad cascade (direct form I, f64).
    fn run(filters: &[Coef], x: &[f64]) -> Vec<f64> {
        let mut y = x.to_vec();
        for c in filters {
            let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
            for v in y.iter_mut() {
                let xi = *v;
                let o = c.b0 * xi + c.b1 * x1 + c.b2 * x2 - c.a1 * y1 - c.a2 * y2;
                x2 = x1;
                x1 = xi;
                y2 = y1;
                y1 = o;
                *v = o;
            }
        }
        y
    }

    #[test]
    fn sweep_deconvolution_recovers_a_known_response() {
        let sw = Sweep {
            f1: 20.0,
            f2: 20000.0,
            secs: 4.0,
            rate: RATE,
        };
        let sig = sw.signal();
        // "Room": a 5 ms delay (240 samples), a +6 dB bell at 200 Hz and a -4 dB bell at 3 kHz.
        let f = [
            coef(BandType::Peak, 200.0, 1.5, 6.0, RATE),
            coef(BandType::Peak, 3000.0, 2.0, -4.0, RATE),
        ];
        let mut x = vec![0.0; 240];
        x.extend(sig.iter());
        x.extend(vec![0.0; 24000]);
        let rec = run(&f, &x);
        let ir = deconvolve(&rec, &sw);
        let sp = spectrum(&ir, sw.len() / 2, RATE, 0.002, 0.5).expect("spectrum");
        assert!(
            (sp.peak_index as i64 - (sw.len() as i64 - 1 + 240)).abs() <= 3,
            "peak at {}",
            sp.peak_index
        );
        let grid = log_grid(50.0, 15000.0, 60);
        let got = smooth_to_grid(&sp.freq, &sp.db, &grid, 12.0);
        let want = sum_db(&f, &grid, RATE);
        // Level offset is arbitrary (the deconvolution scale), so compare shapes.
        let mut d: Vec<f64> = got.iter().zip(&want).map(|(g, w)| g - w).collect();
        d.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let off = d[d.len() / 2];
        for ((g, w), fr) in got.iter().zip(&want).zip(&grid) {
            assert!(
                (g - off - w).abs() < 0.6,
                "at {fr:.0} Hz: got {:.2} want {:.2}",
                g - off,
                w
            );
        }
    }

    #[test]
    fn interp_is_flat_beyond_the_ends() {
        let t = [(100.0, 1.0), (1000.0, 3.0)];
        assert_eq!(interp(&t, 10.0), 1.0);
        assert_eq!(interp(&t, 5000.0), 3.0);
        assert!((interp(&t, 316.2278) - 2.0).abs() < 0.01);
    }
}

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Splitting a signal into low/mid/high frequency bands.
//!
//! Uses the same filters as the colored waveform preview (RGB) of Rekordbox:
//! 4th order crossovers at 200 Hz and 2 kHz, each built from two cascaded
//! 2nd order Butterworth filters.
//!
//! The parameters are not documented officially. They have been determined
//! by reverse engineering, see also:
//! <https://github.com/chrisle/rbxport/blob/71f9ba908bc410dd978dc2e21b53565d0411800e/crates/rbl-analysis/docs/algorithms/rekordbox-waveforms.md>

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

const LOW_MID_CROSSOVER_HZ: f64 = 200.0;

const MID_HIGH_CROSSOVER_HZ: f64 = 2000.0;

/// Keep the filters stable for very low sample rates.
const MAX_CUTOFF_RATIO: f64 = 0.45;

/// Smaller values are inaudible and replaced by zero.
///
/// Calculating with subnormal numbers during silence would be slow.
const MIN_FILTER_STATE: f64 = 1e-30;

/// One value for each frequency band.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Bands {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

impl Bands {
    /// The maximum absolute values of each band.
    #[must_use]
    pub(super) const fn peak(self, other: Self) -> Self {
        Self {
            low: self.low.abs().max(other.low.abs()),
            mid: self.mid.abs().max(other.mid.abs()),
            high: self.high.abs().max(other.high.abs()),
        }
    }
}

/// 2nd order filter (transposed direct form II).
///
/// Coefficients according to the *Audio EQ Cookbook* by Robert Bristow-Johnson.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn low_pass(cutoff_hz: f64, sample_rate: f64) -> Self {
        Self::new(cutoff_hz, sample_rate, |cos| {
            let b1 = 1.0 - cos;
            (b1 / 2.0, b1)
        })
    }

    fn high_pass(cutoff_hz: f64, sample_rate: f64) -> Self {
        Self::new(cutoff_hz, sample_rate, |cos| {
            let b1 = -(1.0 + cos);
            (-b1 / 2.0, b1)
        })
    }

    /// Both filter types are symmetric, i.e. `b2 == b0`.
    fn new(cutoff_hz: f64, sample_rate: f64, b0_b1: impl FnOnce(f64) -> (f64, f64)) -> Self {
        let (sin, cos) = (TAU * (cutoff_hz / sample_rate).min(MAX_CUTOFF_RATIO)).sin_cos();
        let alpha = sin / (2.0 * FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        let (b0, b1) = b0_b1(cos);
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, input: f64) -> f64 {
        let output = self.b0 * input + self.z1;
        self.z1 = flush_to_zero(self.b1 * input - self.a1 * output + self.z2);
        self.z2 = flush_to_zero(self.b2 * input - self.a2 * output);
        output
    }
}

fn flush_to_zero(value: f64) -> f64 {
    if value.abs() < MIN_FILTER_STATE {
        0.0
    } else {
        value
    }
}

/// 4th order filter.
#[derive(Debug, Clone, Copy)]
struct Cascade([Biquad; 2]);

impl Cascade {
    fn process(&mut self, input: f64) -> f64 {
        self.0
            .iter_mut()
            .fold(input, |signal, biquad| biquad.process(signal))
    }
}

/// Splits a mono signal.
#[derive(Debug)]
pub(super) struct BandSplitter {
    low: Cascade,
    mid_high_pass: Cascade,
    mid_low_pass: Cascade,
    high: Cascade,
}

impl BandSplitter {
    #[must_use]
    pub(super) fn new(sample_rate: u32) -> Self {
        let sample_rate = f64::from(sample_rate);
        let low_pass = |cutoff_hz| Cascade([Biquad::low_pass(cutoff_hz, sample_rate); 2]);
        let high_pass = |cutoff_hz| Cascade([Biquad::high_pass(cutoff_hz, sample_rate); 2]);
        Self {
            low: low_pass(LOW_MID_CROSSOVER_HZ),
            mid_high_pass: high_pass(LOW_MID_CROSSOVER_HZ),
            mid_low_pass: low_pass(MID_HIGH_CROSSOVER_HZ),
            high: high_pass(MID_HIGH_CROSSOVER_HZ),
        }
    }

    pub(super) fn process(&mut self, sample: f32) -> Bands {
        let sample = f64::from(sample);
        Bands {
            low: self.low.process(sample) as f32,
            mid: self
                .mid_low_pass
                .process(self.mid_high_pass.process(sample)) as f32,
            high: self.high.process(sample) as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RATE: u32 = 44_100;

    /// The peaks of a sine wave after the filters have settled.
    fn sine_peaks(sample_rate: u32, frequency_hz: f64) -> Bands {
        let mut splitter = BandSplitter::new(sample_rate);
        (0..sample_rate)
            .map(|index| {
                let phase = TAU * frequency_hz * f64::from(index) / f64::from(sample_rate);
                splitter.process(phase.sin() as f32)
            })
            .skip(sample_rate as usize / 2)
            .fold(Bands::default(), Bands::peak)
    }

    #[test]
    fn separates_frequencies() {
        let Bands { low, mid, high } = sine_peaks(SAMPLE_RATE, 50.0);
        assert!(low > 0.95 && mid < 0.01 && high < 0.01);
        let Bands { low, mid, high } = sine_peaks(SAMPLE_RATE, 632.0);
        assert!(low < 0.02 && mid > 0.95 && high < 0.02);
        let Bands { low, mid, high } = sine_peaks(SAMPLE_RATE, 10_000.0);
        assert!(low < 0.01 && mid < 0.01 && high > 0.95);
    }

    /// The level of both adjacent bands is -6 dB.
    #[test]
    fn crossover_frequencies() {
        let Bands { low, mid, .. } = sine_peaks(SAMPLE_RATE, LOW_MID_CROSSOVER_HZ);
        assert!((low - 0.5).abs() < 0.01, "{low}");
        assert!((mid - 0.5).abs() < 0.01, "{mid}");
        let Bands { mid, high, .. } = sine_peaks(SAMPLE_RATE, MID_HIGH_CROSSOVER_HZ);
        assert!((mid - 0.5).abs() < 0.01, "{mid}");
        assert!((high - 0.5).abs() < 0.01, "{high}");
    }

    #[test]
    fn stable_for_low_sample_rates() {
        let Bands { low, mid, high } = sine_peaks(2000, 50.0);
        assert!(low > 0.9 && mid < 0.1 && high < 0.1);
    }
}

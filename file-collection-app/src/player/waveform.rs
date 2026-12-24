// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Simple waveform overview, only kept in memory.

use std::time::Duration;

use audio_viz::{
    FilteredWaveformBin, ThreeBandFilterFreqConfig, WaveformFilter, WaveformFilterConfig,
    downsample_bins, normalize_bins,
};
use rodio::Source;

/// The maximum horizontal resolution of a waveform.
const MAX_BINS: usize = 2000;

/// How often to check if the analysis has been aborted.
const FRAMES_PER_BLOCK: usize = 1024;

/// The same frequency bands as the colored waveform preview (RGB) of Rekordbox.
///
/// These parameters are not documented officially. They have been determined
/// by reverse engineering, see also:
/// <https://github.com/chrisle/rbxport/blob/71f9ba908bc410dd978dc2e21b53565d0411800e/crates/rbl-analysis/docs/algorithms/rekordbox-waveforms.md>
const FILTER_FREQS: ThreeBandFilterFreqConfig = ThreeBandFilterFreqConfig {
    low_lp_hz: 200.0,
    low_hp_hz: 200.0,
    high_lp_hz: 2000.0,
    high_hp_hz: 2000.0,
};

/// The loudness and frequencies of a track over time.
#[derive(Debug, PartialEq)]
pub struct Waveform {
    /// Equally spaced and normalized, i.e. the energy of the loudest bin is 1.
    pub bins: Vec<FilteredWaveformBin>,
    /// The duration of the decoded audio.
    pub duration: Duration,
}

impl Waveform {
    /// Decode and analyze all samples.
    ///
    /// All channels are filtered separately and then combined into a single mono
    /// waveform. In contrast to a mono downmix of the samples, opposite phases do
    /// not cancel out each other.
    ///
    /// Returns `None` if aborted. Fails if the sample rate is too low.
    pub(super) fn analyze(
        mut source: impl Source,
        mut is_aborted: impl FnMut() -> bool,
    ) -> anyhow::Result<Option<Self>> {
        let mut filter = WaveformFilter::new(WaveformFilterConfig {
            sample_rate_hz: source.sample_rate().get() as f32,
            filter_freqs: FILTER_FREQS,
            ..Default::default()
        })?;
        let mut duration_secs = 0.0;
        let mut bins = Vec::new();
        let mut frame = Vec::new();
        loop {
            if is_aborted() {
                return Ok(None);
            }
            let num_channels = usize::from(source.channels().get());
            let sample_rate = source.sample_rate().get();
            let mut num_samples = 0;
            for sample in source.by_ref().take(FRAMES_PER_BLOCK * num_channels) {
                num_samples += 1;
                frame.push(sample);
                if frame.len() == num_channels {
                    bins.extend(filter.add_frame(&frame));
                    frame.clear();
                }
            }
            if num_samples == 0 {
                break;
            }
            duration_secs += f64::from(num_samples) / num_channels as f64 / f64::from(sample_rate);
        }
        bins.extend(filter.finish());
        let mut bins = downsample_bins(&bins, MAX_BINS);
        normalize_bins(&mut bins);
        Ok(Some(Self {
            bins,
            duration: Duration::from_secs_f64(duration_secs),
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZero;

    use rodio::buffer::SamplesBuffer;

    use super::*;

    const SAMPLE_RATE: u32 = 48_000;

    fn stereo(samples: Vec<f32>) -> SamplesBuffer {
        SamplesBuffer::new(
            NonZero::new(2).unwrap(),
            NonZero::new(SAMPLE_RATE).unwrap(),
            samples,
        )
    }

    #[test]
    fn quiet_and_loud_halves() {
        // 1 second each, alternating signs to detect missing squares.
        let samples = (0..4 * SAMPLE_RATE)
            .map(|index| {
                let amplitude = if index < 2 * SAMPLE_RATE { 0.1 } else { 0.4 };
                if index % 4 < 2 { amplitude } else { -amplitude }
            })
            .collect();
        let waveform = Waveform::analyze(stereo(samples), || false)
            .unwrap()
            .unwrap();
        assert!((waveform.duration.as_secs_f64() - 2.0).abs() < 1e-6);
        let first = waveform.bins.first().unwrap().all.energy;
        let last = waveform.bins.last().unwrap().all.energy;
        assert!((first - 0.25).abs() < 1e-3, "{first}");
        assert!((last - 1.0).abs() < 1e-3, "{last}");
    }

    #[test]
    fn bass_and_treble_halves() {
        // 1 second each, mono as stereo.
        let samples = (0..4 * SAMPLE_RATE)
            .map(|index| {
                let frequency = if index < 2 * SAMPLE_RATE {
                    60.0
                } else {
                    8000.0
                };
                let secs = (index / 2) as f32 / SAMPLE_RATE as f32;
                (std::f32::consts::TAU * frequency * secs).sin()
            })
            .collect();
        let waveform = Waveform::analyze(stereo(samples), || false)
            .unwrap()
            .unwrap();
        let num_bins = waveform.bins.len();
        let bass = waveform.bins[num_bins / 4].peak();
        assert!(bass.low > 0.9 && bass.mid < 0.1 && bass.high < 0.1);
        let treble = waveform.bins[num_bins * 3 / 4].peak();
        assert!(treble.low < 0.1 && treble.mid < 0.1 && treble.high > 0.9);
    }

    #[test]
    fn channels_are_combined_without_phase_cancellation() {
        // 1 second each: Both channels, left channel only, opposite phases
        let samples = (0..3 * SAMPLE_RATE)
            .flat_map(|index| {
                let left = if index % 100 < 50 { 0.8 } else { -0.8 };
                let right = match index / SAMPLE_RATE {
                    0 => left,
                    1 => 0.0,
                    _ => -left,
                };
                [left, right]
            })
            .collect();
        let waveform = Waveform::analyze(stereo(samples), || false)
            .unwrap()
            .unwrap();
        assert_eq!(Duration::from_secs(3), waveform.duration);
        let num_bins = waveform.bins.len();
        for (index, expected) in [(1, 1.0), (3, std::f32::consts::FRAC_1_SQRT_2), (5, 1.0)] {
            let energy = waveform.bins[num_bins * index / 6].all.energy;
            assert!((energy - expected).abs() < 1e-3, "{energy} <> {expected}");
        }
    }

    #[test]
    fn silence_and_empty() {
        let silence = Waveform::analyze(stereo(vec![0.0; 4096]), || false)
            .unwrap()
            .unwrap();
        assert_ne!(silence.bins, []);
        assert!(
            silence
                .bins
                .iter()
                .all(|bin| *bin == FilteredWaveformBin::default())
        );
        let empty = Waveform::analyze(stereo(vec![]), || false)
            .unwrap()
            .unwrap();
        assert_eq!(empty.bins, []);
        assert_eq!(Duration::ZERO, empty.duration);
    }

    #[test]
    fn number_of_bins_is_limited() {
        let samples = vec![0.0; 2 * 20 * SAMPLE_RATE as usize];
        let waveform = Waveform::analyze(stereo(samples), || false)
            .unwrap()
            .unwrap();
        assert_eq!(MAX_BINS, waveform.bins.len());
        assert_eq!(Duration::from_secs(20), waveform.duration);
    }

    /// The loudness is not limited by the peak value of a sine wave.
    #[test]
    fn loud_passages_are_not_flattened() {
        // 1 second each
        let samples = (0..4 * SAMPLE_RATE)
            .map(|index| {
                let amplitude = if index < 2 * SAMPLE_RATE { 0.8 } else { 1.0 };
                // Square wave
                if index % 200 < 100 {
                    amplitude
                } else {
                    -amplitude
                }
            })
            .collect();
        let waveform = Waveform::analyze(stereo(samples), || false)
            .unwrap()
            .unwrap();
        let first = waveform.bins.first().unwrap().all.energy;
        assert!((first - 0.8).abs() < 1e-3, "{first}");
    }

    #[test]
    fn sample_rate_too_low() {
        let source = SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(4000).unwrap(),
            vec![0.0; 4000],
        );
        assert!(Waveform::analyze(source, || false).is_err());
    }

    #[test]
    fn abort() {
        assert_eq!(
            None,
            Waveform::analyze(stereo(vec![0.0; 4096]), || true).unwrap()
        );
    }
}

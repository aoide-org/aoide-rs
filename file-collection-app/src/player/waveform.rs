// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Simple waveform overview, only kept in memory.

use std::time::Duration;

use rodio::Source;

use super::bands::{BandSplitter, Bands};

/// The maximum horizontal resolution of a waveform.
const MAX_BINS: usize = 2000;

/// The number of frames that are aggregated while decoding.
///
/// The total number of frames is not known reliably in advance.
const FRAMES_PER_BLOCK: usize = 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WaveformBin {
    /// The loudness (RMS), normalized to the range 0..=1.
    pub level: f32,
    /// The peaks of all frequency bands.
    ///
    /// Not normalized, i.e. only the ratios are meaningful.
    pub bands: Bands,
}

/// The loudness and frequencies of a track over time.
#[derive(Debug, PartialEq)]
pub struct Waveform {
    /// Equally spaced.
    pub bins: Vec<WaveformBin>,
    /// The duration of the decoded audio.
    pub duration: Duration,
}

#[derive(Debug, Clone, Copy, Default)]
struct Block {
    sum_of_squares: f64,
    num_samples: usize,
    band_peaks: Bands,
}

impl Waveform {
    /// Decode and analyze all samples.
    ///
    /// Returns `None` if aborted.
    pub(super) fn analyze(
        mut source: impl Source,
        mut is_aborted: impl FnMut() -> bool,
    ) -> Option<Self> {
        let mut duration_secs = 0.0;
        let mut blocks = Vec::new();
        let mut band_splitter = BandSplitter::new(source.sample_rate().get());
        loop {
            if is_aborted() {
                return None;
            }
            let num_channels = usize::from(source.channels().get());
            let sample_rate = source.sample_rate().get();
            let mut block = Block::default();
            let mut frame_sum = 0.0;
            for sample in source.by_ref().take(FRAMES_PER_BLOCK * num_channels) {
                block.sum_of_squares += f64::from(sample) * f64::from(sample);
                block.num_samples += 1;
                frame_sum += sample;
                if block.num_samples.is_multiple_of(num_channels) {
                    let bands = band_splitter.process(frame_sum / num_channels as f32);
                    block.band_peaks = block.band_peaks.peak(bands);
                    frame_sum = 0.0;
                }
            }
            if block.num_samples == 0 {
                break;
            }
            duration_secs +=
                block.num_samples as f64 / num_channels as f64 / f64::from(sample_rate);
            blocks.push(block);
        }
        Some(Self {
            bins: normalized_bins(&blocks, MAX_BINS),
            duration: Duration::from_secs_f64(duration_secs),
        })
    }
}

/// Aggregate consecutive blocks and scale the loudest bin to 1.
#[must_use]
fn normalized_bins(blocks: &[Block], max_bins: usize) -> Vec<WaveformBin> {
    let num_bins = blocks.len().min(max_bins);
    let mut bins = (0..num_bins)
        .map(|index| {
            let start = index * blocks.len() / num_bins;
            let end = (index + 1) * blocks.len() / num_bins;
            let total = blocks[start..end]
                .iter()
                .fold(Block::default(), |total, block| Block {
                    sum_of_squares: total.sum_of_squares + block.sum_of_squares,
                    num_samples: total.num_samples + block.num_samples,
                    band_peaks: total.band_peaks.peak(block.band_peaks),
                });
            WaveformBin {
                level: (total.sum_of_squares / total.num_samples as f64).sqrt() as f32,
                bands: total.band_peaks,
            }
        })
        .collect::<Vec<_>>();
    let max = bins.iter().map(|bin| bin.level).fold(0.0, f32::max);
    if max > 0.0 {
        for bin in &mut bins {
            bin.level /= max;
        }
    }
    bins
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
        let waveform = Waveform::analyze(stereo(samples), || false).unwrap();
        assert!((waveform.duration.as_secs_f64() - 2.0).abs() < 1e-6);
        let first = waveform.bins.first().unwrap().level;
        let last = waveform.bins.last().unwrap().level;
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
        let waveform = Waveform::analyze(stereo(samples), || false).unwrap();
        let num_bins = waveform.bins.len();
        let bass = waveform.bins[num_bins / 4].bands;
        assert!(bass.low > 0.9 && bass.mid < 0.1 && bass.high < 0.1);
        let treble = waveform.bins[num_bins * 3 / 4].bands;
        assert!(treble.low < 0.1 && treble.mid < 0.1 && treble.high > 0.9);
    }

    #[test]
    fn silence_and_empty() {
        let silence = Waveform::analyze(stereo(vec![0.0; 4096]), || false).unwrap();
        assert_ne!(silence.bins, [] as [WaveformBin; 0]);
        assert!(
            silence
                .bins
                .iter()
                .all(|bin| *bin == WaveformBin::default())
        );
        let empty = Waveform::analyze(stereo(vec![]), || false).unwrap();
        assert_eq!(empty.bins, [] as [WaveformBin; 0]);
        assert_eq!(Duration::ZERO, empty.duration);
    }

    #[test]
    fn number_of_bins_is_limited() {
        let block = Block {
            sum_of_squares: 1.0,
            num_samples: 1,
            band_peaks: Bands::default(),
        };
        assert_eq!(10, normalized_bins(&[block; 25], 10).len());
        assert_eq!(3, normalized_bins(&[block; 3], 10).len());
    }

    #[test]
    fn abort() {
        assert_eq!(None, Waveform::analyze(stereo(vec![0.0; 4096]), || true));
    }
}

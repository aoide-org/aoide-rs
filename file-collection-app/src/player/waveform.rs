// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Simple waveform overview, only kept in memory.

use std::time::Duration;

use rodio::Source;

/// The maximum horizontal resolution of a waveform.
const MAX_BINS: usize = 2000;

/// The number of frames that are aggregated while decoding.
///
/// The total number of frames is not known reliably in advance.
const FRAMES_PER_BLOCK: usize = 1024;

/// The loudness (RMS) of a track over time.
#[derive(Debug, PartialEq)]
pub struct Waveform {
    /// Equally spaced and normalized to the range 0..=1.
    pub bins: Vec<f32>,
    /// The duration of the decoded audio.
    pub duration: Duration,
}

#[derive(Debug, Clone, Copy, Default)]
struct Block {
    sum_of_squares: f64,
    num_samples: usize,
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
        loop {
            if is_aborted() {
                return None;
            }
            let num_channels = usize::from(source.channels().get());
            let sample_rate = source.sample_rate().get();
            let mut block = Block::default();
            for sample in source.by_ref().take(FRAMES_PER_BLOCK * num_channels) {
                block.sum_of_squares += f64::from(sample) * f64::from(sample);
                block.num_samples += 1;
            }
            if block.num_samples == 0 {
                break;
            }
            duration_secs +=
                block.num_samples as f64 / num_channels as f64 / f64::from(sample_rate);
            blocks.push(block);
        }
        Some(Self {
            bins: normalized_rms_bins(&blocks, MAX_BINS),
            duration: Duration::from_secs_f64(duration_secs),
        })
    }
}

/// Aggregate consecutive blocks and scale the loudest bin to 1.
#[must_use]
fn normalized_rms_bins(blocks: &[Block], max_bins: usize) -> Vec<f32> {
    let num_bins = blocks.len().min(max_bins);
    let mut bins = (0..num_bins)
        .map(|index| {
            let start = index * blocks.len() / num_bins;
            let end = (index + 1) * blocks.len() / num_bins;
            let (sum_of_squares, num_samples) =
                blocks[start..end].iter().fold((0.0, 0), |(sum, num), blk| {
                    (sum + blk.sum_of_squares, num + blk.num_samples)
                });
            (sum_of_squares / num_samples as f64).sqrt() as f32
        })
        .collect::<Vec<_>>();
    let max = bins.iter().copied().fold(0.0, f32::max);
    if max > 0.0 {
        for bin in &mut bins {
            *bin /= max;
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
        let first = waveform.bins.first().unwrap();
        let last = waveform.bins.last().unwrap();
        assert!((first - 0.25).abs() < 1e-3, "{first}");
        assert!((last - 1.0).abs() < 1e-3, "{last}");
    }

    #[test]
    fn silence_and_empty() {
        let silence = Waveform::analyze(stereo(vec![0.0; 4096]), || false).unwrap();
        assert_ne!(silence.bins, [] as [f32; 0]);
        assert!(silence.bins.iter().all(|bin| *bin == 0.0));
        let empty = Waveform::analyze(stereo(vec![]), || false).unwrap();
        assert_eq!(empty.bins, [] as [f32; 0]);
        assert_eq!(Duration::ZERO, empty.duration);
    }

    #[test]
    fn number_of_bins_is_limited() {
        let block = Block {
            sum_of_squares: 1.0,
            num_samples: 1,
        };
        assert_eq!(10, normalized_rms_bins(&[block; 25], 10).len());
        assert_eq!(3, normalized_rms_bins(&[block; 3], 10).len());
    }

    #[test]
    fn abort() {
        assert_eq!(None, Waveform::analyze(stereo(vec![0.0; 4096]), || true));
    }
}

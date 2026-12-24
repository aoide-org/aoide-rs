// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Instant;

use crate::test_util::TestDir;

use super::*;

const SAMPLE_RATE: u32 = 8_000;

const TIMEOUT: Duration = Duration::from_secs(10);

/// A mono WAV file with a constant value for each second.
fn wav_file(values: &[i16]) -> Vec<u8> {
    let data_len = u32::try_from(values.len()).unwrap() * SAMPLE_RATE * 2;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(SAMPLE_RATE.to_le_bytes());
    wav.extend((SAMPLE_RATE * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    for value in values {
        for _ in 0..SAMPLE_RATE {
            wav.extend(value.to_le_bytes());
        }
    }
    wav
}

fn audio_file(contents: Vec<u8>, extension: &str) -> AudioFile {
    AudioFile {
        contents: FileContents(Arc::new(contents)),
        extension: Some(extension.to_owned()),
    }
}

#[test]
fn seek_decoder() {
    let file = audio_file(wav_file(&[1000, 2000, 3000]), "wav");
    let mut decoder = file.decoder().unwrap();
    assert_eq!(Some(Duration::from_secs(3)), decoder.total_duration());
    decoder.try_seek(Duration::from_millis(1500)).unwrap();
    let sample = decoder.next().unwrap();
    assert!((sample - 2000.0 / 32768.0).abs() < 1e-3, "{sample}");
    let remaining = decoder.count() as f32 / SAMPLE_RATE as f32;
    assert!((remaining - 1.5).abs() < 0.01, "{remaining}");
}

#[test]
fn analyze_file() {
    let file = audio_file(wav_file(&[1000, 4000]), "wav");
    let waveform = Waveform::analyze(file.decoder().unwrap(), || false)
        .unwrap()
        .unwrap();
    assert_eq!(Duration::from_secs(2), waveform.duration);
    assert!((waveform.bins[0].all.energy - 0.25).abs() < 1e-3);
}

#[test]
fn undecodable_file() {
    assert!(
        audio_file(b"not an audio file".to_vec(), "mp3")
            .decoder()
            .is_err()
    );
}

struct TestPlayer {
    player: AudioPlayer,
    event_rx: mpsc::Receiver<Event>,
}

impl TestPlayer {
    fn new() -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        let player = AudioPlayer::spawn(move |event| drop(event_tx.send(event))).unwrap();
        Self { player, event_rx }
    }

    /// Wait for a matching event of the given track.
    fn wait_for(&self, track_id: TrackId, matches: impl Fn(&EventKind) -> bool) {
        let started = Instant::now();
        loop {
            let event = self
                .event_rx
                .recv_timeout(TIMEOUT.saturating_sub(started.elapsed()))
                .expect("event");
            if event.track_id == track_id && matches(&event.kind) {
                return;
            }
            assert!(!matches!(event.kind, EventKind::Failed(_)), "{event:?}");
        }
    }
}

#[test]
fn loading_a_missing_file_fails() {
    let test = TestPlayer::new();
    let track_id = test.player.load(PathBuf::from("/does/not/exist.flac"));
    test.wait_for(track_id, |kind| matches!(kind, EventKind::Failed(_)));
}

/// Plays silence.
#[test]
#[ignore = "requires an audio device"]
fn play_seek_pause_finish() {
    let dir = TestDir::new("player_silence", &[]);
    let path = dir.music_file("silence.wav");
    fs::write(&path, wav_file(&[0; 20])).unwrap();
    let test = TestPlayer::new();
    let player = &test.player;
    let assert_position = |expected_secs: f32| {
        let actual_secs = player.position().as_secs_f32();
        assert!(
            (actual_secs - expected_secs).abs() < 0.35,
            "{actual_secs} <> {expected_secs}"
        );
    };

    let track_id = player.load(path.clone());
    test.wait_for(track_id, |kind| matches!(kind, EventKind::Loaded { .. }));
    test.wait_for(track_id, |kind| {
        matches!(kind, EventKind::WaveformAnalyzed(_))
    });
    thread::sleep(Duration::from_secs(1));
    assert_position(1.0);

    // Continues playing after jumping.
    player.seek(Duration::from_secs(10));
    assert_position(10.0);
    thread::sleep(Duration::from_secs(1));
    assert_position(11.0);

    // Remains paused after jumping.
    player.pause();
    thread::sleep(Duration::from_millis(500));
    assert_position(11.0);
    player.seek(Duration::from_secs(5));
    thread::sleep(Duration::from_millis(1500));
    assert_position(5.0);
    player.play();
    thread::sleep(Duration::from_secs(1));
    assert_position(6.0);

    player.seek(Duration::from_millis(19_500));
    test.wait_for(track_id, |kind| matches!(kind, EventKind::Finished));
    assert_position(0.0);

    // Only the last one of multiple tracks is played.
    let _ = player.load(path.clone());
    let track_id = player.load(path);
    test.wait_for(track_id, |kind| matches!(kind, EventKind::Loaded { .. }));
    player.seek(Duration::from_secs(20));
    test.wait_for(track_id, |kind| matches!(kind, EventKind::Finished));
}

#[test]
fn file_without_artwork() {
    let dir = TestDir::new("player_without_artwork", &["empty.flac"]);
    let file = fs::File::open(dir.music_file("empty.flac")).unwrap();
    assert_eq!(None, Artwork::load(file).unwrap());
}

/// Decode, analyze, and seek all files in the directory `AOIDE_TEST_AUDIO_DIR`.
#[test]
#[ignore = "requires audio files"]
fn decode_and_seek_files() {
    const MAX_DEVIATION_SECS: f32 = 0.05;
    let dir = std::env::var_os("AOIDE_TEST_AUDIO_DIR").expect("directory");
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let file = AudioFile::read(&path).unwrap();
        let artwork = Artwork::load(Cursor::new(&file.contents)).unwrap();
        let Waveform { duration, .. } = Waveform::analyze(file.decoder().unwrap(), || false)
            .unwrap()
            .unwrap();
        println!("{path}: {duration:?}, {artwork:?}", path = path.display());
        for ratio in [0.0, 0.25, 0.75, 1.0] {
            let position = duration.mul_f32(ratio);
            let decoder = file.decoder_at(position).unwrap();
            let samples_per_sec =
                f32::from(decoder.channels().get()) * decoder.sample_rate().get() as f32;
            let remaining = decoder.count() as f32 / samples_per_sec;
            let expected = duration
                .saturating_sub(position)
                .max(SEEK_END_MARGIN)
                .as_secs_f32();
            assert!(
                (remaining - expected).abs() < MAX_DEVIATION_SECS,
                "{ratio}: {remaining} <> {expected}"
            );
        }
    }
}

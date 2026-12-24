// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Audio playback of a single track at a time.
//!
//! Independent of any particular UI technology. All blocking operations are
//! executed on a dedicated thread.

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use anyhow::Context as _;
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Source as _, cpal};

mod artwork;
pub use self::artwork::Artwork;

mod waveform;
pub use self::waveform::Waveform;

/// How often to check if the track has finished while playing.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Release the audio device after not playing anything for some time.
const RELEASE_DEVICE_TIMEOUT: Duration = Duration::from_secs(1);

/// The minimum distance from the end when jumping to another position.
const SEEK_END_MARGIN: Duration = Duration::from_millis(100);

/// Identifies a loaded track.
///
/// Needed for detecting outdated events.
pub type TrackId = u64;

#[derive(Debug)]
pub struct Event {
    pub track_id: TrackId,
    pub kind: EventKind,
}

#[derive(Debug)]
pub enum EventKind {
    /// The track has been loaded and playback starts.
    Loaded {
        /// Preliminary, might be unknown or inaccurate.
        duration: Option<Duration>,
    },
    /// Not emitted if the file does not contain any artwork.
    ArtworkLoaded(Artwork),
    WaveformAnalyzed(Waveform),
    /// Playback has reached the end of the track.
    Finished,
    /// Loading or playback failed.
    ///
    /// Playback is paused.
    Failed(String),
}

/// Invoked from background threads.
type EventCallback = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Debug)]
enum Command {
    Load { track_id: TrackId, path: PathBuf },
    Play,
    Pause,
    Seek(Duration),
}

#[derive(Default)]
struct PlaybackPosition {
    /// Where the playback has been started.
    start: Duration,
    /// Provides the elapsed time since the start.
    player: Option<Arc<rodio::Player>>,
}

impl PlaybackPosition {
    fn current(&self) -> Duration {
        self.start
            + self
                .player
                .as_ref()
                .map_or(Duration::ZERO, |player| player.get_pos())
    }
}

#[derive(Default)]
struct Shared {
    current_track_id: AtomicU64,
    position: Mutex<PlaybackPosition>,
}

impl Shared {
    fn lock_position(&self) -> MutexGuard<'_, PlaybackPosition> {
        self.position.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn reset_position(&self, start: Duration) {
        *self.lock_position() = PlaybackPosition {
            start,
            player: None,
        };
    }

    fn is_current(&self, track_id: TrackId) -> bool {
        self.current_track_id.load(Ordering::Acquire) == track_id
    }
}

/// Controls the playback.
///
/// Playback stops when dropped.
#[expect(missing_debug_implementations)]
pub struct AudioPlayer {
    command_tx: mpsc::Sender<Command>,
    shared: Arc<Shared>,
}

impl AudioPlayer {
    /// Start the audio thread.
    ///
    /// The audio device is not opened until needed.
    pub fn spawn(on_event: impl Fn(Event) + Send + Sync + 'static) -> std::io::Result<Self> {
        let (command_tx, command_rx) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let worker_shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("audio-player".to_owned())
            .spawn(move || {
                Worker {
                    on_event: Arc::new(on_event),
                    shared: worker_shared,
                    track: None,
                    output: None,
                    player: None,
                }
                .run(&command_rx);
            })?;
        Ok(Self { command_tx, shared })
    }

    /// Load a track and start playing it.
    ///
    /// Replaces the current track.
    #[must_use]
    pub fn load(&self, path: PathBuf) -> TrackId {
        let track_id = self.shared.current_track_id.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.reset_position(Duration::ZERO);
        self.send(Command::Load { track_id, path });
        track_id
    }

    /// Start or continue playing at the current position.
    pub fn play(&self) {
        self.send(Command::Play);
    }

    pub fn pause(&self) {
        self.send(Command::Pause);
    }

    /// Jump to another position in the current track.
    ///
    /// Neither pauses nor resumes the playback.
    pub fn seek(&self, position: Duration) {
        // Take effect immediately, even while the audio thread is busy.
        self.shared.reset_position(position);
        self.send(Command::Seek(position));
    }

    /// The current position in the track.
    #[must_use]
    pub fn position(&self) -> Duration {
        self.shared.lock_position().current()
    }

    fn send(&self, command: Command) {
        if let Err(err) = self.command_tx.send(command) {
            log::error!("Audio thread has terminated: {err}");
        }
    }
}

/// The contents of a file that could be shared without copying them.
#[derive(Clone)]
struct FileContents(Arc<Vec<u8>>);

impl AsRef<[u8]> for FileContents {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

type FileDecoder = Decoder<Cursor<FileContents>>;

/// An encoded audio file in memory.
///
/// Playback is neither affected by writing metadata into the file nor
/// does it prevent the file from being modified.
#[derive(Clone)]
struct AudioFile {
    contents: FileContents,
    extension: Option<String>,
}

impl AudioFile {
    fn read(path: &Path) -> anyhow::Result<Self> {
        let contents =
            fs::read(path).with_context(|| format!("failed to read file '{}'", path.display()))?;
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        Ok(Self {
            contents: FileContents(Arc::new(contents)),
            extension,
        })
    }

    fn decoder(&self) -> anyhow::Result<FileDecoder> {
        let Self {
            contents,
            extension,
        } = self;
        let mut builder = Decoder::builder()
            .with_data(Cursor::new(contents.clone()))
            .with_byte_len(contents.as_ref().len() as u64);
        if let Some(extension) = extension {
            builder = builder.with_hint(extension);
        }
        builder.build().context("failed to decode file")
    }

    /// Start decoding at the given position.
    fn decoder_at(&self, position: Duration) -> anyhow::Result<FileDecoder> {
        let mut decoder = self.decoder()?;
        if !position.is_zero() {
            // Some decoders fail to seek to the end instead of finishing.
            let max_position = decoder.total_duration().map_or(position, |duration| {
                duration.saturating_sub(SEEK_END_MARGIN)
            });
            decoder
                .try_seek(position.min(max_position))
                .context("failed to seek")?;
        }
        Ok(decoder)
    }
}

struct Track {
    id: TrackId,
    file: AudioFile,
}

struct Output {
    sink: MixerDeviceSink,
    /// Set if the device doesn't request any more samples.
    is_broken: Arc<AtomicBool>,
}

impl Output {
    fn open() -> anyhow::Result<Self> {
        let is_broken = Arc::new(AtomicBool::new(false));
        let on_error = {
            let is_broken = Arc::clone(&is_broken);
            move |err: cpal::Error| {
                log::warn!("Audio output error: {err}");
                if matches!(
                    err.kind(),
                    cpal::ErrorKind::DeviceNotAvailable
                        | cpal::ErrorKind::HostUnavailable
                        | cpal::ErrorKind::StreamInvalidated
                ) {
                    is_broken.store(true, Ordering::Release);
                }
            }
        };
        let mut sink = DeviceSinkBuilder::from_default_device()
            .and_then(|builder| {
                builder
                    .with_error_callback(on_error)
                    .open_sink_or_fallback()
            })
            .context("failed to open audio output")?;
        sink.log_on_drop(false);
        Ok(Self { sink, is_broken })
    }

    fn is_broken(&self) -> bool {
        self.is_broken.load(Ordering::Acquire)
    }
}

/// The state of the audio thread.
struct Worker {
    on_event: EventCallback,
    shared: Arc<Shared>,
    track: Option<Track>,
    output: Option<Output>,
    /// Only available while playing.
    player: Option<Arc<rodio::Player>>,
}

impl Worker {
    fn run(mut self, command_rx: &mpsc::Receiver<Command>) {
        loop {
            let received = if self.player.is_some() {
                command_rx.recv_timeout(POLL_INTERVAL)
            } else if self.output.is_some() {
                command_rx.recv_timeout(RELEASE_DEVICE_TIMEOUT)
            } else {
                command_rx.recv().map_err(Into::into)
            };
            match received {
                Ok(command) => self.on_command(command),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.player.is_none() {
                        self.output = None;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            self.check_player();
        }
    }

    fn on_command(&mut self, command: Command) {
        match command {
            Command::Load { track_id, path } => {
                self.stop();
                self.track = None;
                if !self.shared.is_current(track_id) {
                    // Already replaced by another track.
                    return;
                }
                self.shared.reset_position(Duration::ZERO);
                if let Err(err) = self.load(track_id, &path) {
                    self.emit_failed(track_id, &err);
                }
            }
            Command::Play => {
                if self.player.is_none() {
                    let position = self.shared.lock_position().current();
                    self.start_or_fail(position);
                }
            }
            Command::Pause => self.stop(),
            Command::Seek(position) => {
                if self.player.is_some() {
                    self.start_or_fail(position);
                }
            }
        }
    }

    fn load(&mut self, track_id: TrackId, path: &Path) -> anyhow::Result<()> {
        let file = AudioFile::read(path)?;
        let decoder = file.decoder()?;
        let duration = decoder.total_duration();
        if !self.shared.is_current(track_id) {
            // Replaced by another track while reading the file.
            return Ok(());
        }
        self.track = Some(Track {
            id: track_id,
            file: file.clone(),
        });
        self.emit(track_id, EventKind::Loaded { duration });
        self.start_decoder(decoder, Duration::ZERO)?;
        self.spawn_analysis(track_id, file);
        Ok(())
    }

    /// Load the artwork and calculate the waveform in the background.
    ///
    /// Both are optional, i.e. failures don't affect the playback.
    fn spawn_analysis(&self, track_id: TrackId, file: AudioFile) {
        let on_event = Arc::clone(&self.on_event);
        let shared = Arc::clone(&self.shared);
        let spawned = thread::Builder::new()
            .name("track-analysis".to_owned())
            .spawn(move || {
                // Abort when another track is loaded.
                let is_aborted = || !shared.is_current(track_id);
                if is_aborted() {
                    return;
                }
                match Artwork::load(Cursor::new(&file.contents)) {
                    Ok(Some(artwork)) => on_event(Event {
                        track_id,
                        kind: EventKind::ArtworkLoaded(artwork),
                    }),
                    Ok(None) => (),
                    Err(err) => log::warn!("Failed to load artwork: {err:#}"),
                }
                let decoder = match file.decoder() {
                    Ok(decoder) => decoder,
                    Err(err) => {
                        log::warn!("Failed to analyze waveform: {err:#}");
                        return;
                    }
                };
                match Waveform::analyze(decoder, is_aborted) {
                    Ok(Some(waveform)) => on_event(Event {
                        track_id,
                        kind: EventKind::WaveformAnalyzed(waveform),
                    }),
                    Ok(None) => (),
                    Err(err) => log::warn!("Failed to analyze waveform: {err:#}"),
                }
            });
        if let Err(err) = spawned {
            log::warn!("Failed to spawn track analysis: {err}");
        }
    }

    /// Start playing the current track.
    ///
    /// The previous player continues until the new one is ready.
    fn start(&mut self, position: Duration) -> anyhow::Result<()> {
        let Some(track) = &self.track else {
            return Ok(());
        };
        let decoder = track.file.decoder_at(position)?;
        self.start_decoder(decoder, position)
    }

    fn start_decoder(&mut self, decoder: FileDecoder, position: Duration) -> anyhow::Result<()> {
        self.output.take_if(|output| output.is_broken());
        let output = match &mut self.output {
            Some(output) => output,
            output @ None => output.insert(Output::open()?),
        };
        let player = Arc::new(rodio::Player::connect_new(output.sink.mixer()));
        // Stops the previous player.
        self.player = Some(Arc::clone(&player));
        *self.shared.lock_position() = PlaybackPosition {
            start: position,
            player: Some(Arc::clone(&player)),
        };
        player.append(decoder);
        Ok(())
    }

    fn start_or_fail(&mut self, position: Duration) {
        if let Err(err) = self.start(position) {
            self.stop();
            if let Some(track) = &self.track {
                self.emit_failed(track.id, &err);
            }
        }
    }

    /// Stop playing and keep the current position.
    fn stop(&mut self) {
        self.player = None;
        let mut position = self.shared.lock_position();
        position.start = position.current();
        position.player = None;
    }

    /// Detect the end of the track and broken devices.
    fn check_player(&mut self) {
        let (Some(player), Some(track), Some(output)) = (&self.player, &self.track, &self.output)
        else {
            return;
        };
        let track_id = track.id;
        if output.is_broken() {
            self.stop();
            self.output = None;
            self.emit(
                track_id,
                EventKind::Failed("audio output is not available anymore".to_owned()),
            );
        } else if player.empty() {
            self.player = None;
            if self.shared.is_current(track_id) {
                self.shared.reset_position(Duration::ZERO);
            }
            self.emit(track_id, EventKind::Finished);
        }
    }

    fn emit(&self, track_id: TrackId, kind: EventKind) {
        (self.on_event)(Event { track_id, kind });
    }

    fn emit_failed(&self, track_id: TrackId, err: &anyhow::Error) {
        log::warn!("Playback failed: {err:#}");
        self.emit(track_id, EventKind::Failed(format!("{err:#}")));
    }
}

#[cfg(test)]
mod tests;

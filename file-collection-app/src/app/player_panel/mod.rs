// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Playing tracks with a small, horizontal player.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use egui::{
    Align, Button, Color32, ColorImage, Context, Image, Label, Layout, Mesh, Pos2, Rect, RichText,
    Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};

use aoide::TrackUid;
use audio_viz::{FilteredWaveformBin, SpectralColorConfig, blended_spectral_colors, loudest_bins};

use crate::{
    library::ui::TrackListItem,
    player::{AudioPlayer, Event, EventKind, TrackId, Waveform},
};

use super::{MessageSender, Model, ModelMode, PlayerAction, render::track_list_item_label};

/// Moving the playhead smoothly doesn't require the full frame rate.
const REPAINT_INTERVAL: Duration = Duration::from_millis(50);

/// Skipping backwards after playing longer than this restarts the current track.
const RESTART_THRESHOLD: Duration = Duration::from_secs(3);

const ARTWORK_SIZE: f32 = 40.0;

const WAVEFORM_HEIGHT: f32 = 24.0;

const WAVEFORM_MIN_WIDTH: f32 = 80.0;

const TRACK_LABEL_MAX_WIDTH: f32 = 300.0;

/// The horizontal distance between the columns of the waveform.
const WAVEFORM_COLUMN_DISTANCE: f32 = 1.0;

/// The number of adjacent columns on each side for blending colors.
///
/// Chosen by taste for smooth transitions. Here each column usually covers many
/// bins, because the whole track is displayed. Blending by duration with
/// [`SpectralColorConfig::DEFAULT_BLEND_SECS`] would then have no effect for all
/// but very short tracks.
const WAVEFORM_BLEND_RADIUS: f64 = 12.0;

/// The nominal resolution for blending colors.
///
/// Columns are used as the unit of time instead of seconds, i.e.
/// [`SpectralColorConfig::blend_secs`] becomes a number of columns that does not
/// depend on the duration of the track.
const WAVEFORM_BLEND_VALS_PER_SEC: f64 = 1.0;

/// The opacity at the upper edge, relative to the baseline.
const WAVEFORM_EDGE_OPACITY: f32 = 0.45;

/// The opacity of the part that has already been played.
const WAVEFORM_PLAYED_OPACITY: f32 = 0.5;

/// Bright colors are invisible on a bright background.
const WAVEFORM_LIGHT_MODE_BRIGHTNESS: f32 = 0.75;

/// The height of the minute markers at the upper edge of the waveform.
const MINUTE_MARKER_HEIGHT: f32 = 6.0;

/// The minimum horizontal distance between adjacent minute markers.
const MINUTE_MARKER_MIN_DISTANCE: f32 = 8.0;

/// The number of minutes between adjacent minute markers.
///
/// The first one that satisfies [`MINUTE_MARKER_MIN_DISTANCE`] is used.
const MINUTE_MARKER_INTERVALS: [u32; 5] = [1, 5, 10, 30, 60];

struct QueuedTrack {
    file_path: PathBuf,
    label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadState {
    Loading,
    Loaded,
    /// The file needs to be loaded again before it could be played.
    Failed,
}

/// The track that has been loaded from the queue.
struct LoadedTrack {
    id: TrackId,
    load_state: LoadState,
    is_playing: bool,
    duration: Option<Duration>,
    /// Calculated in the background after loading the track.
    waveform: Option<Waveform>,
    /// Loaded in the background, if available.
    artwork_texture: Option<TextureHandle>,
}

/// The tracks that are played one after another.
#[derive(Default)]
pub(crate) struct Playback {
    /// Started on demand.
    audio_player: Option<AudioPlayer>,
    queue: Vec<QueuedTrack>,
    queue_index: usize,
    loaded: Option<LoadedTrack>,
    last_error: Option<String>,
}

impl Playback {
    #[must_use]
    fn current(&self) -> Option<&QueuedTrack> {
        self.queue.get(self.queue_index)
    }

    #[must_use]
    fn is_playing(&self) -> bool {
        self.loaded.as_ref().is_some_and(|loaded| loaded.is_playing)
    }

    #[must_use]
    fn position(&self) -> Duration {
        self.audio_player
            .as_ref()
            .map_or(Duration::ZERO, AudioPlayer::position)
    }

    #[must_use]
    const fn has_previous(&self) -> bool {
        self.queue_index > 0
    }

    #[must_use]
    const fn has_next(&self) -> bool {
        self.queue_index + 1 < self.queue.len()
    }

    /// Replace the queue and start playing.
    ///
    /// The current track continues to play if none of the tracks is playable.
    pub(super) fn play_tracks(
        &mut self,
        msg_tx: &MessageSender,
        track_list: &[TrackListItem],
        track_uids: &[TrackUid],
    ) {
        let queue = playable_tracks(track_list, track_uids);
        if queue.is_empty() {
            self.last_error = Some("No playable files selected".to_owned());
            return;
        }
        self.queue = queue;
        self.load(msg_tx, 0);
    }

    pub(super) fn toggle_playing(&mut self, msg_tx: &MessageSender) -> bool {
        if self
            .loaded
            .as_ref()
            .is_some_and(|loaded| loaded.load_state == LoadState::Failed)
        {
            // Try again, the file might be available now.
            self.load(msg_tx, self.queue_index);
            return true;
        }
        let (Some(audio_player), Some(loaded)) = (&self.audio_player, &mut self.loaded) else {
            return false;
        };
        if loaded.is_playing {
            audio_player.pause();
        } else {
            self.last_error = None;
            audio_player.play();
        }
        loaded.is_playing = !loaded.is_playing;
        true
    }

    pub(super) fn seek(&self, position: Duration) -> bool {
        let (Some(audio_player), Some(_)) = (&self.audio_player, &self.loaded) else {
            return false;
        };
        audio_player.seek(position);
        true
    }

    /// Jump back to the beginning of the current track or to the previous track.
    ///
    /// Skips to the previous track only shortly after the beginning, unless
    /// there is none.
    pub(super) fn skip_to_previous(&mut self, msg_tx: &MessageSender) -> bool {
        if self.loaded.is_some() && (!self.has_previous() || self.position() > RESTART_THRESHOLD) {
            return self.seek(Duration::ZERO);
        }
        if !self.has_previous() {
            return false;
        }
        self.load(msg_tx, self.queue_index - 1);
        true
    }

    pub(super) fn skip_to_next(&mut self, msg_tx: &MessageSender) -> bool {
        if !self.has_next() {
            return false;
        }
        self.load(msg_tx, self.queue_index + 1);
        true
    }

    fn load(&mut self, msg_tx: &MessageSender, queue_index: usize) {
        self.queue_index = queue_index;
        self.loaded = None;
        self.last_error = None;
        let Some(file_path) = self.current().map(|track| track.file_path.clone()) else {
            return;
        };
        let audio_player = match &mut self.audio_player {
            Some(audio_player) => audio_player,
            audio_player @ None => {
                let msg_tx = msg_tx.clone();
                match AudioPlayer::spawn(move |event| drop(msg_tx.emit_event(event))) {
                    Ok(spawned) => audio_player.insert(spawned),
                    Err(err) => {
                        log::error!("Failed to start audio thread: {err}");
                        self.last_error = Some(err.to_string());
                        return;
                    }
                }
            }
        };
        self.loaded = Some(LoadedTrack {
            id: audio_player.load(file_path),
            load_state: LoadState::Loading,
            is_playing: true,
            duration: None,
            waveform: None,
            artwork_texture: None,
        });
    }

    pub(super) fn on_event(&mut self, ctx: &Context, msg_tx: &MessageSender, event: Event) {
        let Event { track_id, kind } = event;
        let Some(loaded) = self.loaded.as_mut().filter(|loaded| loaded.id == track_id) else {
            log::debug!("Discarding event of a previous track");
            return;
        };
        match kind {
            EventKind::Loaded { duration } => {
                loaded.load_state = LoadState::Loaded;
                loaded.duration = duration;
            }
            EventKind::ArtworkLoaded(artwork) => {
                let image = ColorImage::from_rgba_unmultiplied(
                    [artwork.width, artwork.height],
                    &artwork.rgba,
                );
                loaded.artwork_texture =
                    Some(ctx.load_texture("player-artwork", image, TextureOptions::LINEAR));
            }
            EventKind::WaveformAnalyzed(waveform) => {
                // Replace the preliminary duration.
                loaded.duration = Some(waveform.duration);
                loaded.waveform = Some(waveform);
            }
            EventKind::Finished => {
                loaded.is_playing = false;
                self.skip_to_next(msg_tx);
            }
            EventKind::Failed(error) => {
                if loaded.load_state == LoadState::Loading {
                    loaded.load_state = LoadState::Failed;
                }
                loaded.is_playing = false;
                self.last_error = Some(error);
            }
        }
    }
}

/// Look up the local files of the given tracks and preserve their order.
#[must_use]
fn playable_tracks(track_list: &[TrackListItem], track_uids: &[TrackUid]) -> Vec<QueuedTrack> {
    let items = track_list
        .iter()
        .map(|item| (&item.entity_uid, item))
        .collect::<HashMap<_, _>>();
    track_uids
        .iter()
        .filter_map(|track_uid| {
            let item = items.get(track_uid)?;
            let file_path = item.content_url.as_ref()?.to_file_path().ok()?;
            Some(QueuedTrack {
                file_path,
                label: track_list_item_label(item),
            })
        })
        .collect()
}

/// Tracks could only be selected in the track list.
///
/// Playback could still be controlled in all other modes.
#[must_use]
pub(super) const fn is_visible(mdl: &Model) -> bool {
    matches!(mdl.mode, Some(ModelMode::TrackSearch(_))) || !mdl.playback.queue.is_empty()
}

pub(super) fn render_player_panel(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    playback: &Playback,
    selected_track_uids: &[TrackUid],
) {
    let position = playback.position();
    let loaded = playback.loaded.as_ref();
    let duration = loaded.and_then(|loaded| loaded.duration);
    let waveform = loaded.and_then(|loaded| loaded.waveform.as_ref());
    ui.horizontal(|ui| {
        ui.set_min_height(ARTWORK_SIZE);
        render_transport_buttons(ui, msg_tx, playback);
        // Right-to-left: The waveform fills the remaining space.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            render_play_selected_button(ui, msg_tx, selected_track_uids);
            if loaded.is_some() {
                let duration_text = duration.map_or_else(|| "-:--".to_owned(), format_duration);
                ui.label(
                    RichText::new(format!("{} / {duration_text}", format_duration(position)))
                        .monospace(),
                );
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(loaded) = loaded {
                    render_artwork(ui, loaded.artwork_texture.as_ref());
                }
                render_track_label(ui, playback);
                if let Some(position) = render_waveform(ui, waveform, position, duration) {
                    msg_tx.send_action(PlayerAction::Seek(position));
                }
            });
        });
    });
    if playback.is_playing() {
        ui.ctx().request_repaint_after(REPAINT_INTERVAL);
    }
}

fn render_transport_buttons(ui: &mut Ui, msg_tx: &MessageSender, playback: &Playback) {
    if ui
        .add_enabled(
            playback.loaded.is_some() || playback.has_previous(),
            Button::new("⏮"),
        )
        .on_hover_text("Back to the beginning or to the previous track")
        .clicked()
    {
        msg_tx.send_action(PlayerAction::Previous);
    }
    let (text, hover_text) = if playback.is_playing() {
        ("⏸", "Pause")
    } else {
        ("▶", "Play")
    };
    if ui
        .add_enabled(playback.loaded.is_some(), Button::new(text))
        .on_hover_text(hover_text)
        .clicked()
    {
        msg_tx.send_action(PlayerAction::TogglePlaying);
    }
    if ui
        .add_enabled(playback.has_next(), Button::new("⏭"))
        .on_hover_text("Next track")
        .clicked()
    {
        msg_tx.send_action(PlayerAction::Next);
    }
}

fn render_play_selected_button(ui: &mut Ui, msg_tx: &MessageSender, track_uids: &[TrackUid]) {
    let text = match track_uids.len() {
        0 | 1 => "▶ Selected".to_owned(),
        count => format!("▶ Selected ({count})"),
    };
    if ui
        .add_enabled(!track_uids.is_empty(), Button::new(text))
        .on_hover_text("Play the selected tracks in the order of selection.")
        .on_disabled_hover_text("Select tracks in the track list for playing them.")
        .clicked()
    {
        msg_tx.send_action(PlayerAction::PlayTracks(track_uids.to_vec()));
    }
}

/// Render the artwork, centered within a square.
///
/// The space is also occupied without any artwork. Otherwise the layout
/// would change after the artwork has been loaded.
fn render_artwork(ui: &mut Ui, texture: Option<&TextureHandle>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(ARTWORK_SIZE), Sense::hover());
    ui.painter()
        .rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    if let Some(texture) = texture {
        let image = Image::new(texture).fit_to_exact_size(rect.size());
        let size = image.calc_size(rect.size(), Some(texture.resolution_vec2()));
        image.paint_at(ui, Rect::from_center_size(rect.center(), size));
    }
}

fn render_track_label(ui: &mut Ui, playback: &Playback) {
    let max_width = (ui.available_width() / 3.0).min(TRACK_LABEL_MAX_WIDTH);
    ui.scope(|ui| {
        ui.set_max_width(max_width);
        ui.vertical(|ui| {
            if let Some(track) = playback.current() {
                // The full text is available as a tooltip if truncated.
                ui.add(Label::new(&track.label).truncate());
                if playback.queue.len() > 1 {
                    ui.weak(format!(
                        "{number} of {count}",
                        number = playback.queue_index + 1,
                        count = playback.queue.len()
                    ));
                }
            }
            if let Some(error) = &playback.last_error {
                let text = RichText::new(format!("⚠ {error}")).color(ui.visuals().error_fg_color);
                ui.add(Label::new(text).truncate());
            }
        });
    });
}

/// Render the waveform with the current position.
///
/// Returns the new position after clicking.
fn render_waveform(
    ui: &mut Ui,
    waveform: Option<&Waveform>,
    position: Duration,
    duration: Option<Duration>,
) -> Option<Duration> {
    let duration = duration.filter(|duration| !duration.is_zero());
    let width = ui.available_width().max(WAVEFORM_MIN_WIDTH);
    let sense = if duration.is_some() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, WAVEFORM_HEIGHT), sense);
    let visuals = ui.visuals();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, visuals.extreme_bg_color);
    let duration = duration?;

    let position_x = position_to_x(rect, position, duration);
    let remaining_color = visuals.weak_text_color();
    if let Some(waveform) = waveform {
        let brightness = if visuals.dark_mode {
            1.0
        } else {
            WAVEFORM_LIGHT_MODE_BRIGHTNESS
        };
        painter.add(waveform_mesh(
            rect,
            &waveform.bins,
            position_x,
            &SpectralColorConfig {
                blend_secs: WAVEFORM_BLEND_RADIUS,
                brightness,
                ..waveform.color_config.clone()
            },
            remaining_color,
        ));
    } else {
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, remaining_color),
        );
    }
    for x in minute_marker_positions(rect, duration) {
        painter.vline(
            x,
            rect.top()..=rect.top() + MINUTE_MARKER_HEIGHT,
            Stroke::new(1.0, visuals.text_color()),
        );
    }
    painter.vline(
        position_x,
        rect.y_range(),
        Stroke::new(1.0, visuals.strong_text_color()),
    );

    if let Some(hover_pos) = response.hover_pos() {
        painter.vline(
            hover_pos.x,
            rect.y_range(),
            Stroke::new(1.0, visuals.warn_fg_color),
        );
        let hover_position = x_to_position(rect, hover_pos.x, duration);
        response
            .clone()
            .on_hover_text_at_pointer(format_duration(hover_position));
    }
    if !response.clicked() {
        return None;
    }
    let pointer_pos = response.interact_pointer_pos()?;
    Some(x_to_position(rect, pointer_pos.x, duration))
}

/// The horizontal positions of the minute markers.
///
/// Excludes both the start and the end of the track. Empty if the track is too
/// long for displaying distinguishable markers.
fn minute_marker_positions(rect: Rect, duration: Duration) -> impl Iterator<Item = f32> {
    MINUTE_MARKER_INTERVALS
        .into_iter()
        .map(|minutes| Duration::from_secs(60) * minutes)
        .find(|interval| {
            interval.div_duration_f32(duration) * rect.width() >= MINUTE_MARKER_MIN_DISTANCE
        })
        .into_iter()
        .flat_map(move |interval| {
            (1..)
                .map(move |index| interval * index)
                .take_while(move |position| *position < duration)
        })
        .map(move |position| position_to_x(rect, position, duration))
}

/// A filled shape with smooth color gradients.
///
/// The mono signal rises from the baseline at the bottom. Each column consists
/// of 2 vertices: top and bottom.
#[must_use]
fn waveform_mesh(
    rect: Rect,
    bins: &[FilteredWaveformBin],
    position_x: f32,
    color_config: &SpectralColorConfig,
    silence_color: Color32,
) -> Mesh {
    let num_columns = (rect.width() / WAVEFORM_COLUMN_DISTANCE) as usize;
    let columns = loudest_bins(bins, num_columns);
    let colors = blended_spectral_colors(
        columns.iter().map(FilteredWaveformBin::energy),
        WAVEFORM_BLEND_VALS_PER_SEC,
        color_config,
    );
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(2 * num_columns);
    mesh.reserve_triangles(2 * num_columns);
    for (index, (bin, color)) in columns.iter().zip(colors).enumerate() {
        let x = rect.left() + (index as f32 + 0.5) * WAVEFORM_COLUMN_DISTANCE;
        let height = (bin.all.energy * rect.height())
            // Display a thin line for silence.
            .max(1.0);
        let mut color = color.map_or(silence_color, color_from_rgb);
        if x < position_x {
            color = color.gamma_multiply(WAVEFORM_PLAYED_OPACITY);
        }
        let edge_color = color.gamma_multiply(WAVEFORM_EDGE_OPACITY);
        let top = mesh.vertices.len() as u32;
        mesh.colored_vertex(Pos2::new(x, rect.bottom() - height), edge_color);
        mesh.colored_vertex(Pos2::new(x, rect.bottom()), color);
        if index > 0 {
            // Connect with the previous column.
            mesh.add_triangle(top - 2, top - 1, top);
            mesh.add_triangle(top - 1, top, top + 1);
        }
    }
    mesh
}

/// All components are in the range `0..=1`.
#[must_use]
fn color_from_rgb((red, green, blue): (f32, f32, f32)) -> Color32 {
    let [red, green, blue] = [red, green, blue].map(|component| (component * 255.0).round() as u8);
    Color32::from_rgb(red, green, blue)
}

#[must_use]
fn position_to_x(rect: Rect, position: Duration, duration: Duration) -> f32 {
    let ratio = position.div_duration_f32(duration).min(1.0);
    rect.left() + ratio * rect.width()
}

#[must_use]
fn x_to_position(rect: Rect, x: f32, duration: Duration) -> Duration {
    let ratio = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    duration.mul_f32(ratio)
}

/// Formatted as `m:ss` or `h:mm:ss`.
#[must_use]
fn format_duration(duration: Duration) -> String {
    let secs = duration.as_secs();
    let (hours, mins, secs) = (secs / 3600, secs / 60 % 60, secs % 60);
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

#[cfg(test)]
mod tests;

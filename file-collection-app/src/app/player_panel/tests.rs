// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use audio_viz::{WaveformBin, WaveformFilter, WaveformFilterConfig};
use egui::{Panel, Pos2, RawInput};

use crate::{
    app::{Action, Message},
    player::Artwork,
    test_util::{click_events, message_channel, new_track_list_item},
};

use super::*;

const TRACK_ID: TrackId = 1;

const DURATION: Duration = Duration::from_secs(100);

fn bin(energy: f32, low: f32, mid: f32, high: f32) -> FilteredWaveformBin {
    let bin = |energy| WaveformBin { peak: 1.0, energy };
    FilteredWaveformBin {
        all: bin(energy),
        low: bin(low),
        mid: bin(mid),
        high: bin(high),
    }
}

fn color_config(brightness: f32) -> SpectralColorConfig {
    let filter = WaveformFilter::new(48_000.0, WaveformFilterConfig::default()).unwrap();
    SpectralColorConfig {
        brightness,
        ..SpectralColorConfig::for_filter(&filter)
    }
}

fn playback(num_tracks: usize) -> Playback {
    Playback {
        queue: (1..=num_tracks)
            .map(|number| QueuedTrack {
                file_path: PathBuf::from(format!("/does/not/exist/{number}.flac")),
                label: format!("Track {number}"),
            })
            .collect(),
        loaded: Some(LoadedTrack {
            id: TRACK_ID,
            load_state: LoadState::Loaded,
            is_playing: true,
            duration: Some(DURATION),
            waveform: Some(Waveform {
                bins: [0.0, 0.5, 1.0]
                    .map(|energy| bin(energy, 0.0, 0.0, 0.0))
                    .to_vec(),
                color_config: color_config(1.0),
                duration: DURATION,
            }),
            artwork_texture: None,
        }),
        ..Default::default()
    }
}

/// Click into the panel and return the resulting actions.
fn click(playback: &Playback, pos: Pos2) -> Vec<PlayerAction> {
    let ctx = Context::default();
    let (msg_tx, msg_rx) = message_channel(&ctx);
    // The panel reaches its final size after the first frame.
    for events in std::iter::once(vec![]).chain(click_events(pos)) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 60.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            Panel::bottom("player-panel").show(ui, |ui| {
                render_player_panel(ui, &msg_tx, playback, &[]);
            });
        });
        output.textures_delta.clear();
    }
    msg_rx
        .try_iter()
        .map(|msg| {
            let Message::Action(Action::Player(action)) = msg else {
                panic!("unexpected message: {msg:?}");
            };
            action
        })
        .collect()
}

fn click_waveform(playback: &Playback, x: f32) -> Option<Duration> {
    let mut actions = click(playback, Pos2::new(x, 30.0));
    assert!(actions.len() <= 1, "{actions:?}");
    actions.pop().map(|action| {
        let PlayerAction::Seek(position) = action else {
            panic!("unexpected action: {action:?}");
        };
        position
    })
}

#[test]
fn clicking_the_waveform_jumps_to_the_position() {
    let playback = playback(1);
    let left = click_waveform(&playback, 450.0).unwrap();
    let right = click_waveform(&playback, 650.0).unwrap();
    assert!(Duration::ZERO < left && left < right && right < DURATION);
}

#[test]
fn clicking_the_waveform_without_a_loaded_track_has_no_effect() {
    assert_eq!(None, click_waveform(&Playback::default(), 550.0));
}

#[test]
fn waveform_positions() {
    let rect = Rect::from_min_size(Pos2::new(100.0, 0.0), Vec2::new(200.0, 40.0));
    assert_eq!(Duration::ZERO, x_to_position(rect, 90.0, DURATION));
    assert_eq!(DURATION / 4, x_to_position(rect, 150.0, DURATION));
    assert_eq!(DURATION, x_to_position(rect, 310.0, DURATION));
    assert!((position_to_x(rect, DURATION / 4, DURATION) - 150.0).abs() < 1e-3);
    assert!((position_to_x(rect, DURATION * 2, DURATION) - 300.0).abs() < 1e-3);
}

#[test]
fn minute_markers() {
    let rect = Rect::from_min_size(Pos2::new(100.0, 0.0), Vec2::new(240.0, 40.0));
    let markers = |mins: f32| {
        minute_marker_positions(rect, Duration::from_secs_f32(mins * 60.0))
            .map(|x| x.round() as u32)
            .collect::<Vec<_>>()
    };
    assert_eq!(Vec::<u32>::new(), markers(0.5));
    // Excluding the start and the end
    assert_eq!(Vec::<u32>::new(), markers(1.0));
    assert_eq!(vec![160, 220, 280], markers(4.0));
    assert_eq!(vec![196, 292], markers(2.5));
    // Every 5 minutes, because the markers would be too close otherwise.
    assert_eq!(vec![130, 160, 190, 220, 250, 280, 310], markers(40.0));
    // Far too long
    assert_eq!(Vec::<u32>::new(), markers(1_000_000.0));
}

#[test]
fn mesh_of_waveform() {
    let rect = Rect::from_min_size(Pos2::new(10.0, 0.0), Vec2::new(100.0, 40.0));
    for bins in [vec![], vec![bin(1.0, 0.5, 0.2, 0.1); 3]] {
        let mesh = waveform_mesh(rect, &bins, 50.0, &color_config(1.0), Color32::GRAY);
        assert!(mesh.is_valid());
        assert_eq!(2 * 100, mesh.vertices.len());
        assert_eq!(2 * 99, mesh.indices.len() / 3);
        let bounds = mesh.calc_bounds();
        assert!(rect.contains_rect(bounds));
        // Rises from the bottom, up to the full height.
        assert_eq!(rect.bottom(), bounds.bottom());
        let expected_height = if bins.is_empty() { 1.0 } else { rect.height() };
        assert_eq!(expected_height, bounds.height());
    }
}

#[test]
fn colors_of_waveform() {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(10.0, 40.0));
    // The color at the bottom of the first column
    let color = |bin, position_x, brightness| {
        waveform_mesh(
            rect,
            &[bin],
            position_x,
            &color_config(brightness),
            Color32::GRAY,
        )
        .vertices[1]
            .color
    };
    let low = color(bin(1.0, 0.5, 0.0, 0.0), 0.0, 1.0);
    assert!(low.r() == 255 && low.g() < 64 && low.b() < 64, "{low:?}");
    let high = color(bin(1.0, 0.0, 0.0, 0.5), 0.0, 1.0);
    assert!(
        high.r() < 64 && high.g() < 128 && high.b() == 255,
        "{high:?}"
    );
    let darker = color(bin(1.0, 0.5, 0.0, 0.0), 0.0, 0.5);
    assert!(darker.r().abs_diff(128) <= 1, "{darker:?}");
    // Silence
    assert_eq!(Color32::GRAY, color(bin(0.0, 0.0, 0.0, 0.0), 0.0, 1.0));
    // The part that has already been played is dimmed.
    assert!(color(bin(1.0, 0.5, 0.0, 0.0), 5.0, 1.0).a() < 255);
}

#[test]
fn durations() {
    assert_eq!("0:00", format_duration(Duration::from_millis(999)));
    assert_eq!("12:05", format_duration(Duration::from_secs(725)));
    assert_eq!("1:00:01", format_duration(Duration::from_secs(3601)));
}

#[test]
fn continues_with_the_next_track_in_the_queue() {
    let (msg_tx, _msg_rx) = message_channel(&Context::default());
    let finished = |track_id| Event {
        track_id,
        kind: EventKind::Finished,
    };
    let mut playback = playback(2);

    // Events of previous tracks are ignored.
    playback.on_event(&Context::default(), &msg_tx, finished(TRACK_ID + 1));
    assert_eq!(0, playback.queue_index);

    playback.on_event(&Context::default(), &msg_tx, finished(TRACK_ID));
    assert_eq!(1, playback.queue_index);
    assert!(playback.is_playing());

    // Stops after the last track.
    let track_id = playback.loaded.as_ref().unwrap().id;
    playback.on_event(&Context::default(), &msg_tx, finished(track_id));
    assert_eq!(1, playback.queue_index);
    assert!(!playback.is_playing());
}

#[test]
fn skipping_backwards() {
    let ctx = Context::default();
    let (msg_tx, msg_rx) = message_channel(&ctx);
    // Loading fails, because the file does not exist. Waiting for this event
    // ensures that the audio thread does not reset the position afterwards.
    let load = |playback: &mut Playback, queue_index| {
        playback.load(&msg_tx, queue_index);
        msg_rx.recv().unwrap();
    };
    let later = RESTART_THRESHOLD + Duration::from_secs(1);

    // A single track is restarted, regardless of the position.
    let mut single = playback(1);
    load(&mut single, 0);
    for position in [Duration::from_secs(1), later] {
        assert!(single.seek(position));
        assert!(single.skip_to_previous(&msg_tx));
        assert_eq!(Duration::ZERO, single.position());
    }

    let mut multiple = playback(2);
    load(&mut multiple, 1);
    assert!(multiple.seek(later));
    assert!(multiple.skip_to_previous(&msg_tx));
    assert_eq!(1, multiple.queue_index);
    assert_eq!(Duration::ZERO, multiple.position());

    // Shortly after the beginning.
    assert!(multiple.skip_to_previous(&msg_tx));
    assert_eq!(0, multiple.queue_index);
}

#[test]
fn failure_pauses_the_playback() {
    let (msg_tx, _msg_rx) = message_channel(&Context::default());
    let mut playback = playback(2);
    playback.on_event(
        &Context::default(),
        &msg_tx,
        Event {
            track_id: TRACK_ID,
            kind: EventKind::Failed("error".to_owned()),
        },
    );
    assert!(!playback.is_playing());
    assert_eq!(Some("error"), playback.last_error.as_deref());
}

#[test]
fn rendering_with_artwork() {
    let ctx = Context::default();
    let (msg_tx, _msg_rx) = message_channel(&ctx);
    let mut playback = playback(1);
    playback.on_event(
        &ctx,
        &msg_tx,
        Event {
            track_id: TRACK_ID,
            kind: EventKind::ArtworkLoaded(Artwork {
                width: 4,
                height: 2,
                rgba: vec![255; 4 * 2 * 4],
            }),
        },
    );
    let loaded = playback.loaded.as_ref().unwrap();
    assert!(loaded.artwork_texture.is_some());
    // Rendering must not panic and the waveform remains clickable.
    assert!(click_waveform(&playback, 650.0).is_some());
}

#[test]
fn tracks_are_queued_in_the_order_of_selection() {
    let ctx = Context::default();
    let track_list = ["first", "second", "third", "without file"].map(|title| {
        let mut item = new_track_list_item(&ctx, title);
        if title != "without file" {
            // On Windows only URLs with a drive letter can be converted into a file path.
            item.content_url = Some("file:///C:/music/track.flac".parse().unwrap());
        }
        item
    });
    // Selected from bottom to top.
    let track_uids = track_list
        .iter()
        .rev()
        .filter(|item| item.title.as_deref() != Some("second"))
        .map(|item| item.entity_uid.clone())
        .collect::<Vec<_>>();
    let labels = playable_tracks(&track_list, &track_uids)
        .into_iter()
        .map(|track| track.label)
        .collect::<Vec<_>>();
    assert_eq!(vec!["third", "first"], labels);
}

#[test]
fn playing_after_loading_failed_loads_the_file_again() {
    let ctx = Context::default();
    let (msg_tx, _msg_rx) = message_channel(&ctx);
    let failed = |track_id| Event {
        track_id,
        kind: EventKind::Failed("error".to_owned()),
    };
    let mut playback = playback(1);
    playback.load(&msg_tx, 0);
    let failed_id = playback.loaded.as_ref().unwrap().id;
    playback.on_event(&ctx, &msg_tx, failed(failed_id));
    assert!(!playback.is_playing());

    assert!(playback.toggle_playing(&msg_tx));
    assert!(playback.is_playing());
    assert_eq!(None, playback.last_error);
    let retried_id = playback.loaded.as_ref().unwrap().id;
    assert_ne!(failed_id, retried_id);

    // The failure is reported again.
    playback.on_event(&ctx, &msg_tx, failed(retried_id));
    assert!(!playback.is_playing());
    assert!(playback.last_error.is_some());
}

#[test]
fn playing_after_playback_failed_continues_with_the_loaded_file() {
    let ctx = Context::default();
    let (msg_tx, _msg_rx) = message_channel(&ctx);
    let mut playback = playback(1);
    playback.on_event(
        &ctx,
        &msg_tx,
        Event {
            track_id: TRACK_ID,
            kind: EventKind::Failed("error".to_owned()),
        },
    );
    assert_eq!(
        LoadState::Loaded,
        playback.loaded.as_ref().unwrap().load_state
    );
}

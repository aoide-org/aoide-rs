// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use egui::{Panel, Pos2, RawInput};

use crate::{
    app::{Action, Message},
    player::Artwork,
    test_util::{click_events, message_channel, new_track_list_item},
};

use super::*;

const TRACK_ID: TrackId = 1;

const DURATION: Duration = Duration::from_secs(100);

fn bins(levels: &[f32]) -> Vec<WaveformBin> {
    levels
        .iter()
        .map(|&level| WaveformBin {
            level,
            ..Default::default()
        })
        .collect()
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
            is_playing: true,
            duration: Some(DURATION),
            waveform: Some(Waveform {
                bins: bins(&[0.0, 0.5, 1.0]),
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
fn columns_cover_all_bins() {
    let bins = bins(&[0.1, 0.9, 0.3, 0.2]);
    let column_level = |bins, index, num_columns| loudest_bin(bins, index, num_columns).level;
    assert_eq!(0.9, column_level(&bins, 0, 2));
    assert_eq!(0.3, column_level(&bins, 1, 2));
    // More columns than bins.
    assert_eq!(0.1, column_level(&bins, 0, 8));
    assert_eq!(0.2, column_level(&bins, 7, 8));
    assert_eq!(0.0, column_level(&[], 0, 8));
}

fn bin(low: f32, mid: f32, high: f32) -> WaveformBin {
    WaveformBin {
        level: 1.0,
        bands: Bands { low, mid, high },
    }
}

#[test]
fn colors_of_frequency_bands() {
    let color = |bin| blended_color(&[bin], 0, 1.0);
    assert_eq!(None, color(bin(0.0, 0.0, 0.0)));
    // Independent of the absolute values.
    assert_eq!(color(bin(0.1, 0.0, 0.0)), color(bin(0.5, 0.0, 0.0)));
    let low = color(bin(0.5, 0.0, 0.0)).unwrap();
    assert!(low.r() == 255 && low.g() < 64 && low.b() < 64, "{low:?}");
    let high = color(bin(0.0, 0.0, 0.5)).unwrap();
    assert!(
        high.r() < 64 && high.g() < 128 && high.b() == 255,
        "{high:?}"
    );
    let mixed = color(bin(0.5, 0.5, 0.0)).unwrap();
    assert!(
        mixed.r() > 200 && mixed.g() > 150 && mixed.b() < 120,
        "{mixed:?}"
    );
    let darker = blended_color(&[bin(0.1, 0.0, 0.0)], 0, 0.5).unwrap();
    assert_eq!(128, darker.r());
}

#[test]
fn colors_of_adjacent_columns_are_blended() {
    let mut columns = vec![bin(0.5, 0.0, 0.0); 20];
    columns.extend([bin(0.0, 0.0, 0.5); 20]);
    let color = |index| blended_color(&columns, index, 1.0).unwrap();
    assert_eq!(color(0), color(1));
    assert_eq!(color(38), color(39));
    assert_ne!(color(0), color(39));
    // Gradual transition from low to high.
    for index in 0..39 {
        let (left, right) = (color(index), color(index + 1));
        assert!(left.r() >= right.r() && left.b() <= right.b());
    }
    assert!(color(19).r().abs_diff(color(20).r()) < 64);
}

#[test]
fn mesh_of_waveform() {
    let rect = Rect::from_min_size(Pos2::new(10.0, 0.0), Vec2::new(100.0, 40.0));
    for bins in [vec![], vec![bin(0.5, 0.2, 0.1); 3]] {
        let mesh = waveform_mesh(rect, &bins, 50.0, 1.0, Color32::GRAY);
        assert!(mesh.is_valid());
        assert_eq!(3 * 100, mesh.vertices.len());
        assert_eq!(4 * 99, mesh.indices.len() / 3);
        assert!(rect.contains_rect(mesh.calc_bounds()));
    }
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
            item.content_url = Some("file:///music/track.flac".parse().unwrap());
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

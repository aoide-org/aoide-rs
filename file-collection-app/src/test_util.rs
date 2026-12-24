// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fixtures for tests on a real database with real files and for headless UI tests.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc},
};

use egui::{ColorImage, Context, Event, Modifiers, PointerButton, Pos2, TextureOptions};
use url::Url;

use aoide::{
    EntityUid, TrackUid, api::media::SyncMode,
    backend_embedded::media::predefined_import_track_config, media::content::ContentPath,
    repo::track::ReplaceMode, usecases::track::import_and_replace::Params, util::fs::DirPath,
};

use crate::{
    app::{Message, MessageSender},
    library::{Library, settings, ui::TrackListItem},
};

/// A temporary directory with a music directory and a config directory.
///
/// Removed when dropped.
pub(crate) struct TestDir(PathBuf);

impl TestDir {
    /// The music directory contains copies of an empty FLAC file.
    ///
    /// The name must be unique among all tests.
    pub(crate) fn new(name: &str, track_file_names: &[&str]) -> Self {
        let path =
            std::env::temp_dir().join(format!("aoide_test_{pid}_{name}", pid = std::process::id()));
        drop(fs::remove_dir_all(&path));
        fs::create_dir_all(path.join("music")).unwrap();
        fs::create_dir_all(path.join("config")).unwrap();
        let asset = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/media-file/tests/assets/empty.flac");
        for file_name in track_file_names {
            fs::copy(&asset, path.join("music").join(file_name)).unwrap();
        }
        Self(path)
    }

    pub(crate) fn config_dir(&self) -> PathBuf {
        self.0.join("config")
    }

    pub(crate) fn music_file(&self, file_name: &str) -> PathBuf {
        self.0.join("music").join(file_name)
    }

    /// A new database for the music directory.
    pub(crate) fn settings(&self) -> settings::State {
        settings::State {
            database_url: Some(Url::from_file_path(self.0.join("aoide.sqlite")).unwrap()),
            music_dir: Some(DirPath::from_owned(self.0.join("music"))),
            collection_kind: None,
        }
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

/// Import files of the music directory into the current collection.
///
/// Returns the tracks in the order of the file names.
pub(crate) fn import_track_files(
    rt: &tokio::runtime::Runtime,
    library: &Library,
    file_names: &[&str],
) -> Vec<TrackUid> {
    let db_gatekeeper = library.env().db_gatekeeper();
    let collection_uid = library
        .read_collection_state()
        .entity_uid()
        .cloned()
        .unwrap();
    let outcome = rt
        .block_on(
            aoide::backend_embedded::track::import_and_replace_many_by_local_file_path(
                db_gatekeeper,
                collection_uid.clone(),
                Params {
                    sync_mode: SyncMode::Once,
                    import_config: predefined_import_track_config(),
                    replace_mode: ReplaceMode::UpdateOrCreate,
                },
                file_names
                    .iter()
                    .map(|file_name| ContentPath::from(file_name.to_string()))
                    .collect::<Vec<_>>(),
                Some(file_names.len()),
                |track| track,
                Arc::new(AtomicBool::new(false)),
            ),
        )
        .unwrap();
    assert_eq!(
        file_names.len(),
        outcome.summary.created.len(),
        "{outcome:?}"
    );
    let tracks = rt
        .block_on(aoide::backend_embedded::track::search(
            db_gatekeeper,
            collection_uid,
            Default::default(),
            Default::default(),
        ))
        .unwrap();
    file_names
        .iter()
        .map(|file_name| {
            tracks
                .iter()
                .find(|track| {
                    track.body.track.media_source.content.link.path.as_str() == *file_name
                })
                .unwrap()
                .hdr
                .uid
                .clone()
        })
        .collect()
}

/// Receive the messages that are sent while rendering.
pub(crate) fn message_channel(ctx: &Context) -> (MessageSender, mpsc::Receiver<Message>) {
    let (msg_tx, msg_rx) = mpsc::channel();
    (MessageSender::new(ctx.clone(), msg_tx), msg_rx)
}

/// The events for clicking at a position, separated by frames.
pub(crate) fn click_events(pos: Pos2) -> Vec<Vec<Event>> {
    let pointer_button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    vec![
        vec![Event::PointerMoved(pos)],
        vec![pointer_button(true)],
        vec![pointer_button(false)],
    ]
}

/// A track with only a title.
pub(crate) fn new_track_list_item(ctx: &Context, title: &str) -> TrackListItem {
    TrackListItem {
        entity_uid: TrackUid::from_untyped(EntityUid::random()),
        content_url: None,
        is_synchronized: true,
        artist: None,
        title: Some(title.to_owned()),
        album_artist: None,
        album_title: None,
        album_subtitle: None,
        copyright: None,
        advisory_rating: None,
        grouping: None,
        comment: None,
        genres: Vec::new(),
        tags: Vec::new(),
        year: None,
        bpm: None,
        key: None,
        artwork_thumbnail_texture: ctx.load_texture(
            "",
            ColorImage::filled([4, 4], egui::Color32::BLACK),
            TextureOptions::LINEAR,
        ),
    }
}

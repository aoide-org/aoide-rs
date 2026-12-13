// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fixtures for tests on a real database with real files.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use url::Url;

use aoide::{
    TrackUid, api::media::SyncMode, backend_embedded::media::predefined_import_track_config,
    media::content::ContentPath, repo::track::ReplaceMode,
    usecases::track::import_and_replace::Params, util::fs::DirPath,
};

use crate::library::{Library, settings};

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

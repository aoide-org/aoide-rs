// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use aoide::desktop_app::Environment;

use crate::test_util::TestDir;

use super::*;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Search all tracks and return the number of results.
async fn search_all_tracks(
    dir: &TestDir,
    settings: library::settings::State,
) -> anyhow::Result<usize> {
    let env = Environment::commission(&settings.create_database_config().unwrap()).unwrap();
    let library = Library::new(env, settings);
    let rt = tokio::runtime::Handle::current();
    library.spawn_background_tasks(&rt, dir.config_dir());
    let mut count = 0;
    tokio::time::timeout(
        TIMEOUT,
        search_tracks_headless(&library, &rt, Default::default(), |fetched| {
            count += fetched.len();
        }),
    )
    .await
    .expect("finishes in time")
    .map(|()| count)
}

#[tokio::test(flavor = "multi_thread")]
async fn headless_search_fails_without_music_directory() {
    let dir = TestDir::new("headless_search_fails_without_music_directory", &[]);
    let settings = library::settings::State {
        music_dir: None,
        ..dir.settings()
    };
    assert!(search_all_tracks(&dir, settings).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn headless_search_finishes_with_an_empty_collection() {
    let dir = TestDir::new("headless_search_finishes_with_an_empty_collection", &[]);
    assert_eq!(0, search_all_tracks(&dir, dir.settings()).await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn synchronizing_a_subdirectory_only_finds_unsynchronized_tracks_within() {
    use std::sync::{Arc, atomic::AtomicBool};

    use aoide::{
        Collection,
        api::media::SyncMode,
        backend_embedded::{
            batch::{synchronize_collection_vfs as sync, update_tracks::update_tracks},
            media::predefined_import_track_config,
        },
        collection::MediaSourceConfig,
        media::content::{ContentPathConfig, VirtualFilePathConfig},
    };

    let dir = TestDir::new("synchronizing_a_subdirectory", &["track.flac"]);
    std::fs::create_dir(dir.music_file("sub")).unwrap();
    std::fs::copy(
        dir.music_file("track.flac"),
        dir.music_file("sub/track.flac"),
    )
    .unwrap();
    let dir_url = |path| BaseUrl::new(Url::from_directory_path(path).unwrap());
    let env = Environment::commission(&dir.settings().create_database_config().unwrap()).unwrap();
    let db_gatekeeper = env.db_gatekeeper();
    let collection_uid = aoide::backend_embedded::collection::create(
        db_gatekeeper,
        Collection {
            title: "Test".into(),
            notes: None,
            kind: None,
            color: None,
            media_source_config: MediaSourceConfig {
                content_path: ContentPathConfig::VirtualFilePath(VirtualFilePathConfig {
                    root_url: dir_url(dir.music_file("")),
                    excluded_paths: Vec::new(),
                }),
            },
        },
    )
    .await
    .unwrap()
    .hdr
    .uid
    .clone();
    let find_unsynchronized = async |root_url| {
        let params = sync::Params {
            root_url,
            max_depth: None,
            sync_mode: SyncMode::Modified,
            import_track_config: predefined_import_track_config(),
            untracked_media_sources: sync::UntrackedMediaSources::Keep,
            orphaned_media_sources: sync::OrphanedMediaSources::Keep,
            untracked_files: sync::UntrackedFiles::Skip,
            unsynchronized_tracks: sync::UnsynchronizedTracks::Find,
        };
        sync::synchronize_collection_vfs(
            db_gatekeeper,
            collection_uid.clone(),
            params,
            std::convert::identity,
            |_| {},
            Arc::new(AtomicBool::new(false)),
        )
        .await
        .unwrap()
        .find_unsynchronized_tracks
        .unwrap()
    };
    assert!(find_unsynchronized(None).await.is_empty());

    let tracks = aoide::backend_embedded::track::search(
        db_gatekeeper,
        collection_uid.clone(),
        Default::default(),
        Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(2, tracks.len());
    let outcome = update_tracks(
        db_gatekeeper,
        collection_uid.clone(),
        tracks.iter().map(|track| track.hdr.uid.clone()).collect(),
        |track| {
            track.set_track_title("Edited".to_owned());
        },
        None,
        |_| {},
        Arc::new(AtomicBool::new(false)),
    )
    .await
    .unwrap();
    assert_eq!(2, outcome.updated.len());

    assert_eq!(2, find_unsynchronized(None).await.len());
    let unsynchronized = find_unsynchronized(Some(dir_url(dir.music_file("sub")))).await;
    assert_eq!(1, unsynchronized.len());
    assert_eq!(
        "sub/track.flac",
        unsynchronized[0].body.content_link.path.as_str()
    );
}

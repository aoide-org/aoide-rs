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

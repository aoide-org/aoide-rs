// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Runs on a real database with an imported file.

use std::time::{Duration, Instant};

use aoide::EntityUid;

use crate::{
    library::Library,
    test_util::{TestDir, import_track_files},
};

use super::*;

const TIMEOUT: Duration = Duration::from_secs(10);

const TRACK_FILE_NAMES: [&str; 2] = ["track1.flac", "track2.flac"];

struct Fixture {
    // Dropped before the directory.
    library: Library,
    rt: tokio::runtime::Runtime,
    collection_uid: CollectionUid,
    /// In the order of [`TRACK_FILE_NAMES`].
    track_uids: [TrackUid; 2],
    _dir: TestDir,
}

impl Fixture {
    /// A collection with two tracks.
    fn new(test_name: &str) -> Self {
        let dir = TestDir::new(&format!("playlist_{test_name}"), &TRACK_FILE_NAMES);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let settings = dir.settings();
        let env = Environment::commission(&settings.create_database_config().unwrap()).unwrap();
        let library = Library::new(env, settings);
        {
            let _enter = rt.enter();
            library.spawn_background_tasks(rt.handle(), dir.config_dir());
        }
        let started = Instant::now();
        let collection_uid = loop {
            if let Some(collection_uid) = {
                let state = library.read_collection_state();
                state
                    .is_ready()
                    .then(|| state.entity_uid().cloned())
                    .flatten()
            } {
                break collection_uid;
            }
            assert!(started.elapsed() < TIMEOUT, "collection is not ready");
            std::thread::sleep(Duration::from_millis(10));
        };
        let track_uids = import_track_files(&rt, &library, &TRACK_FILE_NAMES)
            .try_into()
            .unwrap();
        Self {
            library,
            rt,
            collection_uid,
            track_uids,
            _dir: dir,
        }
    }

    fn run(
        &self,
        operation: Operation,
        selected_uid: Option<PlaylistUid>,
    ) -> (Option<String>, Snapshot) {
        let outcome = self.rt.block_on(run_task(
            self.library.env(),
            1,
            self.collection_uid.clone(),
            operation,
            selected_uid,
        ));
        assert_eq!(self.collection_uid, outcome.collection_uid);
        (outcome.operation_error, outcome.snapshot.unwrap())
    }

    /// Succeeds and returns the selected playlist.
    fn run_ok(&self, operation: Operation, selected_uid: Option<PlaylistUid>) -> LoadedPlaylist {
        let (operation_error, snapshot) = self.run(operation, selected_uid);
        assert_eq!(None, operation_error);
        snapshot.selected.unwrap()
    }

    fn patch(&self, selected: &LoadedPlaylist, edit: EntriesEdit) -> LoadedPlaylist {
        self.run_ok(
            Operation::PatchEntries {
                entity_header: selected.entity.hdr.clone(),
                edit,
            },
            Some(selected.entity.hdr.uid.clone()),
        )
    }
}

fn entry_track_uids(playlist: &LoadedPlaylist) -> Vec<Option<&TrackUid>> {
    playlist.entries().iter().map(entry_track_uid).collect()
}

#[test]
fn created_playlists_are_selected_and_ordered_by_title() {
    let fixture = Fixture::new("created_playlists_are_selected_and_ordered_by_title");
    let (_, snapshot) = fixture.run(Operation::Reload, None);
    assert!(snapshot.playlists.is_empty());
    assert!(snapshot.selected.is_none());

    let b = fixture.run_ok(Operation::Create(new_playlist("B".to_owned())), None);
    assert_eq!("B", b.entity.body.playlist.title);
    assert_eq!(b.entries(), []);

    let (operation_error, snapshot) = fixture.run(
        Operation::Create(new_playlist("a".to_owned())),
        Some(b.entity.hdr.uid.clone()),
    );
    assert_eq!(None, operation_error);
    let titles: Vec<_> = snapshot
        .playlists
        .iter()
        .map(|playlist| playlist.entity.body.title.as_str())
        .collect();
    assert_eq!(vec!["a", "B"], titles);
    assert_eq!("a", snapshot.selected.unwrap().entity.body.playlist.title);
}

#[test]
fn edit_entries() {
    let fixture = Fixture::new("edit_entries");
    let [t1, t2] = fixture.track_uids.clone();
    let playlist = fixture.run_ok(Operation::Create(new_playlist("Playlist".to_owned())), None);

    let playlist = fixture.patch(&playlist, EntriesEdit::Append(vec![t1.clone(), t2.clone()]));
    let playlist = fixture.patch(&playlist, EntriesEdit::Append(vec![t1.clone()]));
    assert_eq!(
        vec![Some(&t1), Some(&t2), Some(&t1)],
        entry_track_uids(&playlist)
    );
    // Each track is labeled only once.
    assert_eq!(2, playlist.track_labels.len());
    assert!(playlist.track_labels.contains_key(&t1));
    assert!(playlist.track_labels.contains_key(&t2));

    let playlist = fixture.patch(
        &playlist,
        EntriesEdit::Move {
            range: 1..2,
            delta: -1,
        },
    );
    assert_eq!(
        vec![Some(&t2), Some(&t1), Some(&t1)],
        entry_track_uids(&playlist)
    );
    let playlist = fixture.patch(
        &playlist,
        EntriesEdit::Move {
            range: 0..1,
            delta: 2,
        },
    );
    assert_eq!(
        vec![Some(&t1), Some(&t1), Some(&t2)],
        entry_track_uids(&playlist)
    );

    let playlist = fixture.patch(&playlist, EntriesEdit::Reverse);
    assert_eq!(
        vec![Some(&t2), Some(&t1), Some(&t1)],
        entry_track_uids(&playlist)
    );

    let playlist = fixture.patch(&playlist, EntriesEdit::Remove(1..3));
    assert_eq!(vec![Some(&t2)], entry_track_uids(&playlist));

    let playlist = fixture.patch(
        &playlist,
        EntriesEdit::Insert {
            before: 0,
            track_uids: vec![t1.clone(), t1.clone()],
        },
    );
    assert_eq!(
        vec![Some(&t1), Some(&t1), Some(&t2)],
        entry_track_uids(&playlist)
    );
    let playlist = fixture.patch(
        &playlist,
        EntriesEdit::Insert {
            before: 2,
            track_uids: vec![t2.clone()],
        },
    );
    assert_eq!(
        vec![Some(&t1), Some(&t1), Some(&t2), Some(&t2)],
        entry_track_uids(&playlist)
    );
    // At the end.
    let playlist = fixture.patch(
        &playlist,
        EntriesEdit::Insert {
            before: 4,
            track_uids: vec![t1.clone()],
        },
    );
    assert_eq!(
        vec![Some(&t1), Some(&t1), Some(&t2), Some(&t2), Some(&t1)],
        entry_track_uids(&playlist)
    );
}

#[test]
fn unknown_tracks_are_rejected() {
    let fixture = Fixture::new("unknown_tracks_are_rejected");
    let playlist = fixture.run_ok(Operation::Create(new_playlist("Playlist".to_owned())), None);
    let unknown_uid = TrackUid::from_untyped(EntityUid::random());
    let (operation_error, snapshot) = fixture.run(
        Operation::PatchEntries {
            entity_header: playlist.entity.hdr.clone(),
            edit: EntriesEdit::Append(vec![fixture.track_uids[0].clone(), unknown_uid]),
        },
        Some(playlist.entity.hdr.uid.clone()),
    );
    assert!(operation_error.is_some());
    // Nothing has been added.
    assert_eq!(snapshot.selected.unwrap().entries(), []);
}

#[test]
fn update_and_purge() {
    let fixture = Fixture::new("update_and_purge");
    let playlist = fixture.run_ok(Operation::Create(new_playlist("Playlist".to_owned())), None);
    let uid = playlist.entity.hdr.uid.clone();
    let outdated_header = playlist.entity.hdr.clone();

    let mut modified = playlist.entity.body.playlist.clone();
    modified.title = "Renamed".to_owned();
    modified.notes = Some("Notes".to_owned());
    let renamed = fixture.run_ok(
        Operation::Update {
            entity_header: playlist.entity.hdr.clone(),
            playlist: modified,
        },
        Some(uid.clone()),
    );
    assert_eq!("Renamed", renamed.entity.body.playlist.title);
    assert_eq!(Some("Notes"), renamed.entity.body.playlist.notes.as_deref());

    // Concurrent modifications are rejected, but the playlists are reloaded.
    let (operation_error, snapshot) = fixture.run(
        Operation::PatchEntries {
            entity_header: outdated_header,
            edit: EntriesEdit::Append(vec![fixture.track_uids[0].clone()]),
        },
        Some(uid.clone()),
    );
    assert!(operation_error.is_some());
    assert_eq!(snapshot.selected.unwrap().entries(), []);

    let (operation_error, snapshot) = fixture.run(Operation::Purge(uid.clone()), Some(uid));
    assert_eq!(None, operation_error);
    assert!(snapshot.playlists.is_empty());
    assert!(snapshot.selected.is_none());
}

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Playlists of the current collection.
//!
//! Every operation is executed by a background task that reloads all
//! playlists and the selected playlist afterwards. The results are
//! emitted as a single [`Event::PlaylistTaskFinished`](super::Event::PlaylistTaskFinished).

use std::{borrow::Cow, collections::HashMap, ops::Range};

use aoide::{
    CollectionUid, TrackUid,
    api::playlist::EntityWithEntriesSummary,
    backend_embedded,
    desktop_app::Environment,
    playlist::{
        EntityHeader, EntityUid as PlaylistUid, EntityWithEntries, Entry, Flags, Item, Playlist,
        TrackItem,
    },
    usecases::playlist::{CollectionFilter, entries::PatchOperation},
};
use itertools::Itertools as _;

use super::ui::TrackLabel;

pub type PlaylistSummary = EntityWithEntriesSummary;

/// A playlist with all entries and the labels of their tracks.
#[derive(Debug)]
pub struct LoadedPlaylist {
    pub entity: EntityWithEntries,
    /// The display labels of the tracks that are referenced by the entries.
    ///
    /// Tracks that do not exist (anymore) are missing.
    pub track_labels: HashMap<TrackUid, String>,
}

impl LoadedPlaylist {
    #[must_use]
    pub const fn entries(&self) -> &[Entry] {
        self.entity.raw.body.entries.as_slice()
    }
}

/// A new, unlocked playlist without any optional properties.
#[must_use]
pub const fn new_playlist(title: String) -> Playlist {
    Playlist {
        title,
        kind: None,
        notes: None,
        color: None,
        time_zone: None,
        flags: Flags::empty(),
    }
}

#[must_use]
pub const fn track_entry(uid: TrackUid, added_ts: jiff::Timestamp) -> Entry {
    Entry {
        added_ts,
        title: None,
        notes: None,
        item: Item::Track(TrackItem { uid }),
    }
}

/// New entries for tracks, added at the same time.
#[must_use]
fn track_entries(track_uids: Vec<TrackUid>) -> Vec<Entry> {
    let added_ts = jiff::Timestamp::now();
    track_uids
        .into_iter()
        .map(|uid| track_entry(uid, added_ts))
        .collect()
}

/// The referenced track, if any.
#[must_use]
pub const fn entry_track_uid(entry: &Entry) -> Option<&TrackUid> {
    match &entry.item {
        Item::Track(TrackItem { uid }) => Some(uid),
        Item::Separator(_) => None,
    }
}

/// Modify the entries of a playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntriesEdit {
    Append(Vec<TrackUid>),
    /// Insert tracks before an existing entry.
    Insert {
        before: usize,
        track_uids: Vec<TrackUid>,
    },
    Remove(Range<usize>),
    /// Move a range of entries up (negative) or down (positive).
    Move {
        range: Range<usize>,
        delta: isize,
    },
    Reverse,
    Shuffle,
}

impl EntriesEdit {
    #[must_use]
    fn into_patch_operation(self) -> PatchOperation {
        match self {
            Self::Append(track_uids) => PatchOperation::Append {
                entries: track_entries(track_uids),
            },
            Self::Insert { before, track_uids } => PatchOperation::Insert {
                before,
                entries: track_entries(track_uids),
            },
            Self::Remove(range) => PatchOperation::Remove { range },
            Self::Move { range, delta } => PatchOperation::Move { range, delta },
            Self::Reverse => PatchOperation::ReverseAll,
            Self::Shuffle => PatchOperation::ShuffleAll,
        }
    }
}

#[derive(Debug)]
pub enum Operation {
    /// Only reload.
    Reload,
    /// Create and select a new playlist.
    Create(Playlist),
    /// Modify the properties of a playlist.
    Update {
        entity_header: EntityHeader,
        playlist: Playlist,
    },
    /// Delete a playlist with all entries.
    Purge(PlaylistUid),
    PatchEntries {
        entity_header: EntityHeader,
        edit: EntriesEdit,
    },
}

/// The playlists after an operation.
#[derive(Debug)]
pub struct Snapshot {
    /// Ordered by title.
    pub playlists: Vec<PlaylistSummary>,
    pub selected: Option<LoadedPlaylist>,
}

#[derive(Debug)]
pub struct Outcome {
    /// The id of the request that has been passed to the task.
    pub request_id: u64,
    pub collection_uid: CollectionUid,
    /// The error of the operation, if failed.
    ///
    /// The playlists are reloaded nevertheless.
    pub operation_error: Option<String>,
    pub snapshot: Result<Snapshot, String>,
}

/// Execute the operation and reload the playlists afterwards.
pub(super) async fn run_task(
    env: &Environment,
    request_id: u64,
    collection_uid: CollectionUid,
    operation: Operation,
    selected_uid: Option<PlaylistUid>,
) -> Outcome {
    let (operation_result, selected_uid) =
        execute_operation(env, &collection_uid, operation, selected_uid).await;
    let operation_error = operation_result.err().map(|err| {
        log::warn!("Playlist operation failed: {err:#}");
        format!("{err:#}")
    });
    let snapshot = load_snapshot(env, collection_uid.clone(), selected_uid)
        .await
        .map_err(|err| {
            log::warn!("Failed to load playlists: {err:#}");
            format!("Failed to load playlists: {err:#}")
        });
    Outcome {
        request_id,
        collection_uid,
        operation_error,
        snapshot,
    }
}

/// Returns the playlist that should be selected afterwards.
async fn execute_operation(
    env: &Environment,
    collection_uid: &CollectionUid,
    operation: Operation,
    selected_uid: Option<PlaylistUid>,
) -> (anyhow::Result<()>, Option<PlaylistUid>) {
    let db_gatekeeper = env.db_gatekeeper();
    match operation {
        Operation::Reload => (Ok(()), selected_uid),
        Operation::Create(playlist) => {
            match backend_embedded::playlist::create(
                db_gatekeeper,
                Some(collection_uid.clone()),
                playlist,
            )
            .await
            {
                Ok(entity) => (Ok(()), Some(entity.raw.hdr.uid)),
                Err(err) => (Err(err.into()), selected_uid),
            }
        }
        Operation::Update {
            entity_header,
            playlist,
        } => {
            let result =
                backend_embedded::playlist::update(db_gatekeeper, entity_header, playlist).await;
            (result.map(drop).map_err(Into::into), selected_uid)
        }
        Operation::Purge(entity_uid) => {
            let result = backend_embedded::playlist::purge(db_gatekeeper, entity_uid.clone()).await;
            // The selected playlist is unselected after it has been deleted.
            let selected_uid = selected_uid.filter(|uid| result.is_err() || *uid != entity_uid);
            (result.map_err(Into::into), selected_uid)
        }
        Operation::PatchEntries {
            entity_header,
            edit,
        } => {
            let result = backend_embedded::playlist::entries::patch(
                db_gatekeeper,
                entity_header,
                [edit.into_patch_operation()],
            )
            .await;
            (result.map(drop).map_err(Into::into), selected_uid)
        }
    }
}

async fn load_snapshot(
    env: &Environment,
    collection_uid: CollectionUid,
    selected_uid: Option<PlaylistUid>,
) -> anyhow::Result<Snapshot> {
    let db_gatekeeper = env.db_gatekeeper();
    let collection_filter = CollectionFilter {
        uid: Some(Cow::Owned(collection_uid)),
    };
    let mut playlists =
        backend_embedded::playlist::load_all(db_gatekeeper, Some(collection_filter), None, None)
            .await?;
    sort_playlists(&mut playlists);
    // The selected playlist might have been deleted in the meantime.
    let selected_uid = selected_uid.filter(|selected_uid| {
        playlists
            .iter()
            .any(|playlist| playlist.entity.hdr.uid == *selected_uid)
    });
    let selected = if let Some(selected_uid) = selected_uid {
        Some(load_playlist(env, selected_uid).await?)
    } else {
        None
    };
    Ok(Snapshot {
        playlists,
        selected,
    })
}

/// Order by title, case-insensitive.
fn sort_playlists(playlists: &mut [PlaylistSummary]) {
    playlists.sort_by_cached_key(|playlist| playlist.entity.body.title.to_lowercase());
}

async fn load_playlist(
    env: &Environment,
    entity_uid: PlaylistUid,
) -> anyhow::Result<LoadedPlaylist> {
    let db_gatekeeper = env.db_gatekeeper();
    let entity = backend_embedded::playlist::load_one(db_gatekeeper, entity_uid).await?;
    let track_uids: Vec<_> = entity
        .body
        .entries
        .iter()
        .filter_map(entry_track_uid)
        .cloned()
        .unique()
        .collect();
    let tracks = backend_embedded::track::load_many(db_gatekeeper, track_uids).await?;
    let track_labels = tracks
        .into_iter()
        .map(|track| {
            let label = TrackLabel::from_track(&track.body.track).to_string();
            (track.raw.hdr.uid, label)
        })
        .collect();
    Ok(LoadedPlaylist {
        entity,
        track_labels,
    })
}

#[cfg(test)]
mod tests;

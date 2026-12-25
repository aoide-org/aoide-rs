// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::ops::Range;

use rand::seq::SliceRandom as _;

use aoide_core::{
    EntityRevision,
    playlist::{Entity, EntityHeader, EntityUid, EntityWithEntries, EntriesSummary, Entry},
    util::{clock::UtcDateTimeMs, random::adhoc_rng},
};
use aoide_core_api::{Pagination, playlist::EntityWithEntriesSummary};

use crate::{CollectionId, RepoResult, ReservableRecordCollector, TrackId};

pub use crate::KindFilter;

record_id_newtype!(RecordId);

pub type RecordHeader = crate::RecordHeader<RecordId>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionFilter {
    pub id: Option<CollectionId>,
}

pub trait EntityRepo: EntryRepo {
    entity_repo_trait_common_functions!(RecordId, Entity, EntityUid, Playlist);

    fn touch_playlist_entity_revision(
        &mut self,
        entity_header: &EntityHeader,
        updated_at: UtcDateTimeMs,
    ) -> RepoResult<(RecordHeader, EntityRevision)>;

    fn load_playlist_entity_with_entries(
        &mut self,
        id: RecordId,
    ) -> RepoResult<(RecordHeader, EntityWithEntries)> {
        let (record_header, entity) = self.load_playlist_entity(id)?;
        let entries = self.load_all_playlist_entries(id)?;
        Ok((record_header, (entity, entries).into()))
    }

    fn load_playlist_entity_with_entries_summary(
        &mut self,
        id: RecordId,
    ) -> RepoResult<(RecordHeader, Entity, EntriesSummary)> {
        let (record_header, entity) = self.load_playlist_entity(id)?;
        let entries_summary = self.load_playlist_entries_summary(id)?;
        Ok((record_header, entity, entries_summary))
    }

    fn insert_playlist_entity(
        &mut self,
        collection_id: Option<CollectionId>,
        created_at: UtcDateTimeMs,
        created_entity: &Entity,
    ) -> RepoResult<RecordId>;

    fn load_playlist_entities_with_entries_summary(
        &mut self,
        collection_filter: Option<CollectionFilter>,
        kind_filter: Option<KindFilter<'_>>,
        pagination: Option<&Pagination>,
        collector: &mut dyn ReservableRecordCollector<Header = RecordHeader, Record = EntityWithEntriesSummary>,
    ) -> RepoResult<()>;
}

pub trait EntryRepo {
    fn insert_playlist_entries(
        &mut self,
        id: RecordId,
        before_index: usize,
        new_entries: &[Entry],
    ) -> RepoResult<()>;

    fn remove_playlist_entries(
        &mut self,
        id: RecordId,
        index_range: &Range<usize>,
    ) -> RepoResult<usize>;

    fn prepend_playlist_entries(&mut self, id: RecordId, new_entries: &[Entry]) -> RepoResult<()>;

    fn append_playlist_entries(&mut self, id: RecordId, new_entries: &[Entry]) -> RepoResult<()>;

    /// Move playlist entries by first removing and then reinserting the given range
    ///
    /// This default implementation works but is probably inefficient.
    fn move_playlist_entries(
        &mut self,
        id: RecordId,
        index_range: &Range<usize>,
        delta_index: isize,
    ) -> RepoResult<()> {
        if index_range.is_empty() || delta_index == 0 {
            return Ok(());
        }
        let mut moved_entries = self.load_all_playlist_entries(id)?;
        moved_entries.truncate(index_range.end.min(moved_entries.len()));
        moved_entries.drain(0..index_range.start.min(moved_entries.len()));
        debug_assert_eq!(moved_entries.len(), index_range.len());
        let removed_count = self.remove_playlist_entries(id, index_range)?;
        debug_assert_eq!(removed_count, index_range.len());
        #[expect(clippy::cast_sign_loss)]
        let insert_index = if delta_index > 0 {
            (index_range.start + delta_index as usize).min(self.count_playlist_entries(id)?)
        } else {
            debug_assert!(delta_index < 0);
            index_range.start - (-delta_index as usize).min(index_range.start)
        };
        self.insert_playlist_entries(id, insert_index, &moved_entries)
    }

    fn remove_all_playlist_entries(&mut self, id: RecordId) -> RepoResult<usize>;

    fn reverse_all_playlist_entries(&mut self, id: RecordId) -> RepoResult<usize>;

    /// Shuffle playlist by first removing and then reinserting all entries
    ///
    /// This default implementation works but is probably inefficient.
    fn shuffle_all_playlist_entries(&mut self, id: RecordId) -> RepoResult<()> {
        let mut entries = self.load_all_playlist_entries(id)?;
        entries.shuffle(&mut adhoc_rng() as _);
        self.remove_all_playlist_entries(id)?;
        self.append_playlist_entries(id, &entries)?;
        Ok(())
    }

    /// Copy all entries from the source playlist into the target playlist.
    ///
    /// The order among the copied entries is preserved. If the target playlist
    /// already contains entries copying may fail and the ordering of existing
    /// and copied entries is undefined.
    fn copy_all_playlist_entries(
        &mut self,
        source_id: RecordId,
        target_id: RecordId,
    ) -> RepoResult<usize>;

    fn count_playlist_entries(&mut self, id: RecordId) -> RepoResult<usize>;

    fn count_playlist_single_track_entries(
        &mut self,
        id: RecordId,
        track_id: TrackId,
    ) -> RepoResult<usize>;

    fn load_all_playlist_entries(&mut self, id: RecordId) -> RepoResult<Vec<Entry>>;

    fn load_playlist_entries_summary(&mut self, id: RecordId) -> RepoResult<EntriesSummary>;
}

pub type EntityWithEntriesSummaryCollector =
    crate::RecordsCollector<RecordHeader, EntityWithEntriesSummary>;

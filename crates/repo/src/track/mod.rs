// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::{
    EntityRevision, Track, TrackEntity, TrackUid,
    media::content::{ContentLink, ContentPath},
    tag::{FacetId, Label},
    track::{EntityHeader, actor::ActorNamesSummarySplitter},
    util::clock::UtcDateTimeMs,
};
use aoide_core_api::{
    Pagination,
    filter::StringPredicate,
    track::search::{Filter, SortOrder},
};

use crate::{
    CollectionId, MediaSourceId, OptionalRepoResult as _, RepoResult, ReservableRecordCollector,
};

record_id_newtype!(RecordId);

pub type RecordHeader = crate::RecordHeader<RecordId>;

/// A track that has been loaded from the repository.
pub type LoadedTrack = (MediaSourceId, RecordHeader, TrackEntity);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceMode {
    CreateOnly,
    UpdateOnly,
    UpdateOrCreate,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReplaceOutcome {
    Unchanged(MediaSourceId, RecordId, TrackEntity),
    Created(MediaSourceId, RecordId, TrackEntity),
    Updated(MediaSourceId, RecordId, TrackEntity),
    NotCreated(Track),
    NotUpdated(MediaSourceId, RecordId, Track),
}

/// Essential properties that allow to trace down a track from all
/// directions, i.e. database relations, source path, and source
/// synchronization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordTrail {
    pub collection_id: CollectionId,
    pub media_source_id: MediaSourceId,
    pub content_link: ContentLink,
    pub last_synchronized_rev: Option<EntityRevision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplaceParams {
    pub mode: ReplaceMode,
    pub preserve_collected_at: bool,
    pub update_last_synchronized_rev: bool,
}

pub trait EntityRepo {
    fn resolve_track_id(&mut self, uid: &TrackUid) -> RepoResult<RecordId>;

    /// Resolve multiple tracks in the order of `uids`.
    ///
    /// Unknown tracks are resolved as `None`.
    fn resolve_track_ids(&mut self, uids: &[TrackUid]) -> RepoResult<Vec<Option<RecordId>>>;

    fn load_track_entity(&mut self, id: RecordId) -> RepoResult<(RecordHeader, TrackEntity)>;

    /// Load multiple tracks in the order of `ids`.
    fn load_track_entities(
        &mut self,
        ids: &[RecordId],
    ) -> RepoResult<Vec<(RecordHeader, TrackEntity)>>;

    fn load_track_entity_by_uid(
        &mut self,
        uid: &TrackUid,
    ) -> RepoResult<(RecordHeader, TrackEntity)>;

    fn insert_track_entity(
        &mut self,
        media_source_id: MediaSourceId,
        created_entity: &TrackEntity,
    ) -> RepoResult<RecordId>;

    /// Update a track and its children.
    ///
    /// `old_track` must be the current state of the track. Children that
    /// are unmodified compared to `old_track` are not updated.
    fn update_track_entity(
        &mut self,
        id: RecordId,
        media_source_id: MediaSourceId,
        old_track: &Track,
        updated_entity: &TrackEntity,
    ) -> RepoResult<()>;
}

pub trait CollectionRepo {
    fn load_track_entity_by_media_source_content_path(
        &mut self,
        collection_id: CollectionId,
        content_path: &ContentPath<'_>,
    ) -> RepoResult<(MediaSourceId, RecordHeader, TrackEntity)>;

    fn resolve_track_entity_header_by_media_source_content_path(
        &mut self,
        collection_id: CollectionId,
        content_path: &ContentPath<'_>,
    ) -> RepoResult<(MediaSourceId, RecordHeader, EntityHeader)> {
        self.resolve_track_record_trail_by_media_source_content_path(collection_id, content_path)
            .map(|(entity_header, record_header, record_trail)| {
                (record_trail.media_source_id, record_header, entity_header)
            })
    }

    /// Resolve the synchronization state of a track without loading it.
    fn resolve_track_record_trail_by_media_source_content_path(
        &mut self,
        collection_id: CollectionId,
        content_path: &ContentPath<'_>,
    ) -> RepoResult<(EntityHeader, RecordHeader, RecordTrail)>;

    fn replace_track_by_media_source_content_path(
        &mut self,
        collection_id: CollectionId,
        params: ReplaceParams,
        track: Track,
    ) -> RepoResult<ReplaceOutcome> {
        let loaded = self
            .load_track_entity_by_media_source_content_path(
                collection_id,
                &track.media_source.content.link.path,
            )
            .optional()?;
        self.replace_loaded_track(collection_id, params, track, loaded)
    }

    /// Replace a track that has already been loaded.
    ///
    /// `loaded` must be the current state of the track with the same
    /// media source content path, loaded within the same transaction.
    /// If `None` then a new track is created.
    fn replace_loaded_track(
        &mut self,
        collection_id: CollectionId,
        params: ReplaceParams,
        track: Track,
        loaded: Option<LoadedTrack>,
    ) -> RepoResult<ReplaceOutcome>;

    fn search_tracks(
        &mut self,
        collection_id: CollectionId,
        pagination: &Pagination,
        filter: Option<&Filter>,
        order: &[SortOrder],
        collector: &mut dyn ReservableRecordCollector<Header = RecordHeader, Record = TrackEntity>,
    ) -> RepoResult<usize>;

    /// Load the headers of tracks ordered by descending update time.
    ///
    /// Tracks with the same update time are ordered by ascending id.
    /// Continues after the given update time and id of the last track
    /// of the previous page, if any.
    fn load_recently_updated_track_headers(
        &mut self,
        collection_id: CollectionId,
        after: Option<(UtcDateTimeMs, RecordId)>,
        limit: u64,
    ) -> RepoResult<Vec<(RecordHeader, EntityHeader)>>;

    fn purge_tracks_by_media_source_content_path_predicate(
        &mut self,
        collection_id: CollectionId,
        content_path_predicate: StringPredicate<'_>,
    ) -> RepoResult<usize>;

    /// Find tracks that are not synchronized with their media source.
    ///
    /// The content path must match all of the given predicates.
    fn find_unsynchronized_tracks(
        &mut self,
        collection_id: CollectionId,
        pagination: &Pagination,
        content_path_predicates: &[StringPredicate<'_>],
    ) -> RepoResult<Vec<(EntityHeader, RecordHeader, RecordTrail)>>;
}

pub trait ActorRepo {
    fn load_all_actor_names(
        &mut self,
        collection_id: Option<CollectionId>,
        summary_splitter: &ActorNamesSummarySplitter,
    ) -> RepoResult<Vec<String>>;
}

pub trait TagRepo {
    /// Count the tracks per tag label.
    ///
    /// Only considers tags with the given facet or, if `facet_id` is `None`,
    /// tags without a facet. Tags without a label are ignored.
    ///
    /// Returns the labels in ascending order.
    fn count_track_tag_labels(
        &mut self,
        collection_id: Option<CollectionId>,
        facet_id: Option<&FacetId>,
    ) -> RepoResult<Vec<(Label<'static>, usize)>>;
}

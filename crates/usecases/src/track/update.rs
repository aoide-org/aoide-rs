// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{fs::File, path::Path};

use anyhow::anyhow;

use aoide_core::util::clock::OffsetDateTimeMs;
use aoide_core::{
    CollectionUid, EntityRevision, Track, TrackEntity,
    media::content::{ContentRevision, resolver::vfs::VfsResolver},
    track::EntityHeader,
};
use aoide_media_file::io::{
    export::ExportTrackConfig,
    import::{ImportTrack, ImportTrackConfig},
};
use aoide_repo::{
    CollectionId, RepoError,
    collection::EntityRepo as CollectionRepo,
    track::{
        CollectionRepo as TrackCollectionRepo, EntityRepo as TrackEntityRepo, LoadedTrack,
        ReplaceMode, ReplaceOutcome, ReplaceParams,
    },
};

use crate::{
    Error, Result,
    collection::vfs::RepoContext,
    media::{
        ImportTrackFromFileOutcome, SyncModeParams, export_track_metadata_into_file,
        import_track_from_file_path,
    },
};

use super::{ValidatedInput, replace::replace_loaded_collected_track};

#[derive(Debug, Clone)]
pub struct ExportParams {
    /// Export the updated metadata into the file.
    pub export_config: ExportTrackConfig,

    /// Re-import the file after exporting the metadata to mark
    /// the track as synchronized.
    pub import_config: ImportTrackConfig,
}

#[derive(Debug, Clone, Default)]
pub struct Params {
    /// Write the updated metadata into the file (optional).
    ///
    /// Otherwise the track is only updated in the database and
    /// will become unsynchronized.
    pub export: Option<ExportParams>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// The track has been modified in the database in the meantime.
    EntityRevision {
        expected: EntityRevision,
        actual: EntityRevision,
    },

    /// The file has been modified on disk since it has been imported
    /// for the last time.
    ContentRevision {
        expected: Option<ContentRevision>,
        actual: Option<ContentRevision>,
    },
}

#[derive(Debug)]
#[expect(clippy::large_enum_variant)]
pub enum Outcome {
    /// The track has been updated in the database and the file
    /// has been written if requested.
    ///
    /// Also returned if the track itself has not been modified.
    Updated { entity: TrackEntity, exported: bool },

    /// The update has been rejected and nothing has been modified.
    Rejected(Conflict),
}

/// Update a single track that has been edited.
///
/// The update is rejected if either the track entity has been modified
/// since it has been loaded (`expected_entity_hdr`) or if the file has
/// been modified on disk since it has been imported for the last time.
///
/// The media source of the track must not be changed. All other properties
/// of the track are replaced.
///
/// After writing the file, it is re-imported to update the content revision
/// and to mark the track as synchronized. Metadata that could not be written
/// into the file is not preserved.
pub fn update_one<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    expected_entity_hdr: &EntityHeader,
    track: ValidatedInput,
    params: &Params,
) -> Result<Outcome>
where
    Repo: CollectionRepo + TrackCollectionRepo + TrackEntityRepo,
{
    let ValidatedInput(track) = track;
    let (collection_id, resolver) = RepoContext::resolve_vfs(repo, collection_uid, None)?;
    let content_path_resolver = resolver.canonical_resolver();

    let loaded = load_collected_entity(repo, collection_id, expected_entity_hdr)?;
    let current_content_path = &loaded.2.body.track.media_source.content.link.path;
    if track.media_source.content.link.path != *current_content_path {
        return Err(Error::Other(anyhow!(
            "media source content path must not be changed: expected \"{current_content_path}\", \
             actual \"{actual}\"",
            actual = track.media_source.content.link.path,
        )));
    }
    update_loaded(
        repo,
        collection_id,
        content_path_resolver,
        expected_entity_hdr,
        track,
        params,
        loaded,
    )
}

/// Update a track that has been loaded with [`load_collected_entity()`].
fn update_loaded<Repo>(
    repo: &mut Repo,
    collection_id: CollectionId,
    content_path_resolver: &VfsResolver,
    expected_entity_hdr: &EntityHeader,
    mut track: Track,
    params: &Params,
    loaded: LoadedTrack,
) -> Result<Outcome>
where
    Repo: TrackCollectionRepo,
{
    let current_entity = &loaded.2;
    let current_media_source = &current_entity.body.track.media_source;
    let file_path = content_path_resolver.build_file_path(&current_media_source.content.link.path);
    if let Some(conflict) = check_for_conflict(expected_entity_hdr, current_entity, &file_path)? {
        log::info!(
            "Rejecting update of track {uid}: {conflict:?}",
            uid = expected_entity_hdr.uid,
        );
        return Ok(Outcome::Rejected(conflict));
    }

    // Prevent unintended modifications of the media source, e.g. the
    // content revision that is managed internally.
    track.media_source.clone_from(current_media_source);
    let content_path = track.media_source.content.link.path.clone();
    let (media_source_id, record_header) = (loaded.0, loaded.1.clone());
    let entity = replace_existing(repo, collection_id, ValidatedInput(track), loaded, false)?;

    let Some(ExportParams {
        export_config,
        import_config,
    }) = params.export.as_ref()
    else {
        return Ok(Outcome::Updated {
            entity,
            exported: false,
        });
    };

    let mut exported_track = entity.body.track.clone();
    export_track_metadata_into_file(
        &mut exported_track,
        content_path_resolver,
        export_config,
        None,
    )?;
    log::debug!(
        "Exported metadata of track {uid} into file {file_path}",
        uid = entity.hdr.uid,
        file_path = file_path.display(),
    );

    let imported = import_track_from_file_path(
        || Ok(ImportTrack::UpdateTrack(entity.body.track.clone())),
        content_path_resolver,
        &content_path,
        &SyncModeParams::Always,
        import_config,
    )
    .map_err(|err| {
        Error::Other(anyhow!(
            "failed to re-import track {content_path} after exporting metadata: {err}"
        ))
    })?;
    let ImportTrackFromFileOutcome::Imported { track, issues } = imported else {
        return Err(Error::Other(anyhow!(
            "failed to re-import track {content_path} after exporting metadata: {imported:?}"
        )));
    };
    if !issues.is_empty() {
        log::warn!("Issues while re-importing track {content_path}: {issues:?}");
    }
    let entity = replace_existing(
        repo,
        collection_id,
        ValidatedInput(track),
        (media_source_id, record_header, entity),
        true,
    )?;
    Ok(Outcome::Updated {
        entity,
        exported: true,
    })
}

/// Write the current metadata of a track into the file.
///
/// Intended for synchronizing tracks that have only been modified
/// in the database.
///
/// Same as [`update_one()`] with the current, unmodified track and
/// writing the file, including all checks for conflicts.
pub fn export_one<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    expected_entity_hdr: &EntityHeader,
    export: ExportParams,
) -> Result<Outcome>
where
    Repo: CollectionRepo + TrackCollectionRepo + TrackEntityRepo,
{
    let (collection_id, resolver) = RepoContext::resolve_vfs(repo, collection_uid, None)?;
    let content_path_resolver = resolver.canonical_resolver();
    let loaded = load_collected_entity(repo, collection_id, expected_entity_hdr)?;
    let track = loaded.2.body.track.clone();
    let params = Params {
        export: Some(export),
    };
    update_loaded(
        repo,
        collection_id,
        content_path_resolver,
        expected_entity_hdr,
        track,
        &params,
        loaded,
    )
}

#[derive(Debug)]
#[expect(clippy::large_enum_variant)]
pub enum RevertOutcome {
    /// The metadata of the track is identical to the file and the
    /// track is synchronized.
    Reverted(TrackEntity),

    /// The track has been modified in the database in the meantime
    /// and nothing has been modified.
    Rejected(Conflict),
}

/// Discard all modifications of a track by restoring it from the file.
///
/// The track is rebuilt from the file instead of importing the file into the
/// current track. Otherwise modifications of properties that are missing in
/// the file would survive, e.g. all of them if the file has no tags at all.
///
/// The current file is authoritative, even if it has been modified on disk
/// since it has been imported for the last time. It is never written.
///
/// Cue points and artwork are preserved if the file doesn't provide them.
/// Otherwise reverting would lose data that could not be edited.
pub fn revert_one<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    expected_entity_hdr: &EntityHeader,
    import_config: &ImportTrackConfig,
) -> Result<RevertOutcome>
where
    Repo: CollectionRepo + TrackCollectionRepo + TrackEntityRepo,
{
    let (collection_id, resolver) = RepoContext::resolve_vfs(repo, collection_uid, None)?;
    let content_path_resolver = resolver.canonical_resolver();

    let loaded = load_collected_entity(repo, collection_id, expected_entity_hdr)?;
    let current_entity = &loaded.2;
    let content_path = current_entity
        .body
        .track
        .media_source
        .content
        .link
        .path
        .clone_owned();
    if let Some(conflict) = check_entity_revision(expected_entity_hdr, current_entity) {
        return Ok(RevertOutcome::Rejected(conflict));
    }

    let current_track = &current_entity.body.track;
    let collected_at: OffsetDateTimeMs = current_track.media_source.collected_at;
    let imported = import_track_from_file_path(
        || Ok(ImportTrack::NewTrack { collected_at }),
        content_path_resolver,
        &content_path,
        &SyncModeParams::Always,
        import_config,
    )?;
    let ImportTrackFromFileOutcome::Imported { mut track, issues } = imported else {
        return Err(Error::Other(anyhow!(
            "failed to import {content_path} from file: {imported:?}"
        )));
    };
    if !issues.is_empty() {
        log::warn!("Issues while reverting track {content_path}: {issues:?}");
    }
    if track.cues.is_empty() {
        track.cues.clone_from(&current_track.cues);
    }
    if track.media_source.artwork.is_none() {
        track
            .media_source
            .artwork
            .clone_from(&current_track.media_source.artwork);
    }

    // Imported tracks are often invalid to some extent and reverting must not be prevented.
    replace_existing(repo, collection_id, ValidatedInput(track), loaded, true)
        .map(RevertOutcome::Reverted)
}

/// Replace an existing track and return the current entity.
fn replace_existing<Repo>(
    repo: &mut Repo,
    collection_id: CollectionId,
    track: ValidatedInput,
    loaded: LoadedTrack,
    update_last_synchronized_rev: bool,
) -> Result<TrackEntity>
where
    Repo: TrackCollectionRepo,
{
    let params = ReplaceParams {
        mode: ReplaceMode::UpdateOnly,
        preserve_collected_at: true,
        update_last_synchronized_rev,
    };
    match replace_loaded_collected_track(repo, collection_id, params, track, Some(loaded))? {
        ReplaceOutcome::Unchanged(_, _, entity) | ReplaceOutcome::Updated(_, _, entity) => {
            Ok(entity)
        }
        ReplaceOutcome::Created(..)
        | ReplaceOutcome::NotCreated(..)
        | ReplaceOutcome::NotUpdated(..) => {
            unreachable!("existing track in mode `UpdateOnly`")
        }
    }
}

/// Load the current entity of a track in the collection.
fn load_collected_entity<Repo>(
    repo: &mut Repo,
    collection_id: CollectionId,
    expected_entity_hdr: &EntityHeader,
) -> Result<LoadedTrack>
where
    Repo: TrackCollectionRepo + TrackEntityRepo,
{
    let (record_header, current_entity) =
        repo.load_track_entity_by_uid(&expected_entity_hdr.uid)?;
    // The track must belong to the collection.
    let (media_source_id, _, collected_entity_hdr) = repo
        .resolve_track_entity_header_by_media_source_content_path(
            collection_id,
            &current_entity.body.track.media_source.content.link.path,
        )?;
    if collected_entity_hdr.uid != expected_entity_hdr.uid {
        return Err(RepoError::NotFound.into());
    }
    Ok((media_source_id, record_header, current_entity))
}

fn check_entity_revision(
    expected_entity_hdr: &EntityHeader,
    current_entity: &TrackEntity,
) -> Option<Conflict> {
    (current_entity.hdr.rev != expected_entity_hdr.rev).then_some(Conflict::EntityRevision {
        expected: expected_entity_hdr.rev,
        actual: current_entity.hdr.rev,
    })
}

fn check_for_conflict(
    expected_entity_hdr: &EntityHeader,
    current_entity: &TrackEntity,
    file_path: &Path,
) -> Result<Option<Conflict>> {
    if let Some(conflict) = check_entity_revision(expected_entity_hdr, current_entity) {
        return Ok(Some(conflict));
    }
    let expected_content_rev = current_entity.body.track.media_source.content.link.rev;
    let actual_content_rev = ContentRevision::try_from_file(&File::open(file_path)?)?;
    // Without a content revision, unsynchronized modifications could not be detected.
    if expected_content_rev.is_none() || actual_content_rev != expected_content_rev {
        return Ok(Some(Conflict::ContentRevision {
            expected: expected_content_rev,
            actual: actual_content_rev,
        }));
    }
    Ok(None)
}

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    fs::read_dir,
    sync::atomic::{AtomicBool, Ordering},
};

use url::Url;

use aoide_core::{
    CollectionUid, Track,
    media::content::{
        ContentPath, ContentRevision,
        resolver::{ContentPathResolver as _, vfs::VfsResolver},
    },
    util::clock::OffsetDateTimeMs,
};
use aoide_core_api::{
    media::{SyncMode, tracker::Completion},
    track::replace::Summary,
};
use aoide_media_file::io::import::{ImportTrack, ImportTrackConfig, Issues};
use aoide_repo::{
    CollectionId, MediaSourceId, OptionalRepoResult as _, RepoResult,
    collection::EntityRepo as CollectionRepo,
    track::{CollectionRepo as TrackCollectionRepo, LoadedTrack, ReplaceMode, ReplaceParams},
};

use crate::{
    Error, MediaFileError, Result,
    collection::vfs::RepoContext,
    media::{ImportTrackFromFileOutcome, SyncModeParams, import_track_from_file_path},
};

use super::{
    replace::{replace_loaded_collected_track, update_summary},
    validate_input,
};

#[derive(Debug, Clone)]
pub struct Outcome {
    pub completion: Completion,
    pub summary: Summary,
    pub visited_media_source_ids: Vec<MediaSourceId>,
    pub imported_media_sources_with_issues: Vec<(MediaSourceId, ContentPath<'static>, Issues)>,
}

/// Load the existing track for updating or prepare a new track.
///
/// The loaded track is stored in `loaded` for replacing it later
/// without loading it again.
fn load_import_track<Repo>(
    repo: &mut Repo,
    collection_id: CollectionId,
    content_path: &ContentPath<'_>,
    track_exists: bool,
    loaded: &mut Option<LoadedTrack>,
) -> Result<ImportTrack>
where
    Repo: TrackCollectionRepo,
{
    if !track_exists {
        return Ok(ImportTrack::NewTrack {
            collected_at: OffsetDateTimeMs::now_local(),
        });
    }
    let loaded = loaded
        .insert(repo.load_track_entity_by_media_source_content_path(collection_id, content_path)?);
    let (_, _, entity) = loaded;
    Ok(ImportTrack::UpdateTrack(entity.body.track.clone()))
}

#[derive(Debug, Default)]
struct SyncState {
    media_source_id: Option<MediaSourceId>,
    external_rev: Option<ContentRevision>,
    synchronized_rev: Option<bool>,
}

impl SyncState {
    /// Load only the synchronization state from the repository.
    ///
    /// The track itself is loaded lazily by [`load_import_track()`]
    /// if the file needs to be imported.
    fn load_from_repo(
        repo: &mut impl TrackCollectionRepo,
        collection_id: CollectionId,
        content_path: &ContentPath<'_>,
    ) -> RepoResult<Self> {
        let Some((entity_header, _, record_trail)) = repo
            .resolve_track_record_trail_by_media_source_content_path(collection_id, content_path)
            .optional()?
        else {
            return Ok(Default::default());
        };
        Ok(Self {
            media_source_id: Some(record_trail.media_source_id),
            external_rev: record_trail.content_link.rev,
            synchronized_rev: record_trail.last_synchronized_rev.map(|rev| {
                debug_assert!(rev <= entity_header.rev);
                rev == entity_header.rev
            }),
        })
    }
}

/// Import a single file and replace the corresponding track.
///
/// The results are added to `outcome`.
fn import_and_replace_one<InterceptImportedTrackFn>(
    repo: &mut impl TrackCollectionRepo,
    collection_id: CollectionId,
    content_path_resolver: &VfsResolver,
    content_path: ContentPath<'static>,
    params: &Params,
    intercept_imported_track_fn: &InterceptImportedTrackFn,
    outcome: &mut Outcome,
) -> Result<()>
where
    InterceptImportedTrackFn: Fn(Track) -> Track,
{
    let Outcome {
        completion: _,
        summary,
        visited_media_source_ids,
        imported_media_sources_with_issues,
    } = outcome;
    let SyncState {
        mut media_source_id,
        external_rev,
        synchronized_rev,
    } = SyncState::load_from_repo(repo, collection_id, &content_path)?;
    let track_exists = media_source_id.is_some();
    let mut loaded = None;
    match import_track_from_file_path(
        || {
            load_import_track(
                repo,
                collection_id,
                &content_path,
                track_exists,
                &mut loaded,
            )
        },
        content_path_resolver,
        &content_path,
        &SyncModeParams::new(params.sync_mode, external_rev, synchronized_rev),
        &params.import_config,
    ) {
        Ok(ImportTrackFromFileOutcome::Imported { track, mut issues }) => {
            let (validated_input, invalidities) =
                validate_input(intercept_imported_track_fn(track));
            debug_assert_eq!(
                validated_input.0.media_source.content.link.path,
                content_path
            );
            // Merge low-level import issues with high-level invalidities.
            for invalidity in invalidities {
                issues.add_message(format!("{invalidity:?}"));
            }
            let replace_params = ReplaceParams {
                mode: params.replace_mode,
                preserve_collected_at: true,
                update_last_synchronized_rev: true,
            };
            let replace_outcome = replace_loaded_collected_track(
                repo,
                collection_id,
                replace_params,
                validated_input,
                loaded,
            )?;
            let replaced_media_source_id = update_summary(summary, replace_outcome);
            debug_assert!(
                media_source_id.is_none()
                    || replaced_media_source_id.is_none()
                    || media_source_id == replaced_media_source_id
            );
            media_source_id = replaced_media_source_id;
            if let Some(media_source_id) = media_source_id
                && !issues.is_empty()
            {
                imported_media_sources_with_issues.push((media_source_id, content_path, issues));
            }
        }
        Ok(ImportTrackFromFileOutcome::SkippedSynchronized) => {
            debug_assert!(track_exists);
            summary.unchanged.push(content_path);
        }
        Ok(ImportTrackFromFileOutcome::SkippedUnsynchronized) => {
            debug_assert!(track_exists);
            debug_assert_eq!(Some(false), synchronized_rev);
            summary.not_imported.push(content_path);
        }
        Ok(ImportTrackFromFileOutcome::SkippedDirectory) => {
            // Nothing to do
        }
        Err(Error::MediaFile(
            err @ (MediaFileError::UnknownContentType(_)
            | MediaFileError::UnsupportedContentType(_)),
        )) => {
            let file_path = content_path_resolver.build_file_path(&content_path);
            log::info!(
                "Skipped import of track from local file path {path}: {err}",
                path = file_path.display()
            );
            summary.skipped.push(content_path);
        }
        // Failures when loading the track from the repository are fatal.
        Err(err @ Error::Repository(_)) => return Err(err),
        Err(err) => {
            let file_path = content_path_resolver.build_file_path(&content_path);
            log::warn!(
                "Failed to import track from local file path {path}: {err}",
                path = file_path.display()
            );
            summary.failed.push(content_path);
        }
    }
    visited_media_source_ids.extend(media_source_id);
    Ok(())
}

const DEFAULT_CONTENT_PATH_COUNT: usize = 1024;

#[derive(Debug, Clone)]
pub struct Params {
    pub sync_mode: SyncMode,
    pub import_config: ImportTrackConfig,
    pub replace_mode: ReplaceMode,
}

pub fn import_and_replace_many_by_local_file_path<Repo, InterceptImportedTrackFn>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    params: &Params,
    content_paths: impl IntoIterator<Item = ContentPath<'static>>,
    expected_content_path_count: Option<usize>,
    intercept_imported_track_fn: &InterceptImportedTrackFn,
    abort_flag: &AtomicBool,
) -> Result<Outcome>
where
    Repo: CollectionRepo + TrackCollectionRepo,
    InterceptImportedTrackFn: Fn(Track) -> Track,
{
    let (collection_id, resolver) = RepoContext::resolve_vfs(repo, collection_uid, None)?;
    import_and_replace_many(
        repo,
        collection_id,
        resolver.canonical_resolver(),
        params,
        content_paths,
        expected_content_path_count,
        intercept_imported_track_fn,
        abort_flag,
    )
}

#[expect(clippy::too_many_arguments)]
fn import_and_replace_many<InterceptImportedTrackFn>(
    repo: &mut impl TrackCollectionRepo,
    collection_id: CollectionId,
    content_path_resolver: &VfsResolver,
    params: &Params,
    content_paths: impl IntoIterator<Item = ContentPath<'static>>,
    expected_content_path_count: Option<usize>,
    intercept_imported_track_fn: &InterceptImportedTrackFn,
    abort_flag: &AtomicBool,
) -> Result<Outcome>
where
    InterceptImportedTrackFn: Fn(Track) -> Track,
{
    let expected_content_path_count =
        expected_content_path_count.unwrap_or(DEFAULT_CONTENT_PATH_COUNT);
    let mut outcome = Outcome {
        completion: Completion::Finished,
        summary: Summary::default(),
        visited_media_source_ids: Vec::with_capacity(expected_content_path_count),
        imported_media_sources_with_issues: Vec::with_capacity(expected_content_path_count / 4),
    };
    // TODO: Import multiple tracks from different files in parallel.
    for content_path in content_paths {
        if abort_flag.load(Ordering::Relaxed) {
            log::debug!("Aborting import of {content_path}");
            outcome.completion = Completion::Aborted;
            break;
        }
        import_and_replace_one(
            repo,
            collection_id,
            content_path_resolver,
            content_path,
            params,
            intercept_imported_track_fn,
            &mut outcome,
        )?;
    }
    Ok(outcome)
}

pub fn import_and_replace_by_local_file_path_from_directory<InterceptImportedTrackFn>(
    repo: &mut impl TrackCollectionRepo,
    collection_id: CollectionId,
    content_path_resolver: &VfsResolver,
    source_dir_path: &ContentPath<'_>,
    params: &Params,
    intercept_imported_track_fn: &InterceptImportedTrackFn,
    abort_flag: &AtomicBool,
) -> Result<Outcome>
where
    InterceptImportedTrackFn: Fn(Track) -> Track,
{
    let dir_path = content_path_resolver.build_file_path(source_dir_path);
    log::debug!(
        "Importing files from directory: {dir_path}",
        dir_path = dir_path.display()
    );
    let content_paths = read_dir(dir_path)?.filter_map(|dir_entry| {
        let dir_entry = dir_entry
            .inspect_err(|err| log::warn!("Failed to access directory entry: {err}"))
            .ok()?;
        if dir_entry
            .file_type()
            .is_ok_and(|file_type| file_type.is_dir())
        {
            // Subdirectories are never imported.
            return None;
        }
        let file_path = dir_entry.path();
        let content_path = Url::from_file_path(&file_path)
            .ok()
            .and_then(|url| content_path_resolver.resolve_path_from_url(&url).ok()?);
        if content_path.is_none() {
            log::warn!(
                "Skipping invalid/unsupported directory entry: {path}",
                path = file_path.display()
            );
        }
        content_path
    });
    import_and_replace_many(
        repo,
        collection_id,
        content_path_resolver,
        params,
        content_paths,
        None,
        intercept_imported_track_fn,
        abort_flag,
    )
}

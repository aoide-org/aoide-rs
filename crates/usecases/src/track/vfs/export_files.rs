// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    collections::HashSet,
    fs,
    io::{self, BufReader, Read as _},
    path::{Component, Path, PathBuf},
};

use anyhow::{anyhow, bail};
use same_file::Handle as FileHandle;
use static_assertions::const_assert;
use url::Url;
use walkdir::WalkDir;

use aoide_core::{
    CollectionUid, TrackEntity,
    media::content::{ContentPathConfig, resolver::vfs::VfsResolver},
    util::url::BaseUrl,
};
use aoide_core_api::{
    Pagination, SortDirection,
    track::search::{Filter, SortField, SortOrder},
};
use aoide_repo::{RecordCollector, ReservableRecordCollector};

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MatchFiles {
    /// Determine equality by comparing contents byte-wise.
    ///
    /// Slow but works reliably in any situation.
    #[default]
    Content,

    /// Determine equality by comparing metadata.
    ///
    /// Only works reliably if source and target files are stored on the same
    /// file system!
    Metadata,
}

#[derive(Debug)]
pub struct ExportTrackFileFailed {
    pub entity: TrackEntity,
    pub source_path: PathBuf,
    pub target_path: PathBuf,
    pub error: io::Error,
}

#[derive(Debug, Default)]
pub struct ExportTrackFilesOutcome {
    pub exported: u64,
    pub skipped: u64,
    pub failed: Vec<ExportTrackFileFailed>,
    pub purged: Option<u64>,
}

impl ExportTrackFilesOutcome {
    #[must_use]
    #[expect(clippy::missing_panics_doc)] // Should never panic according to the const_assert.
    pub fn total_count(&self) -> u64 {
        let Self {
            exported,
            skipped,
            failed,
            purged,
        } = self;
        const_assert!(std::mem::size_of::<usize>() <= std::mem::size_of::<u64>());
        exported + skipped + u64::try_from(failed.len()).unwrap() + purged.unwrap_or(0)
    }
}

#[derive(Debug)]
struct TrackFileExporter {
    match_files: MatchFiles,
    source_path_resolver: VfsResolver,
    target_path_resolver: VfsResolver,
    target_root_path: PathBuf,
    canonical_target_paths: HashSet<PathBuf>,
    outcome: ExportTrackFilesOutcome,
}

impl TrackFileExporter {
    #[expect(clippy::manual_let_else)] // Verify that the error is the unit type.
    fn new(
        match_files: MatchFiles,
        source_path_resolver: VfsResolver,
        target_root_path: &Path,
    ) -> anyhow::Result<Self> {
        let target_root_url = match Url::from_file_path(target_root_path) {
            Ok(ok) => ok,
            Err(()) => {
                bail!("invalid target root path");
            }
        };
        let target_root_url = match BaseUrl::try_autocomplete_from(target_root_url) {
            Ok(ok) => ok,
            Err(err) => {
                bail!("invalid target root path: {err}");
            }
        };
        // Same as the root path of the resolver, i.e. normalized from the URL.
        let target_root_path = target_root_url
            .to_file_path()
            .map_err(|()| anyhow!("invalid target root path"))?;
        let target_path_resolver = VfsResolver::with_root_url(target_root_url);
        Ok(Self {
            match_files,
            source_path_resolver,
            target_path_resolver,
            target_root_path,
            canonical_target_paths: Default::default(),
            outcome: Default::default(),
        })
    }
}

fn is_file_content_eq(
    match_files: MatchFiles,
    source_path: &Path,
    target_path: &Path,
) -> io::Result<bool> {
    let source_handle = FileHandle::from_path(source_path)?;
    let target_handle = match FileHandle::from_path(target_path) {
        Ok(target_handle) => target_handle,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            // Target file does not exist.
            return Ok(false);
        }
        Err(err) => {
            // Target path is inaccessible.
            return Err(err);
        }
    };

    // Check for identity.
    if source_handle == target_handle {
        // Trivial special case: Same file.
        return Ok(true);
    }

    let source_file = source_handle.as_file();
    let target_file = target_handle.as_file();

    let source_metadata = source_file.metadata()?;
    let target_metadata = target_file.metadata()?;

    // Compare file size (fast).
    let source_size = source_metadata.len();
    let target_size = target_metadata.len();
    if source_size != target_size {
        // The file contents differ.
        return Ok(false);
    }

    match match_files {
        MatchFiles::Metadata => {
            let source_modified = source_metadata.modified()?;
            let target_modified = target_metadata.modified()?;
            if source_modified != target_modified {
                // The file contents might differ.
                return Ok(false);
            }
        }
        MatchFiles::Content => {
            // Compare file contents (slow).
            let source_file_reader = BufReader::new(source_file);
            let target_file_reader = BufReader::new(target_file);
            for (b1, b2) in source_file_reader.bytes().zip(target_file_reader.bytes()) {
                if b1? != b2? {
                    // The file contents differ.
                    return Ok(false);
                }
            }
        }
    }

    // Both file contents are equal.
    Ok(true)
}

impl RecordCollector for TrackFileExporter {
    type Header = aoide_repo::track::RecordHeader;
    type Record = TrackEntity;

    fn collect(&mut self, _header: Self::Header, entity: Self::Record) {
        let content_path = &entity.body.track.media_source.content.link.path;
        let Self {
            match_files,
            source_path_resolver,
            target_path_resolver,
            target_root_path,
            canonical_target_paths,
            outcome:
                ExportTrackFilesOutcome {
                    exported,
                    skipped,
                    failed,
                    purged,
                },
        } = self;
        debug_assert!(purged.is_none());
        let source_path = source_path_resolver.build_file_path(content_path);
        let target_path = target_path_resolver.build_file_path(content_path);
        let result = if is_contained_in(&target_path, target_root_path) {
            export_file_content(*match_files, &source_path, &target_path).and_then(|is_exported| {
                // Files that could not be recorded as exported must not be purged.
                let canonical_target_path = target_path.canonicalize()?;
                Ok((is_exported, canonical_target_path))
            })
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "target path outside of target root directory",
            ))
        };
        match result {
            Ok((is_exported, canonical_target_path)) => {
                if is_exported {
                    *exported += 1;
                } else {
                    *skipped += 1;
                }
                if !canonical_target_paths.insert(canonical_target_path) {
                    log::warn!(
                        "Multiple tracks have been exported to the same target file \
                         \"{target_path}\"",
                        target_path = target_path.display()
                    );
                }
            }
            Err(error) => {
                failed.push(ExportTrackFileFailed {
                    entity,
                    source_path,
                    target_path,
                    error,
                });
            }
        }
    }
}

/// Check that the path is located within the root directory.
///
/// The root directory itself is not considered as contained.
///
/// Lexical check without accessing the file system. Rejects any
/// components that might escape from the root directory.
fn is_contained_in(path: &Path, root_path: &Path) -> bool {
    path.strip_prefix(root_path).is_ok_and(|relative_path| {
        let mut components = relative_path.components().peekable();
        components.peek().is_some()
            && components.all(|component| matches!(component, Component::Normal(_)))
    })
}

impl ReservableRecordCollector for TrackFileExporter {
    fn reserve(&mut self, _additional: usize) {
        // Nothing to do.
    }
}

fn export_file_content(
    match_files: MatchFiles,
    source_path: &Path,
    target_path: &Path,
) -> io::Result<bool> {
    if is_file_content_eq(match_files, source_path, target_path)? {
        return Ok(false);
    }

    log::info!(
        "Copy file \"{source_path}\" to \"{target_path}\"",
        source_path = source_path.display(),
        target_path = target_path.display()
    );
    if let Some(parent_path) = target_path.parent() {
        fs::create_dir_all(parent_path)?;
    }
    fs::copy(source_path, target_path)?;

    // After successfully copying the file obtaining a handle to it should never fail.
    let target_file = FileHandle::from_path(target_path)?;

    // Adjust the target file's modified timestamp according to that of the source file.
    // Otherwise it might be copied again next time when solely using metadata for matching
    // file contents.
    if let Err(err) = fs::File::open(source_path)
        .and_then(|source_file| source_file.metadata())
        .and_then(|source_metadata| source_metadata.modified())
        .and_then(|source_modified| target_file.as_file().set_modified(source_modified))
    {
        log::warn!("Failed to set modified time stamp of target file: {err}");
    }

    #[cfg(feature = "expensive-debug-assertions")]
    debug_assert_eq!(
        is_file_content_eq(MatchFiles::Content, source_path, target_path).ok(),
        Some(true)
    );

    // Dropping the file handle closes the file.
    Ok(true)
}

pub fn export_files<R>(
    repo: &mut R,
    collection_uid: &CollectionUid,
    filter: Option<&Filter>,
    batch_size: Option<u64>,
    target_root_path: &Path,
    match_files: MatchFiles,
    purge_other_files: bool,
) -> Result<ExportTrackFilesOutcome>
where
    R: aoide_repo::collection::EntityRepo + aoide_repo::track::CollectionRepo,
{
    let (collection_record_header, collection_entity_with_summary) = crate::collection::load_one(
        repo,
        collection_uid,
        aoide_core_api::collection::LoadScope::Entity,
    )?;
    let source_path_resolver = if let ContentPathConfig::VirtualFilePath(config) =
        &collection_entity_with_summary
            .entity
            .body
            .media_source_config
            .content_path
    {
        VfsResolver::with_root_url(config.root_url.clone())
    } else {
        return Err(Error::Other(anyhow!("unsupported config path config")));
    };
    let collection_id = collection_record_header.id;
    let limit = batch_size.unwrap_or(u64::MAX);
    // Pagination requires a total order. Content paths are unique within a collection.
    let order = [SortOrder {
        field: SortField::ContentPath,
        direction: SortDirection::Ascending,
    }];
    let mut exporter = TrackFileExporter::new(match_files, source_path_resolver, target_root_path)
        .map_err(Error::Other)?;
    let mut offset = 0;
    loop {
        let pagination = Pagination {
            limit: Some(limit),
            offset: Some(offset),
        };
        let batch_count = crate::track::search::search(
            repo,
            collection_id,
            &pagination,
            filter,
            &order,
            &mut exporter,
        )?;
        let batch_count = u64::try_from(batch_count).map_err(|err| Error::Other(err.into()))?;
        debug_assert!(batch_count <= limit);
        if batch_count == 0 || batch_count < limit {
            // Last batch.
            break;
        }
        offset += batch_count;
    }
    let TrackFileExporter {
        target_root_path,
        canonical_target_paths,
        mut outcome,
        ..
    } = exporter;
    // Only purge files if no errors occurred to prevent unintended data loss.
    if purge_other_files && outcome.failed.is_empty() {
        debug_assert!(outcome.purged.is_none());
        let purged = match target_root_path.canonicalize() {
            Ok(canonical_target_root_path) => {
                purge_other_files_in_target(&canonical_target_root_path, &canonical_target_paths)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                // Nothing to purge.
                0
            }
            Err(err) => {
                return Err(err.into());
            }
        };
        outcome.purged = Some(purged);
    }
    Ok(outcome)
}

/// Purge all files in the target root directory that have not been exported.
fn purge_other_files_in_target(
    canonical_target_root_path: &Path,
    canonical_target_paths: &HashSet<PathBuf>,
) -> u64 {
    let mut keep_file = |file_path: &Path| match file_path.canonicalize() {
        Ok(canonical_file_path) => {
            // Never purge files outside of the target root directory that
            // are reachable by following symlinks.
            if !canonical_file_path.starts_with(canonical_target_root_path) {
                log::debug!(
                    "Keeping file \"{file_path}\" outside of the target root directory",
                    file_path = file_path.display()
                );
                return true;
            }
            canonical_target_paths.contains(&canonical_file_path)
        }
        Err(err) => {
            log::warn!(
                "Keeping file \"{file_path}\": {err}",
                file_path = file_path.display()
            );
            true
        }
    };
    purge_files(canonical_target_root_path, &mut keep_file)
}

fn purge_files(root_path: &Path, keep_file: &mut impl FnMut(&Path) -> bool) -> u64 {
    // Resolve and follow symlinks.
    const FOLLOW_LINKS: bool = true;
    // The file type of entries refers to the target when following symlinks.
    const_assert!(FOLLOW_LINKS);
    let mut purged = 0;
    let walkdir = WalkDir::new(root_path).follow_links(FOLLOW_LINKS);
    for dir_entry in walkdir {
        let dir_entry = match &dir_entry {
            Ok(dir_entry) => dir_entry,
            Err(err) => {
                log::warn!("Failed to visit directory entry: {err}");
                continue;
            }
        };
        let file_path = dir_entry.path();
        if !dir_entry.file_type().is_file() {
            // Only purge regular files and nothing else.
            log::debug!(
                "Ignore directory entry for \"{file_path}\"",
                file_path = file_path.display()
            );
            continue;
        }
        if keep_file(file_path) {
            continue;
        }
        log::info!(
            "Remove file \"{file_path}\"",
            file_path = file_path.display()
        );
        if let Err(err) = fs::remove_file(file_path) {
            log::warn!(
                "Failed to remove file \"{file_path}\": {err}",
                file_path = file_path.display()
            );
            continue;
        }
        purged += 1;
    }
    purged
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::is_contained_in;

    #[test]
    fn path_is_contained_in_root() {
        let root = Path::new("/target/root");
        assert!(is_contained_in(Path::new("/target/root/a/b.mp3"), root));
        assert!(is_contained_in(Path::new("/target/root/b.mp3"), root));
        assert!(!is_contained_in(Path::new("/target/root"), root));
        assert!(!is_contained_in(Path::new("/target/rooted/b.mp3"), root));
        assert!(!is_contained_in(Path::new("/target/root/../x.mp3"), root));
        assert!(!is_contained_in(
            Path::new("/target/root/a/../../x.mp3"),
            root
        ));
        assert!(!is_contained_in(Path::new("/tmp/x.mp3"), root));
        let mut path = root.to_path_buf();
        path.push("/tmp/x.mp3");
        assert!(!is_contained_in(&path, root));
    }
}

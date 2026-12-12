// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

use anyhow::anyhow;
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
    canonical_paths: CanonicalPaths,
    canonical_target_paths: HashSet<PathBuf>,
    outcome: ExportTrackFilesOutcome,
}

/// Canonicalize file paths efficiently.
///
/// The canonical path of a file that is not a symlink is the canonical
/// path of its parent directory joined with its file name. Only the parent
/// directories need to be canonicalized, once for all files within them.
#[derive(Debug, Default)]
struct CanonicalPaths {
    parent_dirs: HashMap<PathBuf, PathBuf>,
}

impl CanonicalPaths {
    fn canonicalize_file_path(&mut self, path: &Path, is_symlink: bool) -> io::Result<PathBuf> {
        let (Some(parent_path), Some(file_name), false) =
            (path.parent(), path.file_name(), is_symlink)
        else {
            return path.canonicalize();
        };
        let canonical_parent_path =
            if let Some(canonical_parent_path) = self.parent_dirs.get(parent_path) {
                canonical_parent_path
            } else {
                let canonical_parent_path = parent_path.canonicalize()?;
                self.parent_dirs
                    .entry(parent_path.to_path_buf())
                    .or_insert(canonical_parent_path)
            };
        Ok(canonical_parent_path.join(file_name))
    }
}

impl TrackFileExporter {
    fn new(
        match_files: MatchFiles,
        source_path_resolver: VfsResolver,
        target_root_path: &Path,
    ) -> anyhow::Result<Self> {
        let target_root_url = Url::from_file_path(target_root_path)
            .map_err(|()| anyhow!("invalid target root path"))?;
        let target_root_url = BaseUrl::try_autocomplete_from(target_root_url)
            .map_err(|err| anyhow!("invalid target root path: {err}"))?;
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
            canonical_paths: Default::default(),
            canonical_target_paths: Default::default(),
            outcome: Default::default(),
        })
    }
}

/// Chunk size for comparing file contents.
const COMPARE_CHUNK_SIZE: usize = 64 * 1024;

/// Read until the buffer is full or the end of the file is reached.
///
/// Returns the number of bytes read. Only less than the buffer size
/// at the end of the file.
fn read_full(reader: &mut impl Read, mut buf: &mut [u8]) -> io::Result<usize> {
    let buf_len = buf.len();
    while !buf.is_empty() {
        match reader.read(buf) {
            Ok(0) => break,
            Ok(n) => buf = &mut buf[n..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(buf_len - buf.len())
}

fn is_reader_content_eq(mut source: impl Read, mut target: impl Read) -> io::Result<bool> {
    let mut source_buf = vec![0; COMPARE_CHUNK_SIZE];
    let mut target_buf = vec![0; COMPARE_CHUNK_SIZE];
    loop {
        let source_len = read_full(&mut source, &mut source_buf)?;
        let target_len = read_full(&mut target, &mut target_buf)?;
        if source_buf[..source_len] != target_buf[..target_len] {
            return Ok(false);
        }
        if source_len == 0 {
            // Both files have been read completely.
            debug_assert_eq!(target_len, 0);
            return Ok(true);
        }
    }
}

/// Compare the contents of the source file with the target file.
fn is_file_content_eq(
    match_files: MatchFiles,
    source_handle: &FileHandle,
    source_metadata: &fs::Metadata,
    target_path: &Path,
) -> io::Result<bool> {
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
    if *source_handle == target_handle {
        // Trivial special case: Same file.
        return Ok(true);
    }

    let target_file = target_handle.as_file();
    let target_metadata = target_file.metadata()?;

    // Compare file size (fast).
    if source_metadata.len() != target_metadata.len() {
        // The file contents differ.
        return Ok(false);
    }

    match match_files {
        MatchFiles::Metadata => {
            // The file contents might differ if modified at different times.
            Ok(source_metadata.modified()? == target_metadata.modified()?)
        }
        MatchFiles::Content => {
            // Compare file contents (slow).
            is_reader_content_eq(source_handle.as_file(), target_file)
        }
    }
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
            canonical_paths,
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
                let is_symlink = fs::symlink_metadata(&target_path)?.is_symlink();
                let canonical_target_path =
                    canonical_paths.canonicalize_file_path(&target_path, is_symlink)?;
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

/// Copy the source file to the target file if their contents differ.
///
/// Returns `true` if the file has been copied and `false` if skipped.
fn export_file_content(
    match_files: MatchFiles,
    source_path: &Path,
    target_path: &Path,
) -> io::Result<bool> {
    let source_handle = FileHandle::from_path(source_path)?;
    let source_metadata = source_handle.as_file().metadata()?;
    if is_file_content_eq(match_files, &source_handle, &source_metadata, target_path)? {
        return Ok(false);
    }
    // Close the source file before copying.
    drop(source_handle);

    log::info!(
        "Copy file \"{source_path}\" to \"{target_path}\"",
        source_path = source_path.display(),
        target_path = target_path.display()
    );
    if let Some(parent_path) = target_path.parent() {
        fs::create_dir_all(parent_path)?;
    }
    fs::copy(source_path, target_path)?;

    // Adjust the target file's modified timestamp according to that of the source file.
    // Otherwise it might be copied again next time when solely using metadata for matching
    // file contents. Setting the time stamp requires write access on some platforms.
    if let Err(err) = source_metadata.modified().and_then(|source_modified| {
        fs::File::options()
            .write(true)
            .open(target_path)
            .and_then(|target_file| target_file.set_modified(source_modified))
    }) {
        log::warn!("Failed to set modified time stamp of target file: {err}");
    }

    #[cfg(feature = "expensive-debug-assertions")]
    debug_assert_eq!(
        fs::File::open(source_path)
            .and_then(|source_file| is_reader_content_eq(source_file, fs::File::open(target_path)?))
            .ok(),
        Some(true)
    );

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
        mut canonical_paths,
        canonical_target_paths,
        mut outcome,
        ..
    } = exporter;
    // Only purge files if no errors occurred to prevent unintended data loss.
    if purge_other_files && outcome.failed.is_empty() {
        debug_assert!(outcome.purged.is_none());
        let purged = match target_root_path.canonicalize() {
            Ok(canonical_target_root_path) => purge_other_files_in_target(
                &canonical_target_root_path,
                &mut canonical_paths,
                &canonical_target_paths,
            ),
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
    canonical_paths: &mut CanonicalPaths,
    canonical_target_paths: &HashSet<PathBuf>,
) -> u64 {
    let mut keep_file = |dir_entry: &walkdir::DirEntry| {
        let file_path = dir_entry.path();
        keep_file_path(
            file_path,
            canonical_paths.canonicalize_file_path(file_path, dir_entry.path_is_symlink()),
            canonical_target_root_path,
            canonical_target_paths,
        )
    };
    purge_files(canonical_target_root_path, &mut keep_file)
}

fn keep_file_path(
    file_path: &Path,
    canonical_file_path: io::Result<PathBuf>,
    canonical_target_root_path: &Path,
    canonical_target_paths: &HashSet<PathBuf>,
) -> bool {
    match canonical_file_path {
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
    }
}

fn purge_files(root_path: &Path, keep_file: &mut impl FnMut(&walkdir::DirEntry) -> bool) -> u64 {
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
        if keep_file(dir_entry) {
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
    use std::{collections::HashSet, fs, path::Path, time::Duration};

    use super::*;

    #[test]
    fn reader_content_eq() {
        let chunk = COMPARE_CHUNK_SIZE;
        let data = (0..3 * chunk + 7)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect::<Vec<_>>();
        assert!(is_reader_content_eq(&[][..], &[][..]).unwrap());
        assert!(is_reader_content_eq(&data[..], &data[..]).unwrap());
        // Different lengths
        assert!(!is_reader_content_eq(&data[..], &data[..data.len() - 1]).unwrap());
        assert!(!is_reader_content_eq(&data[..chunk], &data[..]).unwrap());
        assert!(!is_reader_content_eq(&[][..], &data[..1]).unwrap());
        // Same length, different contents in the last chunk.
        let mut other = data.clone();
        *other.last_mut().unwrap() ^= 0xff;
        assert!(!is_reader_content_eq(&data[..], &other[..]).unwrap());
        // Same length, different contents at a chunk boundary.
        let mut other = data.clone();
        other[chunk] ^= 0xff;
        assert!(!is_reader_content_eq(&data[..], &other[..]).unwrap());
    }

    #[test]
    fn canonicalize_file_paths() {
        let root_dir = tempfile::tempdir().unwrap();
        let dir_path = root_dir.path().join("a");
        fs::create_dir(&dir_path).unwrap();
        let file_path = dir_path.join("b.mp3");
        fs::write(&file_path, b"b").unwrap();
        let mut canonical_paths = CanonicalPaths::default();
        // Canonicalize non-canonical paths.
        let path = root_dir.path().join("a/../a/b.mp3");
        for _ in 0..2 {
            // The 2nd time the canonical parent directory is cached.
            assert_eq!(
                file_path.canonicalize().unwrap(),
                canonical_paths
                    .canonicalize_file_path(&path, false)
                    .unwrap()
            );
        }
        #[cfg(unix)]
        {
            let link_path = root_dir.path().join("link.mp3");
            std::os::unix::fs::symlink(&file_path, &link_path).unwrap();
            assert_eq!(
                file_path.canonicalize().unwrap(),
                canonical_paths
                    .canonicalize_file_path(&link_path, true)
                    .unwrap()
            );
        }
    }

    #[test]
    fn export_file_content_copies_only_if_different() {
        let source_dir = tempfile::tempdir().unwrap();
        let target_dir = tempfile::tempdir().unwrap();
        let source_path = source_dir.path().join("track.mp3");
        let target_path = target_dir.path().join("a/b/track.mp3");
        fs::write(&source_path, b"content").unwrap();
        // Set a modified time stamp that differs from the current time.
        fs::File::options()
            .write(true)
            .open(&source_path)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
            .unwrap();

        // Missing target file
        assert!(export_file_content(MatchFiles::Content, &source_path, &target_path).unwrap());
        assert_eq!(b"content", &fs::read(&target_path).unwrap()[..]);
        // The modified time stamp of the source file has been applied.
        assert_eq!(
            fs::metadata(&source_path).unwrap().modified().unwrap(),
            fs::metadata(&target_path).unwrap().modified().unwrap()
        );

        // Unchanged
        assert!(!export_file_content(MatchFiles::Content, &source_path, &target_path).unwrap());
        assert!(!export_file_content(MatchFiles::Metadata, &source_path, &target_path).unwrap());

        // Same size, different content
        fs::write(&target_path, b"CONTENT").unwrap();
        assert!(export_file_content(MatchFiles::Content, &source_path, &target_path).unwrap());
        assert_eq!(b"content", &fs::read(&target_path).unwrap()[..]);

        // Same file
        assert!(!export_file_content(MatchFiles::Content, &source_path, &source_path).unwrap());
    }

    #[test]
    fn purge_other_files_keeps_exported_files() {
        let target_dir = tempfile::tempdir().unwrap();
        let target_root_path = target_dir.path().canonicalize().unwrap();
        fs::create_dir(target_root_path.join("a")).unwrap();
        let exported_path = target_root_path.join("a/exported.mp3");
        let other_path = target_root_path.join("a/other.mp3");
        fs::write(&exported_path, b"").unwrap();
        fs::write(&other_path, b"").unwrap();
        let outside_dir = tempfile::tempdir().unwrap();
        let outside_path = outside_dir.path().join("outside.mp3");
        fs::write(&outside_path, b"").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside_dir.path(), target_root_path.join("link")).unwrap();

        let canonical_target_paths = HashSet::from([exported_path.clone()]);
        let purged = purge_other_files_in_target(
            &target_root_path,
            &mut CanonicalPaths::default(),
            &canonical_target_paths,
        );

        assert_eq!(1, purged);
        assert!(exported_path.exists());
        assert!(!other_path.exists());
        // Files outside of the target root directory are never purged.
        assert!(outside_path.exists());
    }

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

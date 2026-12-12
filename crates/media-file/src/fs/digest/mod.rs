// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    io, marker::PhantomData, path::Path, result::Result as StdResult, sync::atomic::AtomicBool,
};

use digest::Digest;
use walkdir::cursor::{CursorEntry, DirEntry};

use aoide_core::{
    media::{digest_os_str, digest_system_time, digest_u64},
    util::fs::DirPath,
};

use super::visit::{
    AfterAncestorFinished, AncestorVisitor, DirectoryVisitor, Outcome, ProgressEvent,
    visit_directories,
};
use crate::{Error, Result};

/// Fingerprint file metadata for detecting changes on the file
/// system.
///
/// Only considers properties that are supposed to change when
/// adding, modifying, or deleting files in a file system tree.
///
///  - File type
///  - File size
///  - Creation/modification time stamps
///
/// The following properties are deliberately excluded to avoid
/// false positives when detecting changes:
///  - Access time stamp
///  - Permissions
///
/// The file name is considered by the outer context.
fn digest_metadata_for_detecting_changes<D: Digest>(digest: &mut D, metadata: &walkdir::Metadata) {
    // File type
    let mut flags = 0u8;
    if metadata.is_file() {
        flags |= 0b0001;
    }
    if metadata.is_dir() {
        flags |= 0b0010;
    }
    if metadata.is_symlink() {
        flags |= 0b0100;
    }
    digest.update([flags]);
    // File size
    digest_u64(digest, metadata.len());
    // Time stamps
    if let Ok(created) = metadata.created() {
        digest_system_time(digest, created);
    }
    if let Ok(modified) = metadata.modified() {
        digest_system_time(digest, modified);
    }
}

/// Fingerprint a directory entry for detecting changes.
///
/// Symlinks are followed when reading the metadata.
pub fn digest_cursor_entry_for_detecting_changes<D: Digest>(
    digest: &mut D,
    entry: &CursorEntry<'_>,
) -> io::Result<()> {
    let dir_entry = entry.dir_entry();
    // Prefer reading the metadata relative to the open parent directory
    // instead of resolving the whole path again.
    let metadata = if let Some(parent_dir) = entry.parent() {
        parent_dir.metadata(dir_entry.file_name())?
    } else {
        walkdir::metadata(dir_entry.path())?
    };
    digest_metadata_for_detecting_changes(digest, &metadata);
    digest_os_str(digest, dir_entry.file_name());
    Ok(())
}

#[derive(Debug)]
pub struct AncestorDigest<D> {
    digest: D,
}

impl<D: Digest> AncestorVisitor<(), digest::Output<D>, Error> for AncestorDigest<D> {
    fn visit_dir_entry(&mut self, (): &mut (), entry: &CursorEntry<'_>) -> Result<()> {
        digest_cursor_entry_for_detecting_changes(&mut self.digest, entry).map_err(Into::into)
    }

    fn finish(self, (): &mut ()) -> Result<digest::Output<D>> {
        Ok(self.digest.finalize())
    }
}

#[derive(Debug)]
pub struct HashDirectoryVisitor<D, E, F1, F2> {
    new_digest_fn: F1,
    digest_finished_fn: F2,
    digest: PhantomData<D>,
    error: PhantomData<E>,
}

impl<D, E, F1, F2> HashDirectoryVisitor<D, E, F1, F2> {
    #[must_use]
    pub const fn new(new_digest_fn: F1, digest_finished_fn: F2) -> Self {
        Self {
            new_digest_fn,
            digest_finished_fn,
            digest: PhantomData,
            error: PhantomData,
        }
    }
}

impl<D, E, F1, F2> DirectoryVisitor for HashDirectoryVisitor<D, E, F1, F2>
where
    D: Digest,
    E: Into<Error>,
    F1: FnMut() -> D,
    F2: FnMut(&Path, digest::Output<D>) -> std::result::Result<AfterAncestorFinished, E>,
{
    type AncestorVisitor = AncestorDigest<D>;
    type AncestorFinished = digest::Output<D>;
    type AfterAncestorFinishedError = Error;

    fn new_ancestor_visitor(&mut self, _dir_entry: &DirEntry<'_>) -> Self::AncestorVisitor {
        let digest = (self.new_digest_fn)();
        AncestorDigest { digest }
    }

    fn after_ancestor_finished(
        &mut self,
        path: &Path,
        ancestor_finished: Self::AncestorFinished,
    ) -> std::result::Result<AfterAncestorFinished, Self::AfterAncestorFinishedError> {
        (self.digest_finished_fn)(path, ancestor_finished).map_err(Into::into)
    }
}

pub fn hash_directories<
    D: Digest,
    E: Into<Error>,
    NewDigestFn: FnMut() -> D,
    DigestFinishedFn: FnMut(&Path, digest::Output<D>) -> StdResult<AfterAncestorFinished, E>,
    ReportProgressFn: FnMut(&ProgressEvent),
>(
    root_path: &DirPath<'_>,
    excluded_paths: &[DirPath<'_>],
    max_depth: Option<usize>,
    abort_flag: &AtomicBool,
    directory_visitor: &mut HashDirectoryVisitor<D, E, NewDigestFn, DigestFinishedFn>,
    report_progress_fn: &mut ReportProgressFn,
) -> Result<Outcome> {
    log::info!(
        "Digesting all directories in '{root_path}'",
        root_path = root_path.display()
    );
    visit_directories(
        &mut (),
        root_path,
        excluded_paths,
        max_depth,
        abort_flag,
        directory_visitor,
        report_progress_fn,
    )
    .map(|progress_event| {
        let (outcome, elapsed) = progress_event.finish_and_report(report_progress_fn);
        log::info!(
            "Digesting {finished} directories in '{root_path}' took {elapsed} s",
            finished = outcome.progress.directories.finished,
            root_path = root_path.display(),
            elapsed = elapsed.as_secs_f64(),
        );
        outcome
    })
}

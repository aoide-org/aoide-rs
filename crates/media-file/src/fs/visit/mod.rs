// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use url::Url;
use walkdir::{DirEntry, WalkDir};

use aoide_core::util::fs::DirPath;

use crate::{Error, Result};

// TODO: Customize the hidden directories filter?
const HIDDEN_DIR_NAMES: [&str; 2] = [".DS_Store", ".git"];

fn is_hidden_dir_name(dir_entry: &DirEntry) -> bool {
    dir_entry
        .file_name()
        .to_str()
        .is_some_and(|dir_name| HIDDEN_DIR_NAMES.contains(&dir_name))
}

/// Only directories are filtered, i.e. all files are visited.
fn is_excluded_dir_entry(dir_entry: &DirEntry, excluded_paths: &[DirPath<'_>]) -> bool {
    dir_entry.file_type().is_dir()
        && (is_hidden_dir_name(dir_entry)
            || excluded_paths
                .iter()
                .any(|excluded_path| dir_entry.path().starts_with(excluded_path)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterAncestorFinished {
    Continue,
    Abort,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Progress {
    pub entries: EntriesProgress,
    pub directories: DirectoriesProgress,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EntriesProgress {
    pub skipped: usize,
    pub finished: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DirectoriesProgress {
    pub finished: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    InProgress,
    Finished,
    Aborted,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completion {
    Finished,
    Aborted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub completion: Completion,
    pub progress: Progress,
}

/// A state machine for tracking progress
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressEvent {
    pub started_at: Instant,
    pub status: Status,
    pub progress: Progress,
}

impl ProgressEvent {
    #[must_use]
    pub fn start() -> Self {
        Self {
            started_at: Instant::now(),
            status: Status::InProgress,
            progress: Default::default(),
        }
    }

    #[must_use]
    pub fn elapsed_since_started(&self) -> Duration {
        self.started_at.elapsed()
    }

    pub const fn try_finish(&mut self) -> bool {
        if !matches!(self.status, Status::InProgress) {
            return false;
        }
        self.status = Status::Finished;
        true
    }

    pub fn abort(&mut self) {
        debug_assert_eq!(self.status, Status::InProgress);
        self.status = Status::Aborted;
    }

    pub fn fail(&mut self) {
        debug_assert_eq!(self.status, Status::InProgress);
        self.status = Status::Failed;
    }

    /// Finish the progress after the traversal has completed, send a final
    /// report, and finalize it.
    ///
    /// Returns the outcome and the elapsed time since started.
    #[must_use]
    pub fn finish_and_report(
        mut self,
        report_progress_fn: &mut impl FnMut(&Self),
    ) -> (Outcome, Duration) {
        self.try_finish();
        report_progress_fn(&self);
        let elapsed = self.elapsed_since_started();
        (self.finalize(), elapsed)
    }

    #[must_use]
    pub fn finalize(self) -> Outcome {
        let Self {
            started_at: _,
            status,
            progress,
        } = self;
        let completion = match status {
            Status::InProgress => {
                unreachable!("still in progress");
            }
            Status::Failed => {
                unreachable!("failed");
            }
            Status::Finished => Completion::Finished,
            Status::Aborted => Completion::Aborted,
        };
        Outcome {
            completion,
            progress,
        }
    }
}

/// Build a file or directory URL from an entry.
///
/// The entry is expected to be visited with symlinks resolved, i.e. its
/// [`DirEntry::file_type()`] refers to the target of a followed symlink.
#[expect(clippy::missing_panics_doc)] // Never panics
#[must_use]
pub fn url_from_walkdir_entry(dir_entry: &DirEntry) -> Url {
    if dir_entry.file_type().is_dir() {
        Url::from_directory_path(dir_entry.path())
    } else {
        Url::from_file_path(dir_entry.path())
    }
    .expect("URL")
}

pub trait AncestorVisitor<C, T, E> {
    fn visit_dir_entry(
        &mut self,
        context: &mut C,
        dir_entry: &walkdir::DirEntry,
    ) -> std::result::Result<(), E>;

    /// Finish visiting the entries of the ancestor directory.
    fn finish(self, context: &mut C) -> std::result::Result<T, E>;
}

pub trait DirectoryVisitor {
    type AncestorVisitor;
    type AncestorFinished;
    type AfterAncestorFinishedError;

    #[must_use]
    fn new_ancestor_visitor(&mut self, dir_entry: &walkdir::DirEntry) -> Self::AncestorVisitor;

    fn after_ancestor_finished(
        &mut self,
        path: &Path,
        ancestor_finished: Self::AncestorFinished,
    ) -> std::result::Result<AfterAncestorFinished, Self::AfterAncestorFinishedError>;
}

/// Finish visiting an ancestor directory.
///
/// Breaks if the traversal has been aborted by the directory visitor.
fn finish_ancestor<C, T, V, E1, E2>(
    context: &mut C,
    (ancestor_path, ancestor_visitor): (PathBuf, V),
    directory_visitor: &mut impl DirectoryVisitor<
        AncestorVisitor = V,
        AncestorFinished = T,
        AfterAncestorFinishedError = E2,
    >,
    progress_event: &mut ProgressEvent,
    report_progress_fn: &mut impl FnMut(&ProgressEvent),
) -> Result<ControlFlow<()>>
where
    V: AncestorVisitor<C, T, E1>,
    E1: Into<Error>,
    E2: Into<Error>,
{
    let ancestor_finished = ancestor_visitor.finish(context).map_err(Into::into)?;
    log::debug!(
        "Finalized parent directory: {path}",
        path = ancestor_path.display()
    );
    let after_ancestor_finished = directory_visitor
        .after_ancestor_finished(&ancestor_path, ancestor_finished)
        .map_err(Into::into)?;
    progress_event.progress.directories.finished += 1;
    match after_ancestor_finished {
        AfterAncestorFinished::Continue => Ok(ControlFlow::Continue(())),
        AfterAncestorFinished::Abort => {
            log::debug!(
                "Aborting directory tree traversal after finishing parent directory: {path}",
                path = ancestor_path.display()
            );
            progress_event.abort();
            report_progress_fn(progress_event);
            Ok(ControlFlow::Break(()))
        }
    }
}

/// Visit directories and their entries in depth-first order
///
/// Returns the unfinished progress event that could be finished and
/// finalized by the caller for reporting, i.e. by invoking
/// [`ProgressEvent::finish_and_report()`].
pub fn visit_directories<
    C,
    T,
    V: AncestorVisitor<C, T, E1>,
    E1: Into<Error>,
    E2: Into<Error>,
    ReportProgressFn: FnMut(&ProgressEvent),
>(
    context: &mut C,
    root_path: &DirPath<'_>,
    excluded_paths: &[DirPath<'_>],
    max_depth: Option<usize>,
    abort_flag: &AtomicBool,
    directory_visitor: &mut impl DirectoryVisitor<
        AncestorVisitor = V,
        AncestorFinished = T,
        AfterAncestorFinishedError = E2,
    >,
    report_progress_fn: &mut ReportProgressFn,
) -> Result<ProgressEvent> {
    let mut progress_event = ProgressEvent::start();
    match visit_directories_until_finished(
        context,
        root_path,
        excluded_paths,
        max_depth,
        abort_flag,
        directory_visitor,
        &mut progress_event,
        report_progress_fn,
    ) {
        Ok(()) => Ok(progress_event),
        Err(err) => {
            progress_event.fail();
            report_progress_fn(&progress_event);
            Err(err)
        }
    }
}

/// Returns early with `Ok(())` if aborted.
#[expect(clippy::too_many_arguments)]
fn visit_directories_until_finished<C, T, V, E1, E2>(
    context: &mut C,
    root_path: &DirPath<'_>,
    excluded_paths: &[DirPath<'_>],
    max_depth: Option<usize>,
    abort_flag: &AtomicBool,
    directory_visitor: &mut impl DirectoryVisitor<
        AncestorVisitor = V,
        AncestorFinished = T,
        AfterAncestorFinishedError = E2,
    >,
    progress_event: &mut ProgressEvent,
    report_progress_fn: &mut impl FnMut(&ProgressEvent),
) -> Result<()>
where
    V: AncestorVisitor<C, T, E1>,
    E1: Into<Error>,
    E2: Into<Error>,
{
    // Stack of (relative path, visitor) with the directory at depth `n` at index `n`.
    // Capacity <= max. expected depth
    let mut ancestor_visitors: Vec<(PathBuf, V)> = Vec::with_capacity(64);
    // Resolve and follow symlinks
    let follow_links = true;
    let mut walkdir = WalkDir::new(root_path)
        // Depth-first traversal to populate ancestors from their child entries
        .contents_first(false)
        .follow_links(follow_links)
        // Start with the root directory (included)
        .min_depth(0);
    if let Some(max_depth) = max_depth {
        walkdir = walkdir.max_depth(max_depth);
    }

    for dir_entry in walkdir
        .into_iter()
        .filter_entry(|dir_entry| !is_excluded_dir_entry(dir_entry, excluded_paths))
    {
        if abort_flag.load(Ordering::Relaxed) {
            log::debug!("Aborting directory tree traversal");
            progress_event.abort();
            report_progress_fn(progress_event);
            return Ok(());
        }

        report_progress_fn(progress_event);

        let dir_entry = match dir_entry {
            Ok(dir_entry) => dir_entry,
            Err(err) => {
                if let Some(loop_ancestor) = err.loop_ancestor() {
                    log::info!(
                        "Cycle detected while visiting directory: {path}",
                        path = loop_ancestor.display()
                    );
                    // Skip and continue
                    progress_event.progress.entries.skipped += 1;
                    continue;
                }
                debug_assert!(err.io_error().is_some());
                debug_assert!(err.path().is_some());
                if let Some(path) = err.path() {
                    // The actual path is probably not mentioned in the I/O error
                    // and should be logged here.
                    // TODO: Propagate the path with the I/O error instead of only
                    // logging it here
                    log::warn!("Failed to visit directory: {path}", path = path.display());
                }
                // Propagate I/O error
                let io_error = err.into_io_error();
                debug_assert!(io_error.is_some());
                return Err(Error::from(io_error.expect("I/O error")));
            }
        };

        // Empty for the root directory, i.e. no ancestors
        let relative_path = dir_entry.relative_path();

        // Stack unwinding of ancestors that are not parents of this entry
        while ancestor_visitors.len() > dir_entry.depth() {
            let ancestor = ancestor_visitors.pop().expect("last ancestor visitor");
            if finish_ancestor(
                context,
                ancestor,
                directory_visitor,
                progress_event,
                report_progress_fn,
            )?
            .is_break()
            {
                return Ok(());
            }
        }
        if let Some((ancestor_path, ancestor_visitor)) = ancestor_visitors.last_mut() {
            // Visit child entry
            debug_assert!(relative_path.starts_with(&ancestor_path));
            log::debug!(
                "Visiting child entry of {ancestor_path}: {relative_path}",
                ancestor_path = ancestor_path.display(),
                relative_path = relative_path.display()
            );
            ancestor_visitor
                .visit_dir_entry(context, &dir_entry)
                .map_err(Into::into)?;
        }

        // Checking for `is_dir()` is sufficient when following symlinks
        debug_assert!(follow_links);
        if dir_entry.file_type().is_dir() {
            log::debug!(
                "Adding parent directory: {path}",
                path = relative_path.display()
            );
            let ancestor_visitor = directory_visitor.new_ancestor_visitor(&dir_entry);
            ancestor_visitors.push((relative_path.to_path_buf(), ancestor_visitor));
        } else {
            log::debug!(
                "Finished file entry: {path}",
                path = relative_path.display()
            );
            progress_event.progress.entries.finished += 1;
        }
    }

    // Stack unwinding of remaining ancestors
    while let Some(ancestor) = ancestor_visitors.pop() {
        if finish_ancestor(
            context,
            ancestor,
            directory_visitor,
            progress_event,
            report_progress_fn,
        )?
        .is_break()
        {
            return Ok(());
        }
    }
    Ok(())
}

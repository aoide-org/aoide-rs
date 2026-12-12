// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use walkdir::cursor::{CursorEntry, DirEntry};

use super::*;

/// Records the file names of all child entries per directory.
struct RecordingAncestorVisitor {
    child_names: Vec<String>,
}

impl AncestorVisitor<(), Vec<String>, Error> for RecordingAncestorVisitor {
    fn visit_dir_entry(&mut self, (): &mut (), entry: &CursorEntry<'_>) -> Result<()> {
        let dir_entry = entry.dir_entry();
        // Child entries are always visited with an open parent directory.
        let parent_dir = entry.parent().expect("parent directory");
        // Metadata relative to the parent directory follows symlinks.
        let metadata = parent_dir.metadata(dir_entry.file_name())?;
        assert_eq!(metadata.is_dir(), dir_entry.file_type().is_dir());
        self.child_names
            .push(dir_entry.file_name().to_str().unwrap().to_owned());
        Ok(())
    }

    fn finish(mut self, (): &mut ()) -> Result<Vec<String>> {
        self.child_names.sort_unstable();
        Ok(self.child_names)
    }
}

#[derive(Default)]
struct RecordingDirectoryVisitor {
    finished: Vec<(PathBuf, Vec<String>)>,
}

impl DirectoryVisitor for RecordingDirectoryVisitor {
    type AncestorVisitor = RecordingAncestorVisitor;
    type AncestorFinished = Vec<String>;
    type AfterAncestorFinishedError = Error;

    fn new_ancestor_visitor(&mut self, _dir_entry: &DirEntry<'_>) -> Self::AncestorVisitor {
        RecordingAncestorVisitor {
            child_names: Vec::new(),
        }
    }

    fn after_ancestor_finished(
        &mut self,
        path: &Path,
        ancestor_finished: Self::AncestorFinished,
    ) -> Result<AfterAncestorFinished> {
        self.finished.push((path.to_path_buf(), ancestor_finished));
        Ok(AfterAncestorFinished::Continue)
    }
}

fn touch(path: &Path) {
    fs::write(path, b"").unwrap();
}

fn visit(
    root_path: &Path,
    excluded_paths: &[DirPath<'_>],
) -> (Outcome, Vec<(PathBuf, Vec<String>)>, usize) {
    let mut directory_visitor = RecordingDirectoryVisitor::default();
    let mut num_reports = 0;
    let mut report_progress_fn = |_: &ProgressEvent| {
        num_reports += 1;
    };
    let (outcome, _elapsed) = visit_directories(
        &mut (),
        &root_path.into(),
        excluded_paths,
        None,
        &AtomicBool::new(false),
        &mut directory_visitor,
        &mut report_progress_fn,
    )
    .unwrap()
    .finish_and_report(&mut report_progress_fn);
    let mut finished = directory_visitor.finished;
    finished.sort_unstable();
    (outcome, finished, num_reports)
}

#[test]
fn visit_directories_skips_hidden_and_excluded_directories() {
    let root_dir = tempfile::tempdir().unwrap();
    let root_path = root_dir.path();
    fs::create_dir_all(root_path.join("a/b")).unwrap();
    fs::create_dir(root_path.join(".hidden")).unwrap();
    fs::create_dir(root_path.join("excluded")).unwrap();
    touch(&root_path.join("root.mp3"));
    // Hidden files are visited, only hidden directories are skipped.
    touch(&root_path.join(".hidden.mp3"));
    touch(&root_path.join("a/a.mp3"));
    touch(&root_path.join("a/b/b1.mp3"));
    touch(&root_path.join("a/b/b2.mp3"));
    touch(&root_path.join(".hidden/hidden.mp3"));
    touch(&root_path.join("excluded/excluded.mp3"));
    let excluded_path = root_path.join("excluded");

    let (outcome, finished, num_reports) = visit(root_path, &[excluded_path.as_path().into()]);

    assert_eq!(Completion::Finished, outcome.completion);
    assert_eq!(5, outcome.progress.entries.finished);
    assert_eq!(0, outcome.progress.entries.skipped);
    assert_eq!(3, outcome.progress.directories.finished);
    assert_eq!(
        vec![
            (
                PathBuf::new(),
                vec![
                    ".hidden.mp3".to_owned(),
                    "a".to_owned(),
                    "root.mp3".to_owned()
                ]
            ),
            (PathBuf::from("a"), vec!["a.mp3".to_owned(), "b".to_owned()]),
            (
                PathBuf::from("a/b"),
                vec!["b1.mp3".to_owned(), "b2.mp3".to_owned()]
            ),
        ],
        finished
    );
    // Throttled: The initial and the final report, but not one per entry.
    assert!(num_reports >= 2);
    assert!(num_reports < 8, "{num_reports}");
}

#[cfg(unix)]
#[test]
fn visit_directories_follows_symlinks_and_skips_cycles() {
    let root_dir = tempfile::tempdir().unwrap();
    let root_path = root_dir.path();
    let other_dir = tempfile::tempdir().unwrap();
    touch(&other_dir.path().join("linked.mp3"));
    std::os::unix::fs::symlink(other_dir.path(), root_path.join("link")).unwrap();
    // Cycle back to the root directory.
    std::os::unix::fs::symlink(root_path, root_path.join("cycle")).unwrap();

    let (outcome, finished, _) = visit(root_path, &[]);

    assert_eq!(Completion::Finished, outcome.completion);
    assert_eq!(1, outcome.progress.entries.finished);
    assert_eq!(1, outcome.progress.entries.skipped);
    // The symlink of the cycle is visited as an empty directory
    // and descending into it is skipped.
    assert_eq!(3, outcome.progress.directories.finished);
    assert_eq!(
        vec![
            (PathBuf::new(), vec!["cycle".to_owned(), "link".to_owned()]),
            (PathBuf::from("cycle"), vec![]),
            (PathBuf::from("link"), vec!["linked.mp3".to_owned()]),
        ],
        finished
    );
}

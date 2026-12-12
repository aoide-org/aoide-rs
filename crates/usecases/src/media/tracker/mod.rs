// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

pub mod count_sources_in_directories;
pub mod find_untracked_files;
pub mod import_files;
pub mod query_status;
pub mod relink;
pub mod scan_directories;
pub mod untrack_directories;

use std::time::Duration;

use aoide_core_api::media::tracker::{
    FsTraversalDirectoriesProgress, FsTraversalEntriesProgress, FsTraversalProgress,
};
use aoide_media_file::fs::visit;

pub use aoide_core_api::media::tracker::Progress;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsTraversalProgressEvent {
    pub elapsed: Duration,
    pub status: visit::Status,
    pub progress: FsTraversalProgress,
}

impl From<visit::ProgressEvent> for FsTraversalProgressEvent {
    fn from(from: visit::ProgressEvent) -> Self {
        let visit::ProgressEvent {
            started_at,
            status,
            progress:
                visit::Progress {
                    directories:
                        visit::DirectoriesProgress {
                            finished: directories_finished,
                        },
                    entries:
                        visit::EntriesProgress {
                            skipped: entries_skipped,
                            finished: entries_finished,
                        },
                },
        } = from;
        Self {
            elapsed: started_at.elapsed(),
            status,
            progress: FsTraversalProgress {
                directories: FsTraversalDirectoriesProgress {
                    finished: directories_finished,
                },
                entries: FsTraversalEntriesProgress {
                    skipped: entries_skipped,
                    finished: entries_finished,
                },
            },
        }
    }
}

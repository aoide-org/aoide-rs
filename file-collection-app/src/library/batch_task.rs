// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Shared logic of abortable batch tasks that operate on multiple tracks.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::anyhow;
use aoide::{
    CollectionUid,
    desktop_app::{ActionEffect, Environment},
};

use super::{Library, State};

/// Distinguishes the events of a pending batch task from those of previous tasks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BatchTaskId(u64);

impl BatchTaskId {
    #[must_use]
    const fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

/// The kind of a pending batch task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchTaskKind {
    ExportUnsynchronizedTracks,
    RevertUnsynchronizedTracks,
    UpdateTracks,
}

impl BatchTaskKind {
    /// Describes the pending activity for log messages.
    const fn activity(self) -> &'static str {
        match self {
            Self::ExportUnsynchronizedTracks => "exporting unsynchronized tracks",
            Self::RevertUnsynchronizedTracks => "reverting unsynchronized tracks",
            Self::UpdateTracks => "updating tracks",
        }
    }

    /// Describes the operation for log messages.
    const fn operation(self) -> &'static str {
        match self {
            Self::ExportUnsynchronizedTracks => "export of unsynchronized tracks",
            Self::RevertUnsynchronizedTracks => "revert of unsynchronized tracks",
            Self::UpdateTracks => "update of tracks",
        }
    }
}

impl Library {
    /// Check the preconditions for starting a batch task.
    ///
    /// Returns the UID of the current collection.
    pub(super) fn batch_task_collection_uid(&self) -> anyhow::Result<CollectionUid> {
        if !matches!(self.state, State::Idle) {
            return Err(anyhow!("already/still pending"));
        }
        self.shared_state
            .collection
            .read()
            .entity_uid()
            .cloned()
            .ok_or_else(|| anyhow!("no collection"))
    }

    /// Spawn a batch task and switch into the corresponding state.
    ///
    /// The preconditions must have been checked by invoking
    /// [`Self::batch_task_collection_uid()`] before.
    ///
    /// All events of the task must contain the id that is passed to
    /// `new_task` and returned.
    pub(super) fn spawn_batch_task<F, T>(
        &mut self,
        rt: &tokio::runtime::Handle,
        kind: BatchTaskKind,
        new_task: F,
    ) -> (ActionEffect, anyhow::Result<BatchTaskId>)
    where
        F: FnOnce(BatchTaskId, Arc<Environment>, Arc<AtomicBool>) -> T,
        T: Future<Output = ()> + Send + 'static,
    {
        debug_assert!(matches!(self.state, State::Idle));
        let abort_flag = Arc::new(AtomicBool::new(false));
        let id = self.last_batch_task_id.next();
        self.last_batch_task_id = id;
        rt.spawn(new_task(
            id,
            Arc::clone(self.env()),
            Arc::clone(&abort_flag),
        ));
        self.state = State::BatchTask {
            id,
            kind,
            abort_flag,
        };
        (ActionEffect::Changed, Ok(id))
    }

    /// Abort the pending batch task of the given kind.
    pub(super) fn abort_batch_task(&self, kind: BatchTaskKind) -> ActionEffect {
        match &self.state {
            State::BatchTask {
                kind: pending_kind,
                abort_flag,
                ..
            } if *pending_kind == kind => {
                log::info!("Aborting {operation}", operation = kind.operation());
                abort_flag.store(true, Ordering::Relaxed);
                ActionEffect::MaybeChanged
            }
            _ => {
                log::info!("Not {activity}", activity = kind.activity());
                ActionEffect::Unchanged
            }
        }
    }

    /// Return to idle after the pending batch task has finished.
    ///
    /// Ignores previous tasks that have been aborted and replaced.
    pub(super) fn batch_task_finished(&mut self, finished_id: BatchTaskId) -> ActionEffect {
        if !matches!(self.state, State::BatchTask { id, .. } if id == finished_id) {
            log::debug!("Ignoring finished batch task {finished_id:?}");
            return ActionEffect::Unchanged;
        }
        self.state = State::Idle;
        ActionEffect::Changed
    }
}

#[cfg(test)]
mod tests {
    use crate::test_util::TestDir;

    use super::*;

    fn spawn_task(library: &mut Library, kind: BatchTaskKind) -> BatchTaskId {
        let rt = tokio::runtime::Handle::current();
        let (_, result) = library.spawn_batch_task(&rt, kind, |_, _, _| std::future::ready(()));
        result.unwrap()
    }

    #[tokio::test]
    async fn finished_events_of_aborted_tasks_are_ignored() {
        let dir = TestDir::new("finished_events_of_aborted_tasks_are_ignored", &[]);
        let settings = dir.settings();
        let env = Environment::commission(&settings.create_database_config().unwrap()).unwrap();
        let mut library = Library::new(env, settings);
        let kind = BatchTaskKind::ExportUnsynchronizedTracks;

        let aborted_id = spawn_task(&mut library, kind);
        // Aborts the pending task.
        let _ = library.reset_music_dir();
        assert!(matches!(library.state, State::Idle));

        let pending_id = spawn_task(&mut library, kind);
        assert_ne!(aborted_id, pending_id);
        let _ = library.batch_task_finished(aborted_id);
        assert!(matches!(library.state, State::BatchTask { id, .. } if id == pending_id));
        let _ = library.batch_task_finished(pending_id);
        assert!(matches!(library.state, State::Idle));
    }
}

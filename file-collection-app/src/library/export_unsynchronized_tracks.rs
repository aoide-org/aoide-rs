// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Write the metadata of all unsynchronized tracks into their files.

use std::sync::Arc;

use aoide::{
    CollectionUid,
    backend_embedded::batch::export_unsynchronized_tracks::export_unsynchronized_tracks,
    desktop_app::ActionEffect, storage_sqlite::connection::pool::gatekeeper::Gatekeeper,
};

// Re-exports
pub use aoide::backend_embedded::batch::export_unsynchronized_tracks::{
    Completion, Outcome, Progress,
};

use super::{
    Event, EventEmitter, Library,
    batch_task::{BatchTaskId, BatchTaskKind},
    track_edit::export_params,
};

impl Library {
    /// Spawn a task for writing the metadata of all unsynchronized tracks into their files.
    ///
    /// Emits [`Event::ExportUnsynchronizedTracksProgress`] while running and
    /// [`Event::ExportUnsynchronizedTracksFinished`] when finished.
    pub fn export_unsynchronized_tracks<E>(
        &mut self,
        rt: &tokio::runtime::Handle,
        event_emitter: &E,
    ) -> (ActionEffect, anyhow::Result<BatchTaskId>)
    where
        E: EventEmitter + Clone + 'static,
    {
        let collection_uid = match self.batch_task_collection_uid() {
            Ok(collection_uid) => collection_uid,
            Err(err) => return (ActionEffect::Unchanged, Err(err)),
        };
        let event_emitter = event_emitter.clone();
        self.spawn_batch_task(
            rt,
            BatchTaskKind::ExportUnsynchronizedTracks,
            |task_id, env, abort_flag| async move {
                let report_progress_fn =
                    {
                        let event_emitter = event_emitter.clone();
                        move |progress| {
                            drop(event_emitter.emit_event(
                                Event::ExportUnsynchronizedTracksProgress { task_id, progress },
                            ));
                        }
                    };
                let result = export_unsynchronized_tracks(
                    env.db_gatekeeper(),
                    collection_uid,
                    export_params(),
                    report_progress_fn,
                    abort_flag,
                )
                .await
                .map_err(Into::into);
                drop(
                    event_emitter.emit_event(Event::ExportUnsynchronizedTracksFinished {
                        task_id,
                        result: Box::new(result),
                    }),
                );
            },
        )
    }

    /// Count all unsynchronized tracks of the current collection.
    ///
    /// Emits [`Event::UnsynchronizedTracksCounted`] when finished.
    ///
    /// Returns [`ActionEffect::Unchanged`] without a collection.
    pub fn count_unsynchronized_tracks<E>(
        &self,
        rt: &tokio::runtime::Handle,
        event_emitter: &E,
        request_id: u64,
    ) -> ActionEffect
    where
        E: EventEmitter + Clone + 'static,
    {
        let Some(collection_uid) = self.shared_state.collection.read().entity_uid().cloned() else {
            return ActionEffect::Unchanged;
        };
        rt.spawn({
            let env = Arc::clone(self.env());
            let event_emitter = event_emitter.clone();
            async move {
                let result = count_unsynchronized_tracks(env.db_gatekeeper(), collection_uid).await;
                drop(
                    event_emitter
                        .emit_event(Event::UnsynchronizedTracksCounted { request_id, result }),
                );
            }
        });
        ActionEffect::MaybeChanged
    }

    /// Abort the pending task after the current track has been written.
    pub fn export_unsynchronized_tracks_abort(&self) -> ActionEffect {
        self.abort_batch_task(BatchTaskKind::ExportUnsynchronizedTracks)
    }

    pub(crate) fn export_unsynchronized_tracks_finished(
        &mut self,
        task_id: BatchTaskId,
    ) -> ActionEffect {
        self.batch_task_finished(task_id)
    }
}

pub(super) async fn count_unsynchronized_tracks(
    db_gatekeeper: &Gatekeeper,
    collection_uid: CollectionUid,
) -> anyhow::Result<usize> {
    aoide::backend_embedded::track::find_unsynchronized(
        db_gatekeeper,
        collection_uid,
        Default::default(),
        Default::default(),
    )
    .await
    .map(|tracks| tracks.len())
    .map_err(Into::into)
}

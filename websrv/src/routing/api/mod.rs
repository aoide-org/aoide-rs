// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use aoide_storage_sqlite::connection::pool::gatekeeper::Gatekeeper;
use axum::extract::FromRef;
use utoipa_axum::router::OpenApiRouter;

mod collection;
mod media_source;
mod media_tracker;
mod playlist;
pub(crate) mod storage;
mod track;

/// Flag for aborting the currently running, long-running task.
#[derive(Debug, Clone, Default)]
pub(crate) struct AbortFlag {
    abort: Arc<AtomicBool>,
    terminating: Arc<AtomicBool>,
}

impl AbortFlag {
    /// Reset the flag when starting a new task.
    ///
    /// Has no effect after [`Self::terminate()`].
    fn reset(&self) {
        // The sequentially consistent ordering ensures that a concurrent
        // termination is never missed.
        self.abort.store(false, Ordering::SeqCst);
        if self.terminating.load(Ordering::SeqCst) {
            self.abort.store(true, Ordering::SeqCst);
        }
    }

    fn abort(&self) {
        self.abort.store(true, Ordering::Relaxed);
    }

    /// Abort both the current task and all subsequent tasks.
    pub(crate) fn terminate(&self) {
        self.terminating.store(true, Ordering::SeqCst);
        self.abort.store(true, Ordering::SeqCst);
    }
}

impl Deref for AbortFlag {
    type Target = AtomicBool;

    fn deref(&self) -> &Self::Target {
        &self.abort
    }
}

#[derive(Clone, FromRef)]
struct ApiState {
    gatekeeper: Arc<Gatekeeper>,
    abort_flag: AbortFlag,
    media_tracker_progress: media_tracker::SharedProgress,
}

pub(crate) fn create_router<S>(
    gatekeeper: Arc<Gatekeeper>,
    abort_flag: AbortFlag,
) -> OpenApiRouter<S> {
    log::info!("Creating API routes");

    let state = ApiState {
        gatekeeper,
        abort_flag,
        media_tracker_progress: Default::default(),
    };

    OpenApiRouter::new()
        .nest("/c", collection::router())
        .nest("/c/{collectionUid}/mt", media_tracker::collected_router())
        .nest("/c/{collectionUid}/ms", media_source::collected_router())
        .nest("/c/{collectionUid}/t", track::collected_router())
        .nest("/c/{collectionUid}/p", playlist::collected_router())
        .nest("/mt", media_tracker::router())
        .nest("/t", track::router())
        .nest("/p", playlist::router())
        .nest("/storage", storage::router())
        .with_state(state)
}

#[cfg(test)]
mod tests;

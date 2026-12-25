// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::ops::{Add, AddAssign};

use discro::{ModifiedStatus, Publisher};
use tokio::{
    runtime::Handle,
    task::{AbortHandle, JoinHandle},
};

pub use aoide_backend_embedded::Environment;

pub mod fs;

/// Collection management
pub mod collection;

/// Settings management
pub mod settings;

/// Track management
pub mod track;

#[derive(Debug)]
pub enum JoinedTask<T> {
    Completed(T),
    Cancelled,
    Panicked(anyhow::Error),
}

impl<T> JoinedTask<T> {
    pub async fn join(handle: JoinHandle<T>) -> Self {
        match handle.await {
            Ok(output) => Self::Completed(output),
            Err(err) => {
                if err.is_cancelled() {
                    Self::Cancelled
                } else {
                    debug_assert!(err.is_panic());
                    Self::Panicked(err.into())
                }
            }
        }
    }
}

/// Spawn a worker task together with a supervisor task that awaits it.
///
/// Invokes `on_joined` after the worker task has finished for any reason,
/// i.e. also if it has been aborted or panicked.
pub(crate) fn spawn_supervised_task<T>(
    rt: &Handle,
    worker: impl Future<Output = T> + Send + 'static,
    on_joined: impl FnOnce(JoinedTask<T>) + Send + 'static,
) -> AbortHandle
where
    T: Send + 'static,
{
    let worker_task = rt.spawn(worker);
    let abort_worker_task = worker_task.abort_handle();
    let _supervisor_task = rt.spawn(async move {
        on_joined(JoinedTask::join(worker_task).await);
    });
    abort_worker_task
}

impl<T> From<T> for JoinedTask<T> {
    fn from(completed: T) -> Self {
        Self::Completed(completed)
    }
}

#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionEffect {
    /// The state of the action's target is unchanged.
    ///
    /// The action has been rejected or has no effect.
    ///
    /// Must not be returned if the state has changed.
    Unchanged,
    /// The state of the action's target might have changed.
    ///
    /// If unsure use this variant. In this case the caller must account for any effect,
    /// both unchanged and changed.
    MaybeChanged,
    /// The state of the action's target has changed.
    ///
    /// Must not be returned if the state is unchanged.
    Changed,
}

impl Add for ActionEffect {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        match (self, rhs) {
            (Self::Unchanged, Self::Unchanged) => Self::Unchanged,
            (Self::MaybeChanged, Self::Unchanged | Self::MaybeChanged)
            | (Self::Unchanged, Self::MaybeChanged) => Self::MaybeChanged,
            (Self::Changed, _) | (_, Self::Changed) => Self::Changed,
        }
    }
}

impl AddAssign for ActionEffect {
    fn add_assign(&mut self, rhs: Self) {
        *self = self.add(rhs);
    }
}

impl ModifiedStatus for ActionEffect {
    fn is_modified(&self) -> bool {
        match self {
            Self::Unchanged => false,
            Self::MaybeChanged | Self::Changed => true,
        }
    }
}

struct ActionEffectResult<Result>(ActionEffect, Result);

impl<Result> ModifiedStatus for ActionEffectResult<Result> {
    fn is_modified(&self) -> bool {
        self.0.is_modified()
    }
}

pub(crate) fn modify_shared_state_action_effect_result<State, Result>(
    shared_state: &Publisher<State>,
    modify_state: impl FnOnce(&mut State) -> (ActionEffect, Result),
) -> (ActionEffect, Result) {
    let ActionEffectResult(effect, result) = shared_state.modify(|state| {
        let (effect, result) = modify_state(state);
        ActionEffectResult(effect, result)
    });
    (effect, result)
}

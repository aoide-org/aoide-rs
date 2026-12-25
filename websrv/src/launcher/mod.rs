// aoide.org - Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::thread::JoinHandle;

use tokio::sync::mpsc;

use crate::{
    config::Config,
    runtime::{Command as RuntimeCommand, State as RuntimeState, run},
};

#[cfg(feature = "launcher-ui")]
pub(crate) mod ui;

#[derive(Debug, Clone, Copy)]
pub(crate) enum State {
    Idle,
    Running(RuntimeState),
    Terminating,
}

#[derive(Debug)]
enum InternalState {
    Idle,
    Running {
        current_state_rx: discro::Subscriber<State>,
        runtime_command_tx: mpsc::UnboundedSender<RuntimeCommand>,

        // Keep the Tokio runtime alive while running.
        //
        // Only `None` after it has been taken on termination.
        runtime: Option<Box<tokio::runtime::Runtime>>,
    },
}

#[derive(Debug)]
pub(crate) struct Launcher {
    state: InternalState,
}

impl Launcher {
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self {
            state: InternalState::Idle,
        }
    }

    #[must_use]
    pub(crate) fn state(&self) -> State {
        match &self.state {
            InternalState::Idle => State::Idle,
            InternalState::Running {
                current_state_rx, ..
            } => *current_state_rx.read(),
        }
    }

    #[must_use]
    pub(crate) fn runtime_handle(&self) -> Option<&tokio::runtime::Handle> {
        match &self.state {
            InternalState::Idle => None,
            InternalState::Running { runtime, .. } => {
                runtime.as_deref().map(tokio::runtime::Runtime::handle)
            }
        }
    }

    pub(crate) fn launch_runtime(
        &mut self,
        config: Config,
        mut on_state_changed: impl FnMut(State) + Send + 'static,
    ) -> anyhow::Result<JoinHandle<anyhow::Result<()>>> {
        if !matches!(self.state(), State::Idle) {
            anyhow::bail!("invalid state: {:?}", self.state());
        }

        let runtime = tokio::runtime::Runtime::new()?;

        let (runtime_command_tx, runtime_command_rx) = mpsc::unbounded_channel();
        let current_runtime_state_tx = discro::Publisher::new(None);
        let current_state_tx = discro::Publisher::new(State::Idle);
        let current_state_rx = current_state_tx.subscribe_changed();
        runtime.spawn({
            let mut current_runtime_state_rx = current_runtime_state_tx.subscribe_changed();
            async move {
                while current_runtime_state_rx.changed().await.is_ok() {
                    let Some(runtime_state) = *current_runtime_state_rx.read_ack() else {
                        continue;
                    };
                    let state = State::Running(runtime_state);
                    current_state_tx.write(state);
                    on_state_changed(state);
                }
                log::debug!("Stop listening for state changes after runtime has been terminated");
                current_state_tx.write(State::Terminating);
                on_state_changed(State::Terminating);
            }
        });

        let join_handle = std::thread::spawn({
            let tokio_rt = runtime.handle().clone();
            move || tokio_rt.block_on(run(config, runtime_command_rx, current_runtime_state_tx))
        });

        self.state = InternalState::Running {
            current_state_rx,
            runtime_command_tx,
            runtime: Some(Box::new(runtime)),
        };

        Ok(join_handle)
    }

    pub(crate) fn terminate_runtime(&mut self) -> anyhow::Result<()> {
        match &mut self.state {
            InternalState::Idle => anyhow::bail!("invalid state: {:?}", self.state()),
            InternalState::Running {
                runtime_command_tx, ..
            } => {
                if let Err(command) = runtime_command_tx.send(RuntimeCommand::Terminate) {
                    anyhow::bail!(
                        "failed to send command {command:?} in state {:?}",
                        self.state()
                    );
                }
            }
        }
        Ok(())
    }

    /// Take the Tokio runtime out of the terminating launcher.
    ///
    /// Dropping the runtime blocks until all blocking tasks have finished. The
    /// caller must not hold the lock of a shared launcher while dropping it.
    #[cfg_attr(not(feature = "launcher-ui"), expect(unused))]
    pub(crate) fn take_runtime_on_termination(&mut self) -> Option<Box<tokio::runtime::Runtime>> {
        debug_assert!(matches!(self.state(), State::Terminating));
        match &mut self.state {
            InternalState::Idle => None,
            InternalState::Running { runtime, .. } => runtime.take(),
        }
    }

    #[cfg_attr(not(feature = "launcher-ui"), expect(unused))]
    pub(crate) fn reset_on_termination(&mut self) {
        debug_assert!(matches!(self.state(), State::Terminating));
        self.state = InternalState::Idle;
    }
}

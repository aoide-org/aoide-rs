// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{env::current_exe, fs, path::PathBuf, sync::Arc, thread::JoinHandle};

use directories::ProjectDirs;
use tokio::signal;

use crate::{
    config::Config,
    launcher::{Launcher, State},
    runtime::State as RuntimeState,
};

mod config;
mod env;
mod launcher;
mod openapi;
mod routing;
mod runtime;

#[cfg(feature = "mimalloc")]
#[global_allocator]
static MIMALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[must_use]
pub const fn app_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

#[must_use]
pub fn app_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("org", "aoide", app_name())
}

#[must_use]
fn config_file_path(app_dirs: &ProjectDirs) -> PathBuf {
    app_dirs.config_dir().join("config.ron")
}

#[must_use]
pub fn load_app_config(app_dirs: &ProjectDirs) -> Config {
    let file_path = config_file_path(app_dirs);
    log::info!(
        "Loading configuration from file: {file_path}",
        file_path = file_path.display()
    );
    match fs::read(&file_path) {
        Ok(bytes) => ron::de::from_bytes(&bytes)
            .map_err(|err| {
                log::warn!("Failed to parse configuration data: {err}");
            })
            .unwrap_or_default(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(err) => {
            log::warn!("Failed to read configuration data from file: {err}");
            Default::default()
        }
    }
}

pub fn save_app_config(app_dirs: &ProjectDirs, config: &Config) {
    let file_path = config_file_path(app_dirs);
    log::info!(
        "Saving current configuration into file: {file_path}",
        file_path = file_path.display()
    );
    let mut text = String::new();
    if let Err(err) = ron::ser::to_writer_pretty(&mut text, &config, Default::default()) {
        log::warn!("Failed to store configuration data: {err}");
        return;
    }
    if let Some(parent_path) = file_path.parent()
        && let Err(err) = fs::create_dir_all(parent_path)
    {
        log::warn!("Failed to create parent directories for configuration file: {err}");
    }
    if let Err(err) = fs::write(&file_path, &text) {
        log::warn!("Failed to write configuration data into file: {err}");
    }
}

/// Save the configuration on exit unless it is only temporary.
fn save_or_discard_app_config(config: &Config, save: bool) {
    if !save {
        log::info!("Discarding current configuration");
        return;
    }
    if let Some(app_dirs) = app_dirs() {
        save_app_config(&app_dirs, config);
    }
}

pub fn join_runtime_thread(join_handle: JoinHandle<anyhow::Result<()>>) -> anyhow::Result<()> {
    log::info!("Awaiting termination of runtime thread");
    match join_handle.join() {
        Ok(Ok(())) => {
            log::info!("Runtime thread terminated");
            Ok(())
        }
        Ok(Err(err)) => {
            log::warn!("Runtime thread terminated with error: {err}");
            Err(err)
        }
        Err(err) => {
            let err = anyhow::anyhow!("failed to await termination of runtime thread: {err:?}");
            log::error!("{err}");
            Err(err)
        }
    }
}

type LauncherMutex = parking_lot::Mutex<Launcher>;

fn main() {
    env::init_environment();

    if let Err(err) = env::init_tracing_and_logging() {
        eprintln!("Failed to initialize tracing and logging: {err}");
        return;
    }

    if let Ok(exe_path) = current_exe() {
        log::info!("Executable: {exe_path}", exe_path = exe_path.display());
    }
    log::info!("Version: {version}", version = env!("CARGO_PKG_VERSION"));

    let initial_config: Config = if env::parse_default_config().unwrap_or(false) {
        log::info!("Using initial default configuration");
        Default::default()
    } else {
        app_dirs().as_ref().map_or_default(load_app_config)
    };
    log::debug!("Initial configuration: {initial_config:?}");

    // Override config with environment variables
    log::info!("Patching configuration from .env file and environment variables");
    let mut config = initial_config.clone();
    env::parse_config_into(&mut config);
    let save_config_on_exit = if config == initial_config {
        true
    } else {
        log::debug!("Patched configuration: {config:?}");
        // Don't save on exit if using a temporary configuration
        false
    };

    let launcher = Arc::new(LauncherMutex::new(Launcher::new()));

    #[cfg(feature = "launcher-ui")]
    if !env::parse_launch_headless().unwrap_or(false) {
        log::info!("Running launcher UI");
        let config = config.clone();
        if let Err(err) = eframe::run_native(
            app_name(),
            eframe::NativeOptions::default(),
            Box::new({
                let launcher = Arc::clone(&launcher);
                move |creation_context| {
                    launcher::ui::close_on_shutdown_signal(creation_context.egui_ctx.clone());
                    Ok(Box::new(launcher::ui::App::new(
                        launcher,
                        config,
                        save_config_on_exit,
                    )))
                }
            }),
        ) {
            log::error!("Failed to run launcher UI: {err}");
        }
        log::info!("Exiting");
        return;
    }

    run_headless(launcher, config, save_config_on_exit);
    log::info!("Exiting");
}

#[expect(clippy::needless_pass_by_value)] // consume arguments
fn run_headless(launcher: Arc<LauncherMutex>, config: Config, save_config_on_exit: bool) {
    log::info!("Running headless");

    log::info!("Launching runtime");
    let runtime_thread = {
        let mut launcher_locked = launcher.lock();
        match launcher_locked.launch_runtime(config.clone(), |state| {
            if let State::Running(RuntimeState::Listening { socket_addr }) = state {
                // Publish socket address on stdout
                println!("{socket_addr}");
            }
        }) {
            Ok(join_handle) => {
                if let Some(rt_handle) = launcher_locked.runtime_handle() {
                    rt_handle.spawn({
                        let launcher = Arc::clone(&launcher);
                        async move {
                            shutdown_signal().await;
                            if let Err(err) = launcher.lock().terminate_runtime() {
                                log::error!("Failed to terminate runtime: {err}");
                            }
                        }
                    });
                }
                join_handle
            }
            Err(err) => {
                log::error!("Failed to launch runtime: {err}");
                return;
            }
        }
    };

    log::info!("Suspending main thread");
    // This method will log all outcomes
    join_runtime_thread(runtime_thread).ok();
    log::info!("Resuming main thread");

    save_or_discard_app_config(&config, save_config_on_exit);
}

async fn shutdown_signal() {
    let ctrl_c = async {
        log::info!("Installing Ctrl+C signal handler");
        signal::ctrl_c()
            .await
            .expect("installed Ctrl+C signal handler");
    };

    #[cfg(unix)]
    let terminate = async {
        log::info!("Installing termination signal handler");
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("installed termination signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    log::info!("Listening for shutdown signals");
    tokio::select! {
        () = ctrl_c => (),
        () = terminate => (),
    }
    log::info!("Received shutdown signal");
}

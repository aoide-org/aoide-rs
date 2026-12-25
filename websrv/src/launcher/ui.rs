// aoide.org - Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{ffi::OsStr, sync::Arc, thread::JoinHandle, time::Duration};

use aoide_storage_sqlite::connection::Storage as SqliteDatabaseStorage;
use eframe::Frame;
use egui::{Button, CentralPanel, Context, Panel, TextEdit, Ui, ViewportCommand, ViewportId};
use parking_lot::Mutex;
use rfd::FileDialog;

use crate::{
    LauncherMutex,
    config::{Config, EndpointConfig},
    join_runtime_thread,
    launcher::State as LauncherState,
    runtime::State as RuntimeState,
    save_or_discard_app_config, shutdown_signal,
};

/// Editable text fields of the configuration.
#[derive(Debug)]
struct ConfigForm {
    ip_addr: String,
    port: String,
    sqlite_storage: String,
}

impl From<&Config> for ConfigForm {
    fn from(from: &Config) -> Self {
        let EndpointConfig { ip_addr, port } = from.network.endpoint;
        Self {
            ip_addr: ip_addr.to_string(),
            port: port.to_string(),
            sqlite_storage: from.database.connection.storage.to_string(),
        }
    }
}

impl ConfigForm {
    /// Update the configuration with all valid inputs.
    ///
    /// The endpoint is only updated if both the IP address and the port are valid.
    fn apply_to(&self, config: &mut Config) {
        let Self {
            ip_addr,
            port,
            sqlite_storage,
        } = self;
        if let (Ok(ip_addr), Ok(port)) = (ip_addr.trim().parse(), port.trim().parse()) {
            config.network.endpoint = EndpointConfig { ip_addr, port };
        }
        let Ok(storage) = sqlite_storage.parse();
        config.database.connection.storage = storage;
    }
}

/// Close the main window gracefully when receiving a shutdown signal.
///
/// The signals are received independently of the launched runtime, which
/// only exists while the server is running.
pub(crate) fn close_on_shutdown_signal(ctx: Context) {
    std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
        {
            Ok(runtime) => runtime,
            Err(err) => {
                log::error!("Failed to listen for shutdown signals: {err}");
                return;
            }
        };
        runtime.block_on(shutdown_signal());
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
        // Ensure that the command is processed even if a concurrent
        // repaint has just finished before the command was enqueued.
        ctx.request_repaint();
    });
}

#[derive(Debug)]
pub(crate) struct App {
    launcher: Arc<LauncherMutex>,
    last_config: Config,
    save_config_on_exit: bool,
    state: State,
    config_form: ConfigForm,
    last_error: Arc<Mutex<Option<String>>>,
}

#[derive(Debug)]
enum State {
    Idle,
    Running {
        runtime_thread: JoinHandle<anyhow::Result<()>>,
    },
    Terminated,
}

impl App {
    pub(crate) fn new(
        launcher: Arc<LauncherMutex>,
        config: Config,
        save_config_on_exit: bool,
    ) -> Self {
        let config_form = ConfigForm::from(&config);
        Self {
            launcher,
            last_config: config,
            save_config_on_exit,
            state: State::Idle,
            config_form,
            last_error: Arc::new(Mutex::new(None)),
        }
    }

    fn resync_state_on_update(&mut self, ctx: &Context) {
        let launcher = self.launcher.lock();
        let launcher_state = launcher.state();
        if matches!(self.state, State::Terminated) {
            if matches!(launcher_state, LauncherState::Idle) {
                // Resync the app state with the launcher state. This is required,
                // because the launcher state is reset in a detached thread that
                // joins the runtime thread and then finally triggers a repaint.
                self.state = State::Idle;
            }
        } else if matches!(launcher_state, LauncherState::Terminating) {
            // If startup fails the launcher may terminate itself unattended
            drop(launcher);
            self.on_launcher_terminating(ctx);
        }
    }

    fn show_config_grid(&mut self, ui: &mut Ui) {
        let editing_enabled = matches!(self.state, State::Idle);

        ui.label("Network IP:");
        ui.add_enabled(
            editing_enabled,
            TextEdit::singleline(&mut self.config_form.ip_addr).hint_text(
                "IPv6/IPv4 address, e.g a wildcard address like \"::\" (IPv6) or \"0.0.0.0\" \
                 (IPv4))",
            ),
        );
        ui.end_row();

        ui.label("Network port:");
        ui.add_enabled(
            editing_enabled,
            TextEdit::singleline(&mut self.config_form.port)
                .hint_text("port number, e.g. 8080 or 0 (ephemeral port)"),
        );
        ui.end_row();

        ui.label("SQLite database:");
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_enabled(
                editing_enabled,
                TextEdit::singleline(&mut self.config_form.sqlite_storage).hint_text(format!(
                    ".sqlite file or {storage}",
                    storage = SqliteDatabaseStorage::InMemory
                )),
            );
            if ui
                .add_enabled(editing_enabled, Button::new("Select..."))
                .clicked()
            {
                let mut file_dialog = FileDialog::new()
                    .set_title("Select SQLite database file")
                    .add_filter("SQLite files", &["sqlite"])
                    .add_filter("All files", &["*"]);
                if let Ok(SqliteDatabaseStorage::File { path: file_path }) =
                    self.config_form.sqlite_storage.parse()
                {
                    if file_path.is_file() {
                        if let Some(file_name) = file_path.file_name().and_then(OsStr::to_str) {
                            file_dialog = file_dialog.set_file_name(file_name);
                        }
                        if let Some(parent_path) = file_path.parent() {
                            file_dialog = file_dialog.set_directory(parent_path);
                        }
                    } else if file_path.is_dir() {
                        file_dialog = file_dialog.set_directory(&file_path);
                    }
                }
                if let Some(file_name) = file_dialog.pick_file() {
                    self.config_form.sqlite_storage = file_name.display().to_string();
                }
            }
        });
        ui.end_row();

        if ui
            .add_enabled(editing_enabled, Button::new("Reset to defaults"))
            .clicked()
        {
            self.config_form = ConfigForm::from(&Config::default());
        }
        ui.end_row();
    }

    fn show_launch_controls(&mut self, ui: &mut Ui) {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let launcher_state = self.launcher.lock().state();
            let stop_button_text = match launcher_state {
                LauncherState::Running(RuntimeState::Stopping | RuntimeState::Terminating) => {
                    "Stopping..."
                }
                _ => "Stop",
            };
            let stop_button_enabled = matches!(self.state, State::Running { .. })
                && matches!(
                    launcher_state,
                    LauncherState::Running(
                        RuntimeState::Launching
                            | RuntimeState::Starting
                            | RuntimeState::Listening { .. }
                    )
                );
            if ui
                .add_enabled(stop_button_enabled, Button::new(stop_button_text))
                .clicked()
            {
                self.on_stop(ui.ctx());
            }

            let start_button_text = match launcher_state {
                LauncherState::Running(RuntimeState::Launching | RuntimeState::Starting) => {
                    "Starting..."
                }
                _ => "Start",
            };
            let start_button_enabled = matches!(self.state, State::Idle);
            if ui
                .add_enabled(start_button_enabled, Button::new(start_button_text))
                .clicked()
            {
                self.on_start(ui.ctx());
            }
        });
    }

    fn on_start(&mut self, ctx: &Context) {
        debug_assert!(matches!(self.state, State::Idle));
        let mut next_config = self.last_config.clone();
        self.config_form.apply_to(&mut next_config);
        let mut launcher = self.launcher.lock();
        *self.last_error.lock() = None;
        match launcher.launch_runtime(next_config.clone(), {
            let ctx = ctx.clone();
            move |state| {
                log::debug!("Launcher state changed: {state:?}");
                ctx.request_repaint();
            }
        }) {
            Ok(runtime_thread) => {
                drop(launcher);
                self.config_form = ConfigForm::from(&next_config);
                self.last_config = next_config;
                self.state = State::Running { runtime_thread };
                ctx.request_repaint();
            }
            Err(err) => {
                log::warn!("Failed to launch runtime: {err}");
            }
        }
    }

    fn on_stop(&mut self, ctx: &Context) {
        debug_assert!(matches!(self.state, State::Running { .. }));
        if let Err(err) = self.launcher.lock().terminate_runtime() {
            log::error!("Failed to terminate runtime: {err}");
            return;
        }
        self.on_launcher_terminating(ctx);
    }

    fn on_launcher_terminating(&mut self, ctx: &Context) {
        if let State::Running { runtime_thread } =
            std::mem::replace(&mut self.state, State::Terminated)
        {
            // Join runtime thread in a detached thread
            std::thread::spawn({
                let launcher = Arc::clone(&self.launcher);
                let last_error = Arc::clone(&self.last_error);
                let ctx = ctx.clone();
                move || {
                    *last_error.lock() = join_runtime_thread(runtime_thread)
                        .err()
                        .map(|err| err.to_string());
                    ctx.request_repaint();
                    while !matches!(launcher.lock().state(), LauncherState::Terminating) {
                        log::debug!("Awaiting termination of launcher...");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    log::debug!("Launcher is terminating");
                    // Dropping the runtime might block and must not happen while
                    // the launcher is locked, which would freeze the UI.
                    let runtime = launcher.lock().take_runtime_on_termination();
                    drop(runtime);
                    launcher.lock().reset_on_termination();
                    // The application state will be re-synchronized during
                    // the next invocation of update().
                    ctx.request_repaint();
                }
            });
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        let App {
            launcher,
            last_config,
            save_config_on_exit,
            state,
            ..
        } = self;
        let state = std::mem::replace(state, State::Idle);
        if let State::Running { runtime_thread } = state {
            let mut launcher = launcher.lock();
            match launcher.state() {
                LauncherState::Idle
                | LauncherState::Running(RuntimeState::Terminating)
                | LauncherState::Terminating => (),
                LauncherState::Running(_) => {
                    if let Err(err) = launcher.terminate_runtime() {
                        log::error!("Failed to terminate runtime on exit: {err}");
                    }
                }
            }
            *self.last_error.lock() = join_runtime_thread(runtime_thread)
                .err()
                .map(|err| err.to_string());
        }
        save_or_discard_app_config(last_config, *save_config_on_exit);
    }

    fn logic(&mut self, ctx: &Context, _frame: &mut Frame) {
        self.resync_state_on_update(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut Frame) {
        Panel::top("config-panel").show(ui, |ui| {
            egui::Grid::new("config_grid")
                .num_columns(2)
                .spacing([40.0, 4.0])
                .striped(true)
                .show(ui, |ui| {
                    self.show_config_grid(ui);
                });
        });
        CentralPanel::default().show(ui, |ui| {
            Panel::top("launch-controls").show(ui, |ui| {
                self.show_launch_controls(ui);
            });
        });
        Panel::bottom("status-panel").show(ui, |ui| {
            egui::Grid::new("config_grid")
                .num_columns(2)
                .spacing([40.0, 4.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label("Current state:");
                    ui.label(format!("{:?}", self.launcher.lock().state()));
                    ui.end_row();

                    ui.label("Last error:");
                    let last_error = self.last_error.lock();
                    if let Some(last_error) = last_error.as_deref() {
                        ui.label(last_error);
                    }
                });
        });
    }
}

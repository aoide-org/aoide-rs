// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::sync::mpsc;

use eframe::{CreationContext, Frame};
use egui::Ui;

mod message;
pub(crate) use self::message::{
    Action, CollectionAction, EditorSettingsAction, Event, LibraryAction, Message, MessageSender,
    MusicDirectoryAction, PlayerAction, PlaylistAction, TagCloudAction, TrackEditAction,
    TrackListColumnsAction, TrackSearchAction, TrackSearchFetchedItems, TrackSelectionAction,
    ViewSettingsAction,
};

mod model;
pub(crate) use self::model::{
    Model, ModelMode, MusicDirSelection, TrackEditor, TrackEditorState, TrackSearchEdit,
    TrackSearchMode, TrackSelection, TrackSelectionState,
};

mod update;
use self::update::UpdateContext;

mod render;
use self::render::RenderContext;

mod settings_file;

mod editor_settings;
pub(crate) use self::editor_settings::EditorSettings;

mod view_settings;
pub(crate) use self::view_settings::ViewSettings;

mod tag_cloud;
pub(crate) use self::tag_cloud::TagCloud;

mod player_panel;
pub(crate) use self::player_panel::Playback;

mod playlist_editor;
pub(crate) use self::playlist_editor::PlaylistEditor;

mod track_editor;

mod track_list;
pub(crate) use self::track_list::{TrackListColumn, TrackListColumns};

mod track_selection_editor;

mod pending_request;
use self::pending_request::PendingRequest;

mod pending_edits;
use self::pending_edits::PendingEdits;
pub(crate) use self::pending_edits::{CloseState, ModifiedTrackCount};

/// UI data bindings
///
/// Stores user input and other mutable UI state that needs to be preserved
/// between frames.
#[derive(Debug, Default)]
struct UiData {
    track_search_input: String,
    editor_draft: Option<track_editor::TrackEditorDraft>,
    selection_draft: track_selection_editor::TrackSelectionDraft,
    track_list_table: track_list::TrackListTableState,
    playlist_draft: playlist_editor::PlaylistDraft,
}

#[expect(missing_debug_implementations)]
pub struct App {
    rt: tokio::runtime::Handle,

    msg_rx: mpsc::Receiver<Message>,
    msg_tx: MessageSender,

    mdl: Model,

    ui_data: UiData,
}

impl App {
    #[must_use]
    pub(crate) fn new(ctx: &CreationContext<'_>, rt: tokio::runtime::Handle, mdl: Model) -> Self {
        Self::with_context(ctx.egui_ctx.clone(), rt, mdl)
    }

    #[must_use]
    fn with_context(ctx: egui::Context, rt: tokio::runtime::Handle, mdl: Model) -> Self {
        // Replaced by the persistent font size, see `ViewSettingsAction`.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        view_settings::increase_dark_mode_contrast(&ctx);
        mdl.view_settings.apply(&ctx);
        let (msg_tx, msg_rx) = mpsc::channel();
        let msg_tx = MessageSender::new(ctx, msg_tx);
        mdl.library
            .spawn_background_tasks(&rt, mdl.settings_dir.clone());
        mdl.library.spawn_event_tasks(&rt, &msg_tx);
        Self {
            rt,
            msg_rx,
            msg_tx,
            mdl,
            ui_data: Default::default(),
        }
    }

    const fn update(&mut self) -> (&mpsc::Receiver<Message>, UpdateContext<'_>) {
        let Self {
            rt,
            msg_rx,
            msg_tx,
            mdl,
            ..
        } = self;
        let ctx = UpdateContext { rt, msg_tx, mdl };
        (msg_rx, ctx)
    }

    const fn render(&mut self) -> RenderContext<'_> {
        let Self {
            msg_tx,
            mdl,
            ui_data,
            ..
        } = self;
        RenderContext {
            msg_tx,
            mdl,
            ui_data,
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frm: &mut Frame) {
        self.run_frame(ui);
    }

    /// Only the window size and state are persisted by eframe.
    ///
    /// All other settings are persisted explicitly.
    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl App {
    fn run_frame(&mut self, ui: &mut Ui) {
        let (msg_rx, mut update_ctx) = self.update();
        let msg_count = msg_rx
            .try_iter()
            .map(|msg| {
                update_ctx.on_message(ui.ctx(), msg);
            })
            .count();
        if msg_count > 0 {
            log::debug!("Processed {msg_count} message(s) before rendering frame");
        }

        let pending_edits = PendingEdits::new(&self.mdl, &mut self.ui_data);
        self.mdl.close_state = pending_edits::handle_close(
            ui.ctx(),
            &self.msg_tx,
            self.mdl.close_state,
            &pending_edits,
            || self.ui_data.track_list_table.finish_cell_edit(&self.msg_tx),
        );

        let mut render_ctx = self.render();
        render_ctx.render_frame(ui, &pending_edits);
    }
}

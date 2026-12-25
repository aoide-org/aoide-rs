// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt::Write as _;

use egui::{
    Align, Button, CentralPanel, Grid, Key, KeyboardShortcut, Label, Layout, MenuBar, Modifiers,
    Panel, RichText, ScrollArea, TextEdit, TextStyle, Ui, scroll_area::ScrollSource,
};

use aoide::{
    TrackUid, backend_embedded::batch::synchronize_collection_vfs, media::content::ContentPath,
    track::EntityHeader as TrackEntityHeader,
};

use crate::library::{
    export_unsynchronized_tracks, revert_unsynchronized_tracks,
    ui::{TrackLabel, TrackListItem, rounded_bpm},
};

use super::{
    Action, CloseState, EditorSettingsAction, MessageSender, Model, ModelMode, MusicDirSelection,
    MusicDirectoryAction, PlaylistAction, TrackEditor, TrackSearchAction, TrackSearchEdit,
    TrackSearchMode, UiData, ViewSettingsAction,
    message::{
        ExportUnsynchronizedTracksAction, MediaTrackerDirListAction, MediaTrackerSyncAction,
        PendingEditsAction, RevertUnsynchronizedTracksAction,
    },
    pending_edits::{self, DraftEdit, PendingEdits},
    player_panel, playlist_editor, track_editor, track_list, track_selection_editor, view_settings,
};

const TRACK_EDITOR_PANEL_DEFAULT_WIDTH: f32 = 420.0;

const INCREASE_FONT_SIZE_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus);

/// Alternative shortcut for keyboard layouts that require Shift for the plus key.
const INCREASE_FONT_SIZE_SHORTCUT_SECONDARY: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals);

const DECREASE_FONT_SIZE_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);

const RESET_FONT_SIZE_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);

fn handle_font_size_shortcuts(ui: &Ui, msg_tx: &MessageSender) {
    let action = ui.input_mut(|input| {
        if input.consume_shortcut(&INCREASE_FONT_SIZE_SHORTCUT)
            || input.consume_shortcut(&INCREASE_FONT_SIZE_SHORTCUT_SECONDARY)
        {
            Some(ViewSettingsAction::IncreaseFontSize)
        } else if input.consume_shortcut(&DECREASE_FONT_SIZE_SHORTCUT) {
            Some(ViewSettingsAction::DecreaseFontSize)
        } else if input.consume_shortcut(&RESET_FONT_SIZE_SHORTCUT) {
            Some(ViewSettingsAction::ResetFontSize)
        } else {
            None
        }
    });
    if let Some(action) = action {
        msg_tx.send_action(action);
    }
}

// In contrast to `AppUpdateContext` the model is immutable during rendering.
// Only the `UiDataState` remains mutable.
pub(super) struct RenderContext<'a> {
    pub(super) msg_tx: &'a MessageSender,
    pub(super) mdl: &'a Model,
    pub(super) ui_data: &'a mut UiData,
}

impl RenderContext<'_> {
    pub(super) fn render_frame(&mut self, ui: &mut Ui, pending_edits: &PendingEdits) {
        let Self {
            msg_tx,
            mdl,
            ui_data,
        } = self;

        let library = mdl.library.read_current_state();

        let (track_list, edit) = match &mdl.mode {
            Some(ModelMode::TrackSearch(TrackSearchMode {
                track_list, edit, ..
            })) => (track_list.as_deref().unwrap_or_default(), edit.as_ref()),
            _ => (&[][..], None),
        };
        let is_track_editor_draft_modified = pending_edits.is_draft_modified();

        handle_font_size_shortcuts(ui, msg_tx);

        Panel::top("menu-bar").show(ui, |ui| {
            render_menu_bar(ui, msg_tx, mdl, &library, pending_edits);
        });

        Panel::top("top-panel").show(ui, |ui| {
            render_top_panel(ui, ui_data, msg_tx, mdl, &library, pending_edits);
        });

        Panel::bottom("status-bar").show(ui, |ui| {
            render_status_bar(ui, &library);
        });

        // Added before the side panels to occupy the full width of the window.
        if player_panel::is_visible(mdl) {
            Panel::bottom("player-panel").show(ui, |ui| {
                player_panel::render_player_panel(
                    ui,
                    msg_tx,
                    &mdl.playback,
                    selected_track_uids(edit),
                );
            });
        }

        // Changed by the editor panels and persisted by an action.
        let mut write_files = mdl.editor_settings.write_files;
        match edit {
            Some(TrackSearchEdit::Multiple(track_selection)) => {
                Panel::right("track-selection-editor-panel")
                    .resizable(true)
                    .default_size(TRACK_EDITOR_PANEL_DEFAULT_WIDTH)
                    .show(ui, |ui| {
                        track_selection_editor::render_track_selection_editor_panel(
                            ui,
                            msg_tx,
                            track_selection,
                            track_list,
                            &mut ui_data.selection_draft,
                            &mut write_files,
                        );
                    });
            }
            Some(TrackSearchEdit::Single(track_editor)) => {
                Panel::right("track-editor-panel")
                    .resizable(true)
                    .default_size(TRACK_EDITOR_PANEL_DEFAULT_WIDTH)
                    .show(ui, |ui| {
                        track_editor::render_track_editor_panel(
                            ui,
                            msg_tx,
                            track_editor,
                            ui_data.editor_draft.as_mut(),
                            &mut write_files,
                        );
                    });
            }
            None => (),
        }
        if write_files != mdl.editor_settings.write_files {
            msg_tx.send_action(EditorSettingsAction::SetWriteFiles(write_files));
        }

        // The playlists are only shown together with the track search
        // that provides the tracks for adding to a playlist.
        if matches!(mdl.mode, Some(ModelMode::TrackSearch(_))) {
            render_playlist_panel(
                ui,
                msg_tx,
                mdl,
                &mut ui_data.playlist_draft,
                edit,
                is_track_editor_draft_modified,
            );
        }

        // CentralPanel must be added after all other panels!
        if let Some(mdl_mode) = &mdl.mode {
            CentralPanel::default().show(ui, |ui| {
                render_central_panel(
                    ui,
                    msg_tx,
                    mdl,
                    mdl_mode,
                    &mut ui_data.track_list_table,
                    &library,
                    is_track_editor_draft_modified,
                );
            });
        }

        // Rendered after all panels to block them.
        if mdl.is_revert_confirmation_open {
            pending_edits::render_revert_dialog(ui.ctx(), msg_tx, pending_edits);
        } else if mdl.close_state == CloseState::Requested {
            pending_edits::render_close_dialog(ui.ctx(), msg_tx, pending_edits, mdl.mode.as_ref());
        }
    }
}

/// The edited track or all selected tracks.
#[must_use]
const fn selected_track_uids(edit: Option<&TrackSearchEdit>) -> &[TrackUid] {
    match edit {
        Some(TrackSearchEdit::Single(track_editor)) => {
            std::slice::from_ref(&track_editor.entity_uid)
        }
        Some(TrackSearchEdit::Multiple(track_selection)) => track_selection.entity_uids.as_slice(),
        None => &[],
    }
}

/// The side panel with the playlists, if open.
fn render_playlist_panel(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    mdl: &Model,
    playlist_draft: &mut playlist_editor::PlaylistDraft,
    edit: Option<&TrackSearchEdit>,
    is_track_editor_draft_modified: bool,
) {
    let Some(playlist_editor) = &mdl.playlist_editor else {
        return;
    };
    // The edited or selected tracks could be added to the selected playlist.
    let track_uids = selected_track_uids(edit);
    let track_context = playlist_editor::PlaylistTrackContext {
        track_uids,
        is_track_editor_draft_modified,
    };
    Panel::left("playlist-panel")
        .resizable(true)
        .default_size(playlist_editor::PANEL_DEFAULT_WIDTH)
        .show(ui, |ui| {
            playlist_editor::render_playlist_panel(
                ui,
                msg_tx,
                playlist_editor,
                playlist_draft,
                track_context,
            );
        });
}

/// Explains why an action is disabled.
#[must_use]
const fn unsaved_changes_hint(has_unsaved_changes: bool) -> &'static str {
    if has_unsaved_changes {
        "Save or revert the unsaved changes first."
    } else {
        "Currently not available."
    }
}

/// Menus for the infrequent actions that affect the whole collection.
fn render_menu_bar(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    mdl: &Model,
    library: &crate::library::CurrentState<'_>,
    pending_edits: &PendingEdits,
) {
    let is_selecting = matches!(mdl.music_dir_selection, Some(MusicDirSelection::Selecting));
    // Leaving the track search discards the draft of the track editor.
    let could_leave_track_search = !is_selecting && !pending_edits.is_draft_modified();
    let is_playlist_draft_modified = pending_edits.is_playlist_draft_modified();
    // Switching the collection also discards the draft of the playlist.
    let could_switch_collection = could_leave_track_search && !is_playlist_draft_modified;
    MenuBar::new().ui(ui, |ui| {
        ui.menu_button("Collection", |ui| {
            if ui
                .add_enabled(
                    could_leave_track_search && library.could_synchronize_music_dir_task(),
                    Button::new("Synchronize music directory"),
                )
                .on_disabled_hover_text(unsaved_changes_hint(pending_edits.is_draft_modified()))
                .on_hover_text(
                    "Rescan the music directory for added/modified/deleted files and update the collection.",
                )
                .clicked()
            {
                msg_tx.send_action(MediaTrackerSyncAction::SpawnTask);
            }
            if ui
                .add_enabled(
                    could_switch_collection,
                    Button::new("Select music directory…"),
                )
                .on_disabled_hover_text(unsaved_changes_hint(
                    pending_edits.is_draft_modified() || is_playlist_draft_modified,
                ))
                .on_hover_text("Switch collections or create a new one.")
                .clicked()
            {
                msg_tx.send_action(MusicDirectoryAction::Select);
            }
            ui.separator();
            if ui
                .add_enabled(
                    could_switch_collection && library.could_reset_music_dir(),
                    Button::new("Reset music directory"),
                )
                .on_disabled_hover_text(unsaved_changes_hint(
                    pending_edits.is_draft_modified() || is_playlist_draft_modified,
                ))
                .on_hover_text("Disconnect from the corresponding collection.")
                .clicked()
            {
                msg_tx.send_action(MusicDirectoryAction::Reset);
            }
        });
        ui.menu_button("View", |ui| {
            let is_playlists_open = mdl.playlist_editor.is_some();
            if ui
                .add_enabled(
                    if is_playlists_open {
                        // Closing discards the draft of the playlist.
                        !is_playlist_draft_modified
                    } else {
                        !is_selecting && library.collection.is_ready()
                    },
                    Button::selectable(is_playlists_open, "Playlists"),
                )
                .on_disabled_hover_text(unsaved_changes_hint(is_playlist_draft_modified))
                .on_hover_text("Show or hide the playlists of the collection.")
                .clicked()
            {
                msg_tx.send_action(if is_playlists_open {
                    PlaylistAction::Close
                } else {
                    PlaylistAction::Open
                });
                ui.close();
            }
            if ui
                .add_enabled(
                    could_leave_track_search && library.could_view_music_dir_list(),
                    Button::new("Music directory list"),
                )
                .on_disabled_hover_text(unsaved_changes_hint(pending_edits.is_draft_modified()))
                .on_hover_text("List all folders of the music directory with their track count.")
                .clicked()
            {
                msg_tx.send_action(MediaTrackerDirListAction::OpenView);
            }
            ui.separator();
            render_font_size_menu_items(ui, msg_tx, mdl);
        });
    });
}

fn render_font_size_menu_items(ui: &mut Ui, msg_tx: &MessageSender, mdl: &Model) {
    let font_size_percent = mdl.view_settings.font_size_percent;
    let ctx = ui.ctx().clone();
    let shortcut_text = |shortcut| ctx.format_shortcut(shortcut);
    if ui
        .add_enabled(
            font_size_percent < view_settings::MAX_FONT_SIZE_PERCENT,
            Button::new("Increase font size")
                .shortcut_text(shortcut_text(&INCREASE_FONT_SIZE_SHORTCUT)),
        )
        .clicked()
    {
        msg_tx.send_action(ViewSettingsAction::IncreaseFontSize);
    }
    if ui
        .add_enabled(
            font_size_percent > view_settings::MIN_FONT_SIZE_PERCENT,
            Button::new("Decrease font size")
                .shortcut_text(shortcut_text(&DECREASE_FONT_SIZE_SHORTCUT)),
        )
        .clicked()
    {
        msg_tx.send_action(ViewSettingsAction::DecreaseFontSize);
    }
    if ui
        .add_enabled(
            font_size_percent != view_settings::DEFAULT_FONT_SIZE_PERCENT,
            Button::new(format!("Reset font size ({font_size_percent}%)"))
                .shortcut_text(shortcut_text(&RESET_FONT_SIZE_SHORTCUT)),
        )
        .clicked()
    {
        msg_tx.send_action(ViewSettingsAction::ResetFontSize);
    }
}

fn render_top_panel(
    ui: &mut Ui,
    ui_data: &mut UiData,
    msg_tx: &MessageSender,
    mdl: &Model,
    library: &crate::library::CurrentState<'_>,
    pending_edits: &PendingEdits,
) {
    ui.horizontal(|ui| {
        // Right-to-left: The pending edits are placed at the right edge
        // and the search field fills the remaining space.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let is_selecting =
                matches!(mdl.music_dir_selection, Some(MusicDirSelection::Selecting));
            render_pending_edits(
                ui,
                msg_tx,
                pending_edits,
                is_selecting,
                &mut ui_data.track_list_table,
            );
            let search_enabled = matches!(mdl.mode, Some(ModelMode::TrackSearch { .. }))
                && library.could_search_tracks();
            let search_input = TextEdit::singleline(&mut ui_data.track_search_input)
                .hint_text("🔍 Search tracks…")
                .desired_width(ui.available_width());
            if ui
                .add_enabled(search_enabled, search_input)
                .on_hover_text("Press Enter to search.")
                .lost_focus()
            {
                msg_tx.send_action(TrackSearchAction::Search(
                    ui_data.track_search_input.clone(),
                ));
            }
        });
    });
}

/// Save button with a drop-down for reverting, only visible if needed.
///
/// Must be rendered into a right-to-left layout.
fn render_pending_edits(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    pending_edits: &PendingEdits,
    is_selecting: bool,
    track_list_table: &mut track_list::TrackListTableState,
) {
    if pending_edits.is_writing {
        ui.label("Writing files…");
        ui.spinner();
        return;
    }
    let could_revert = pending_edits.could_revert();
    if !could_revert && !pending_edits.could_save() {
        // Nothing pending.
        return;
    }
    ui.add_enabled_ui(!is_selecting, |ui| {
        ui.menu_button("⏷", |ui| {
            if ui
                .add_enabled(
                    could_revert,
                    Button::new(format!("{}…", pending_edits.revert_button_text())),
                )
                .on_hover_text(
                    "Discard the changes of the track editor and restore all modified tracks from their files. Asks for confirmation.",
                )
                .clicked()
            {
                msg_tx.send_action(PendingEditsAction::RequestRevert);
            }
        })
        .response
        .on_hover_text("More actions for the pending edits.");
        let mut save_button = ui
            .add_enabled(
                pending_edits.could_save(),
                Button::new(pending_edits.save_button_text()),
            )
            .on_hover_text(
                "Save the changes of the track editor and write the metadata of all modified tracks into their files. Files that have been modified on disk are skipped.",
            );
        if matches!(pending_edits.draft, DraftEdit::Invalid) {
            save_button = save_button
                .on_disabled_hover_text("Fix the invalid values in the track editor first.");
        }
        if save_button.clicked() {
            // The edited table cell is rendered later and would only notice
            // that it lost the focus after the track list has been closed.
            track_list_table.finish_cell_edit(msg_tx);
            msg_tx.send_action(pending_edits.save_action());
        }
        ui.colored_label(ui.visuals().warn_fg_color, "●")
            .on_hover_text("There are unsaved changes.");
    });
}

fn render_central_panel(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    mdl: &Model,
    mode: &ModelMode,
    track_list_table: &mut track_list::TrackListTableState,
    library: &crate::library::CurrentState<'_>,
    is_track_editor_draft_modified: bool,
) {
    if !matches!(mode, ModelMode::TrackSearch(_)) {
        render_task_header(ui, msg_tx, mode, library);
        ui.separator();
    }
    match mode {
        ModelMode::TrackSearch(TrackSearchMode {
            track_list: None, ..
        }) => {
            if library.collection.is_ready() {
                // The track list should become available soon.
                ui.label("...loading...");
            }
        }
        ModelMode::TrackSearch(TrackSearchMode {
            track_list: Some(track_list),
            memo_state,
            edit,
            track_list_edit_error,
        }) => {
            let interaction = track_list::TrackListInteraction {
                edited_entity_uid: edit
                    .as_ref()
                    .and_then(TrackSearchEdit::track_editor)
                    .map(|TrackEditor { entity_uid, .. }| entity_uid),
                track_selection: edit.as_ref().and_then(TrackSearchEdit::track_selection),
                is_track_editor_draft_modified,
                edit_error: track_list_edit_error.as_deref(),
                tag_cloud: mdl.tag_cloud.as_ref(),
                playlist_title: mdl
                    .playlist_editor
                    .as_ref()
                    .and_then(|playlist_editor| playlist_editor.editable_selected())
                    .map(|playlist| playlist.entity.body.playlist.title.as_str()),
            };
            track_list::render_track_list(
                ui,
                msg_tx,
                &mdl.track_list_columns,
                track_list_table,
                track_list,
                track_list::could_fetch_more(library, memo_state, track_list.len()),
                interaction,
            );
        }
        ModelMode::MusicDirSync {
            last_progress,
            final_outcome,
        } => {
            task_scroll_area().show(ui, |ui| {
                render_music_dir_sync(ui, last_progress.as_ref(), final_outcome.as_ref());
            });
        }
        ModelMode::ExportUnsynchronizedTracks {
            task_id: _,
            last_progress,
            final_outcome,
        } => {
            task_scroll_area().show(ui, |ui| {
                render_export_unsynchronized_tracks(
                    ui,
                    last_progress.as_ref(),
                    final_outcome.as_ref(),
                );
            });
        }
        ModelMode::RevertUnsynchronizedTracks {
            task_id: _,
            last_progress,
            final_outcome,
        } => {
            task_scroll_area().show(ui, |ui| {
                render_revert_unsynchronized_tracks(
                    ui,
                    last_progress.as_ref(),
                    final_outcome.as_ref(),
                );
            });
        }
        ModelMode::MusicDirList {
            content_paths_with_count,
        } => {
            render_music_dir_list(ui, content_paths_with_count);
        }
    }
}

/// Join the non-zero counts, e.g. "3 added, 1 modified".
#[must_use]
fn format_counts(counts: &[(usize, &str)]) -> String {
    let text = counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, label)| format!("{count} {label}"))
        .collect::<Vec<_>>()
        .join(", ");
    if text.is_empty() {
        "none".to_owned()
    } else {
        text
    }
}

#[must_use]
fn music_dir_sync_progress_text(progress: &synchronize_collection_vfs::Progress) -> String {
    use synchronize_collection_vfs::Progress;
    const NUM_STEPS: usize = 8;
    let (step, text) = match progress {
        Progress::Step1UntrackExcludedDirectories => {
            (1, "Untracking excluded directories…".to_owned())
        }
        Progress::Step2ScanDirectories(event) => (
            2,
            format!(
                "Scanning directories: {directories} directories, {entries} ({elapsed} s)",
                directories = event.progress.directories.finished,
                entries = format_counts(&[
                    (event.progress.entries.finished, "files"),
                    (event.progress.entries.skipped, "skipped"),
                ]),
                elapsed = event.elapsed.as_secs(),
            ),
        ),
        Progress::Step3UntrackOrphanedDirectories => {
            (3, "Untracking orphaned directories…".to_owned())
        }
        Progress::Step4ImportFiles(event) => {
            let tracks = &event.summary.tracks;
            (
                4,
                format!(
                    "Importing files: {counts} ({elapsed} s)",
                    counts = format_counts(&[
                        (tracks.created, "created"),
                        (tracks.updated, "updated"),
                        (tracks.unchanged, "unchanged"),
                        (tracks.skipped, "skipped"),
                        (tracks.failed, "failed"),
                    ]),
                    elapsed = event.elapsed.as_secs(),
                ),
            )
        }
        Progress::Step5PurgeUntrackedMediaSources => {
            (5, "Purging untracked media sources…".to_owned())
        }
        Progress::Step6PurgeOrphanedMediaSources => {
            (6, "Purging orphaned media sources…".to_owned())
        }
        Progress::Step7FindUntrackedFiles(event) => (
            7,
            format!(
                "Finding untracked files: {files} files ({elapsed} s)",
                files = event.progress.entries.finished,
                elapsed = event.elapsed.as_secs(),
            ),
        ),
        Progress::Step8FindUnsynchronizedTracks => (8, "Finding unsynchronized tracks…".to_owned()),
    };
    format!("Step {step} of {NUM_STEPS}: {text}")
}

/// The counts of all synchronization steps.
fn render_music_dir_sync_summary(ui: &mut Ui, outcome: &synchronize_collection_vfs::Outcome) {
    let synchronize_collection_vfs::Outcome {
        completion: _,
        untrack_excluded_directories,
        scan_directories,
        untrack_orphaned_directories,
        import_files,
        purge_untracked_media_sources,
        purge_orphaned_media_sources,
        find_untracked_files,
        find_unsynchronized_tracks,
    } = outcome;
    Grid::new("music-dir-sync-outcome")
        .num_columns(2)
        .spacing([20.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            let mut row = |label: &str, text: String| {
                ui.label(label);
                ui.label(text);
                ui.end_row();
            };
            if let Some(outcome) = scan_directories {
                let summary = &outcome.summary;
                row(
                    "Directories:",
                    format_counts(&[
                        (summary.current, "unchanged"),
                        (summary.added, "added"),
                        (summary.modified, "modified"),
                        (summary.orphaned, "orphaned"),
                        (summary.skipped, "skipped"),
                    ]),
                );
            }
            let untracked_directories = untrack_excluded_directories
                .as_ref()
                .map_or(0, |outcome| outcome.summary.untracked)
                + untrack_orphaned_directories
                    .as_ref()
                    .map_or(0, |outcome| outcome.summary.untracked);
            if untracked_directories > 0 {
                row("Untracked directories:", untracked_directories.to_string());
            }
            if let Some(outcome) = import_files {
                let tracks = &outcome.summary.tracks;
                row(
                    "Tracks:",
                    format_counts(&[
                        (tracks.created, "created"),
                        (tracks.updated, "updated"),
                        (tracks.unchanged, "unchanged"),
                        (tracks.skipped, "skipped"),
                        (tracks.failed, "failed"),
                        (tracks.not_imported, "not imported"),
                        (tracks.not_created, "not created"),
                        (tracks.not_updated, "not updated"),
                    ]),
                );
            }
            let purged_sources = purge_untracked_media_sources
                .as_ref()
                .map_or(0, |outcome| outcome.summary.purged)
                + purge_orphaned_media_sources
                    .as_ref()
                    .map_or(0, |outcome| outcome.summary.purged);
            if purged_sources > 0 {
                row("Purged tracks:", purged_sources.to_string());
            }
            if let Some(outcome) = find_untracked_files {
                row("Untracked files:", outcome.content_paths.len().to_string());
            }
            if let Some(tracks) = find_unsynchronized_tracks {
                row("Unsynchronized tracks:", tracks.len().to_string());
            }
        });
}

pub(super) fn render_music_dir_sync(
    ui: &mut Ui,
    last_progress: Option<&synchronize_collection_vfs::Progress>,
    final_outcome: Option<&Result<Box<synchronize_collection_vfs::Outcome>, String>>,
) {
    let Some(final_outcome) = final_outcome else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(
                last_progress.map_or_else(|| "Starting…".to_owned(), music_dir_sync_progress_text),
            );
        });
        return;
    };
    let outcome = match final_outcome {
        Ok(outcome) => outcome.as_ref(),
        Err(err) => {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("Synchronization failed: {err}"),
            );
            return;
        }
    };
    if matches!(
        outcome.completion,
        synchronize_collection_vfs::Completion::Aborted
    ) {
        ui.label("Aborted.");
    }
    render_music_dir_sync_summary(ui, outcome);
    let synchronize_collection_vfs::Outcome {
        import_files,
        find_untracked_files,
        find_unsynchronized_tracks,
        ..
    } = outcome;
    if let Some(outcome) = import_files
        && !outcome.imported_sources_with_issues.is_empty()
    {
        ui.separator();
        ui.label("Imported with issues:");
        for source in &outcome.imported_sources_with_issues {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "/{path}: {messages}",
                    path = source.path,
                    messages = source.messages.join("; ")
                ),
            );
        }
    }
    if let Some(outcome) = find_untracked_files
        && !outcome.content_paths.is_empty()
    {
        ui.separator();
        ui.label("Untracked files:");
        for content_path in &outcome.content_paths {
            ui.label(format!("/{content_path}"));
        }
    }
    if let Some(tracks) = find_unsynchronized_tracks
        && !tracks.is_empty()
    {
        ui.separator();
        ui.label("Unsynchronized tracks, the collection differs from their files:");
        for track in tracks {
            ui.label(format!("/{}", track.raw.body.content_link.path));
        }
    }
}

/// Only the visible rows are rendered, because the list could be long.
fn render_music_dir_list(ui: &mut Ui, content_paths_with_count: &[(ContentPath<'static>, usize)]) {
    let row_height = ui.text_style_height(&TextStyle::Body);
    task_scroll_area().show_rows(
        ui,
        row_height,
        content_paths_with_count.len(),
        |ui, row_range| {
            for (content_path, count) in &content_paths_with_count[row_range] {
                // Display absolute paths. Otherwise the root folder would become an empty string.
                let text = format!("/{content_path} ({count})");
                // All rows must have the same height, i.e. long paths must not be wrapped.
                ui.add(Label::new(text).extend());
            }
        },
    );
}

/// The output of tasks could be both long and wide.
fn task_scroll_area() -> ScrollArea {
    ScrollArea::both().scroll_source(ScrollSource::ALL)
}

fn render_failed_tracks(
    ui: &mut Ui,
    label: &str,
    failed: &[(TrackEntityHeader, ContentPath<'static>, String)],
) {
    if failed.is_empty() {
        return;
    }
    ui.separator();
    ui.label(label);
    for (_, content_path, error) in failed {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("/{content_path}: {error}"),
        );
    }
}

pub(super) fn render_export_unsynchronized_tracks(
    ui: &mut Ui,
    last_progress: Option<&export_unsynchronized_tracks::Progress>,
    final_outcome: Option<&Result<Box<export_unsynchronized_tracks::Outcome>, String>>,
) {
    let Some(final_outcome) = final_outcome else {
        ui.horizontal(|ui| {
            ui.spinner();
            if let Some(export_unsynchronized_tracks::Progress { total, finished }) = last_progress
            {
                ui.label(format!("Writing files: {finished} of {total}"));
            } else {
                ui.label("Finding unsynchronized tracks...");
            }
        });
        return;
    };
    let outcome = match final_outcome {
        Ok(outcome) => outcome,
        Err(err) => {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("Writing files failed: {err}"),
            );
            return;
        }
    };
    let export_unsynchronized_tracks::Outcome {
        completion,
        exported,
        skipped,
        failed,
    } = outcome.as_ref();
    if matches!(
        completion,
        export_unsynchronized_tracks::Completion::Aborted
    ) {
        ui.label("Aborted.");
    }
    ui.label(format!(
        "Written: {exported}, skipped: {skipped}, failed: {failed}",
        exported = exported.len(),
        skipped = skipped.len(),
        failed = failed.len(),
    ));
    if !skipped.is_empty() {
        ui.separator();
        ui.label("Skipped files that have been modified on disk or never been imported. Synchronize the music directory first:");
        for (_, content_path, _) in skipped {
            ui.label(format!("/{content_path}"));
        }
    }
    render_failed_tracks(ui, "Failed:", failed);
}

pub(super) fn render_revert_unsynchronized_tracks(
    ui: &mut Ui,
    last_progress: Option<&revert_unsynchronized_tracks::Progress>,
    final_outcome: Option<&Result<Box<revert_unsynchronized_tracks::Outcome>, String>>,
) {
    let Some(final_outcome) = final_outcome else {
        ui.horizontal(|ui| {
            ui.spinner();
            if let Some(revert_unsynchronized_tracks::Progress { total, finished }) = last_progress
            {
                ui.label(format!("Reverting tracks: {finished} of {total}"));
            } else {
                ui.label("Finding modified tracks...");
            }
        });
        return;
    };
    let outcome = match final_outcome {
        Ok(outcome) => outcome,
        Err(err) => {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("Reverting tracks failed: {err}"),
            );
            return;
        }
    };
    let revert_unsynchronized_tracks::Outcome {
        completion,
        reverted,
        failed,
    } = outcome.as_ref();
    if matches!(
        completion,
        revert_unsynchronized_tracks::Completion::Aborted
    ) {
        ui.label("Aborted.");
    }
    ui.label(format!(
        "Reverted: {reverted}, failed: {failed}",
        reverted = reverted.len(),
        failed = failed.len(),
    ));
    render_failed_tracks(ui, "Failed, these tracks remain modified:", failed);
}

/// Title of the current task view with a button for aborting or leaving it.
fn render_task_header(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    mode: &ModelMode,
    library: &crate::library::CurrentState<'_>,
) {
    let (title, abort, dismiss): (_, Option<(_, Action)>, Action) = match mode {
        ModelMode::TrackSearch(_) => {
            // Not a task.
            return;
        }
        ModelMode::MusicDirSync { .. } => (
            "Synchronize music directory",
            library.could_abort_synchronize_music_dir_task().then(|| {
                (
                    "Stop the current synchronization task.",
                    MediaTrackerSyncAction::AbortPendingTask.into(),
                )
            }),
            MediaTrackerSyncAction::Finish.into(),
        ),
        ModelMode::ExportUnsynchronizedTracks { .. } => (
            "Write files",
            library.could_abort_export_unsynchronized_tracks().then(|| {
                (
                    "Stop writing files after the current file.",
                    ExportUnsynchronizedTracksAction::AbortPendingTask.into(),
                )
            }),
            ExportUnsynchronizedTracksAction::Finish.into(),
        ),
        ModelMode::RevertUnsynchronizedTracks { .. } => (
            "Revert tracks",
            library.could_abort_revert_unsynchronized_tracks().then(|| {
                (
                    "Stop reverting after the current track.",
                    RevertUnsynchronizedTracksAction::AbortPendingTask.into(),
                )
            }),
            RevertUnsynchronizedTracksAction::Finish.into(),
        ),
        ModelMode::MusicDirList { .. } => (
            "Music directory list",
            None,
            MediaTrackerDirListAction::CloseView.into(),
        ),
    };
    let (text, hover_text, action) = if let Some((hover_text, action)) = abort {
        ("Abort", hover_text, action)
    } else {
        (
            "Dismiss",
            "Clear output and return to track search.",
            dismiss,
        )
    };
    ui.horizontal(|ui| {
        ui.heading(title);
        if ui.button(text).on_hover_text(hover_text).clicked() {
            msg_tx.send_action(action);
        }
    });
}

/// A single line with the collection and the last error, if any.
fn render_status_bar(ui: &mut Ui, library: &crate::library::CurrentState<'_>) {
    ui.horizontal(|ui| {
        if let Some(music_dir) = library.settings.music_dir() {
            let mut hover_text = format!("Music directory: {}", music_dir.display());
            let brief = library.collection.entity_brief();
            if let Some((entity_uid, _)) = brief {
                let _ = write!(hover_text, "\nCollection UID: {entity_uid}");
            }
            let title = brief.and_then(|(_, collection)| collection.map(|c| c.title.as_str()));
            let mut text = title.map_or_else(|| music_dir.display().to_string(), ToOwned::to_owned);
            if let Some((_, summary)) = library.collection.entity_with_summary() {
                let _ = write!(
                    text,
                    " · {num_tracks} tracks · {num_playlists} playlists",
                    num_tracks = summary.tracks.total_count,
                    num_playlists = summary.playlists.total_count,
                );
            }
            ui.label(text).on_hover_text(hover_text);
        } else {
            ui.weak("No music directory selected. Use Collection ▸ Select music directory…");
        }

        let last_error = library
            .collection
            .last_error()
            .map(ToOwned::to_owned)
            .or_else(|| {
                library
                    .track_search
                    .last_fetch_error()
                    .map(ToString::to_string)
            });
        if let Some(last_error) = last_error {
            ui.separator();
            ui.add(
                Label::new(
                    RichText::new(format!("⚠ {last_error}")).color(ui.visuals().error_fg_color),
                )
                .truncate(),
            )
            .on_hover_text(last_error);
        }
    });
}

const DROP_TARGET_STROKE_WIDTH: f32 = 2.0;

/// Highlights where dragged items would be dropped.
#[must_use]
pub(super) fn drop_target_stroke(visuals: &egui::Visuals) -> egui::Stroke {
    egui::Stroke::new(DROP_TARGET_STROKE_WIDTH, visuals.selection.bg_fill)
}

const DRAGGED_TEXT_MARGIN: f32 = 4.0;

const DRAGGED_TEXT_POINTER_OFFSET: egui::Vec2 = egui::Vec2::new(16.0, 0.0);

/// Display what is dragged next to the pointer.
pub(super) fn paint_dragged_text(ctx: &egui::Context, text: String) {
    let Some(pointer_pos) = ctx.pointer_interact_pos() else {
        return;
    };
    let style = ctx.global_style();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("dragged-text"),
    ));
    let text_color = style.visuals.strong_text_color();
    let galley = painter.layout_no_wrap(text, egui::TextStyle::Body.resolve(&style), text_color);
    let text_rect = egui::Align2::LEFT_CENTER
        .anchor_size(pointer_pos + DRAGGED_TEXT_POINTER_OFFSET, galley.size());
    painter.rect_filled(
        text_rect.expand(DRAGGED_TEXT_MARGIN),
        style.visuals.menu_corner_radius,
        style.visuals.window_fill,
    );
    painter.galley(text_rect.min, galley, text_color);
}

/// A small icon that shows usage hints on hover.
pub(super) fn help_icon(ui: &mut Ui, hover_text: &str) -> egui::Response {
    ui.weak("(?)").on_hover_text(hover_text)
}

/// The tempo rounded to an integer value for display.
#[must_use]
pub(super) fn track_list_item_bpm(track: &TrackListItem) -> Option<u16> {
    rounded_bpm(track.bpm)
}

#[must_use]
pub(super) fn track_list_item_label(track: &TrackListItem) -> String {
    TrackLabel::from_item(track).to_string()
}

#[cfg(test)]
mod tests {
    use egui::{Context, Pos2, RawInput, Rect, Shape, Vec2};

    use super::{format_counts, render_music_dir_list};

    #[test]
    fn music_dir_list_renders_only_visible_rows_without_wrapping() {
        const SCREEN_SIZE: Vec2 = Vec2::new(200.0, 300.0);
        let content_paths_with_count = (0..10_000)
            .map(|i| (format!("{i}/{}", "long path ".repeat(20)).into(), i))
            .collect::<Vec<_>>();
        let ctx = Context::default();
        let mut rows = Vec::new();
        // The layout of the scroll area settles after the first frame.
        for _ in 0..2 {
            let raw_input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN_SIZE)),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw_input, |ui| {
                render_music_dir_list(ui, &content_paths_with_count);
            });
            output.textures_delta.clear();
            rows = output
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    Shape::Text(text) => Some(text.galley),
                    _ => None,
                })
                .collect();
        }
        assert!(rows[0].text().starts_with("/0/"));
        assert!((10..50).contains(&rows.len()), "{}", rows.len());
        assert!(rows.iter().all(|galley| galley.rows.len() == 1));
    }

    #[test]
    fn format_counts_skips_zeros() {
        assert_eq!(
            "3 added, 1 failed",
            format_counts(&[(3, "added"), (0, "modified"), (1, "failed")])
        );
        assert_eq!("none", format_counts(&[(0, "added")]));
        assert_eq!("none", format_counts(&[]));
    }
}

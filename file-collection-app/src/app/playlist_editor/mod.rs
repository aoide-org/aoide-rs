// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Viewing and editing the playlists of the collection.
//!
//! The playlists are displayed in a side panel next to the track list.
//! Tracks are added to the selected playlist from the track list.
//!
//! All modifications except those of the title, notes, and lock are written
//! into the database immediately. They are
//! executed one after another and the playlists are reloaded afterwards.

use std::ops::{Range, RangeInclusive};

use egui::{
    Button, Context, DragAndDrop, Id, Key, Modal, Rect, Response, RichText, ScrollArea, Sense,
    TextEdit, Ui,
};

use aoide::{
    CollectionUid, TrackUid,
    playlist::{Entity, EntityHeader, EntityUid as PlaylistUid, Flags, Playlist},
};

use crate::library::playlist::{
    EntriesEdit, LoadedPlaylist, Operation, Outcome, PlaylistSummary, entry_track_uid, new_playlist,
};

use super::{
    MessageSender, PendingRequest, PlaylistAction, TrackEditAction,
    render::{drop_target_stroke, help_icon, paint_dragged_text},
};

pub(super) const PANEL_DEFAULT_WIDTH: f32 = 360.0;

/// The fraction of the panel height for the list of playlists.
const PLAYLIST_LIST_MAX_HEIGHT_RATIO: f32 = 0.3;

const NOTES_ROWS: usize = 2;

const UNSAVED_CHANGES_HINT: &str = "Save or revert the changes of the selected playlist first.";

/// The playlists of the current collection.
#[derive(Debug, Default)]
pub(crate) struct PlaylistEditor {
    /// The collection of the loaded playlists.
    collection_uid: Option<CollectionUid>,
    /// Ordered by title.
    playlists: Vec<PlaylistSummary>,
    /// The selected playlist, if loaded.
    selected: Option<LoadedPlaylist>,
    /// The error of the last operation.
    last_error: Option<String>,
    /// The entries that have been shifted by the last operation.
    shifted_entries: Option<ShiftedEntries>,
    /// The collection is not ready, e.g. while loading or synchronizing.
    ///
    /// The playlists could be viewed but not modified.
    is_collection_busy: bool,
    /// A refresh has been skipped while a request was pending.
    is_refresh_needed: bool,
    request: PendingRequest<RequestContext>,
}

/// The context of a pending request.
#[derive(Debug)]
struct RequestContext {
    /// The playlist that is going to be selected.
    selected_uid: Option<PlaylistUid>,
    /// The entries that are going to be shifted.
    entries_shift: Option<EntriesShift>,
}

/// How an edit changes the positions of existing entries.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EntriesShift {
    /// The entries in the range are moved by the delta.
    Move { range: Range<usize>, delta: isize },
    /// All entries starting at the index are shifted by the count.
    Insert { before: usize, count: usize },
}

impl EntriesShift {
    #[must_use]
    fn of_edit(edit: &EntriesEdit) -> Option<Self> {
        match edit {
            EntriesEdit::Move { range, delta } => Some(Self::Move {
                range: range.clone(),
                delta: *delta,
            }),
            EntriesEdit::Insert { before, track_uids } => Some(Self::Insert {
                before: *before,
                count: track_uids.len(),
            }),
            _ => None,
        }
    }
}

/// Entries of the selected playlist that have been shifted successfully.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ShiftedEntries {
    /// The resulting revision of the playlist.
    entity_header: EntityHeader,
    shift: EntriesShift,
}

impl PlaylistEditor {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub(crate) const fn collection_uid(&self) -> Option<&CollectionUid> {
        self.collection_uid.as_ref()
    }

    #[must_use]
    pub(crate) fn playlists(&self) -> &[PlaylistSummary] {
        &self.playlists
    }

    #[must_use]
    pub(crate) const fn selected(&self) -> Option<&LoadedPlaylist> {
        self.selected.as_ref()
    }

    /// The playlist that is (going to be) selected.
    ///
    /// Changes immediately when selecting another playlist, before it
    /// has been loaded.
    #[must_use]
    pub(crate) fn selected_uid(&self) -> Option<&PlaylistUid> {
        if let Some(context) = self.request.context() {
            return context.selected_uid.as_ref();
        }
        self.selected
            .as_ref()
            .map(|selected| &selected.entity.hdr.uid)
    }

    #[must_use]
    pub(crate) fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    #[must_use]
    pub(crate) const fn is_pending(&self) -> bool {
        self.request.is_pending()
    }

    #[must_use]
    pub(super) const fn shifted_entries(&self) -> Option<&ShiftedEntries> {
        self.shifted_entries.as_ref()
    }

    /// Permit or prohibit modifications while the collection is not ready.
    pub(crate) const fn set_collection_busy(&mut self, is_collection_busy: bool) {
        self.is_collection_busy = is_collection_busy;
    }

    /// Remember that a refresh has been skipped while pending.
    pub(crate) const fn defer_refresh(&mut self) {
        self.is_refresh_needed = true;
    }

    /// Consume the request for a refresh that has been skipped.
    pub(crate) const fn take_deferred_refresh(&mut self) -> bool {
        std::mem::replace(&mut self.is_refresh_needed, false)
    }

    /// Modifications are only permitted one after another and only
    /// while the collection is ready.
    #[must_use]
    pub(super) const fn could_modify(&self) -> bool {
        !self.is_pending() && !self.is_collection_busy
    }

    /// The selected playlist if its properties could be modified.
    ///
    /// Locked playlists could still be updated for unlocking them.
    #[must_use]
    const fn selected_for_update(&self) -> Option<&LoadedPlaylist> {
        if !self.could_modify() {
            return None;
        }
        self.selected.as_ref()
    }

    /// The selected playlist if it could be modified.
    #[must_use]
    pub(crate) fn editable_selected(&self) -> Option<&LoadedPlaylist> {
        self.selected_for_update()
            .filter(|selected| !is_locked(selected))
    }

    /// Discard all playlists, e.g. after switching the collection.
    ///
    /// The results of pending requests are discarded.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Start a request with the given operation.
    ///
    /// Returns the id of the request.
    pub(crate) fn start_request(
        &mut self,
        operation: &Operation,
        selected_uid: Option<PlaylistUid>,
    ) -> u64 {
        let entries_shift = match operation {
            Operation::PatchEntries { edit, .. } => EntriesShift::of_edit(edit),
            _ => None,
        };
        self.request.start_with(RequestContext {
            selected_uid,
            entries_shift,
        })
    }

    /// The request could not be sent.
    pub(crate) fn abort_request(&mut self) {
        self.request.abort();
    }

    /// Results of outdated requests are discarded.
    ///
    /// Returns `true` if the outcome has been accepted.
    pub(crate) fn finish_request(&mut self, outcome: Outcome) -> bool {
        let Outcome {
            request_id,
            collection_uid,
            operation_error,
            snapshot,
        } = outcome;
        let Some(context) = self.request.finish(request_id) else {
            return false;
        };
        self.shifted_entries = None;
        let snapshot_error = match snapshot {
            Ok(snapshot) => {
                self.collection_uid = Some(collection_uid);
                self.playlists = snapshot.playlists;
                self.selected = snapshot.selected;
                if operation_error.is_none()
                    && let Some(shift) = context.entries_shift
                    && let Some(selected) = &self.selected
                {
                    self.shifted_entries = Some(ShiftedEntries {
                        entity_header: selected.entity.hdr.clone(),
                        shift,
                    });
                }
                None
            }
            Err(err) => {
                if operation_error.is_none() {
                    // The operation might have modified or deleted the selected
                    // playlist. All subsequent modifications of an outdated
                    // revision would be rejected.
                    self.selected = None;
                }
                Some(err)
            }
        };
        self.last_error = operation_error.or(snapshot_error);
        true
    }

    /// Determine the operation for an action and the playlist that is
    /// selected afterwards.
    ///
    /// Returns `None` if the action is not applicable.
    #[must_use]
    pub(crate) fn operation(
        &self,
        action: PlaylistAction,
    ) -> Option<(Operation, Option<PlaylistUid>)> {
        if self.is_pending() {
            log::info!("Discarding playlist action while pending: {action:?}");
            return None;
        }
        let selected_uid = self.selected_uid().cloned();
        let operation = match action {
            PlaylistAction::Open | PlaylistAction::Close => {
                return None;
            }
            PlaylistAction::Reload => (Operation::Reload, selected_uid),
            PlaylistAction::Select(selected_uid) => (Operation::Reload, selected_uid),
            PlaylistAction::Create { title } => {
                if !self.could_modify() {
                    return None;
                }
                let playlist = new_playlist(normalize_title(&title)?);
                (Operation::Create(playlist), selected_uid)
            }
            PlaylistAction::Update {
                title,
                notes,
                locked,
            } => {
                let selected = self.selected_for_update()?;
                let mut playlist = selected.entity.body.playlist.clone();
                playlist.title = normalize_title(&title)?;
                playlist.notes = Some(notes.trim())
                    .filter(|notes| !notes.is_empty())
                    .map(ToOwned::to_owned);
                playlist.flags.set(Flags::LOCKED, locked);
                if playlist == selected.entity.body.playlist {
                    return None;
                }
                let entity_header = selected.entity.hdr.clone();
                (
                    Operation::Update {
                        entity_header,
                        playlist,
                    },
                    selected_uid,
                )
            }
            PlaylistAction::Delete => {
                let selected = self.editable_selected()?;
                (
                    Operation::Purge(selected.entity.hdr.uid.clone()),
                    selected_uid,
                )
            }
            PlaylistAction::EditEntries(edit) => {
                let selected = self.editable_selected()?;
                if !is_applicable_entries_edit(&edit, selected.entries().len()) {
                    log::info!("Discarding inapplicable playlist entries edit: {edit:?}");
                    return None;
                }
                let entity_header = selected.entity.hdr.clone();
                (
                    Operation::PatchEntries {
                        entity_header,
                        edit,
                    },
                    selected_uid,
                )
            }
        };
        Some(operation)
    }
}

#[must_use]
fn is_locked(playlist: &LoadedPlaylist) -> bool {
    playlist.entity.body.playlist.flags.contains(Flags::LOCKED)
}

/// Titles are mandatory.
#[must_use]
fn normalize_title(title: &str) -> Option<String> {
    let title = title.trim();
    (!title.is_empty()).then(|| title.to_owned())
}

#[must_use]
fn is_applicable_entries_edit(edit: &EntriesEdit, entries_len: usize) -> bool {
    let is_valid_range = |range: &Range<usize>| !range.is_empty() && range.end <= entries_len;
    match edit {
        EntriesEdit::Append(track_uids) => !track_uids.is_empty(),
        EntriesEdit::Insert { before, track_uids } => {
            !track_uids.is_empty() && *before <= entries_len
        }
        EntriesEdit::Remove(range) => is_valid_range(range),
        EntriesEdit::Move { range, delta } => {
            is_valid_range(range)
                && *delta != 0
                && range
                    .start
                    .checked_add_signed(*delta)
                    .is_some_and(|start| start + range.len() <= entries_len)
        }
        EntriesEdit::Reverse | EntriesEdit::Shuffle => entries_len > 1,
    }
}

/// Tracks that are dragged from the track list into the selected playlist.
#[derive(Debug)]
pub(super) struct DraggedTracks {
    pub(super) track_uids: Vec<TrackUid>,
    /// Displayed next to the pointer.
    pub(super) label: String,
}

/// Insert before the entry when pointing at its upper half, otherwise after it.
///
/// Returns the index of the entry to insert before and the position of the
/// insertion marker.
#[must_use]
fn drop_position(index: usize, entry_rect: Rect, pointer_y: f32) -> (usize, f32) {
    if pointer_y < entry_rect.center().y {
        (index, entry_rect.top())
    } else {
        (index + 1, entry_rect.bottom())
    }
}

/// Contiguous range of selected entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct EntrySelection {
    /// The first selected entry, i.e. the start when extending the selection.
    anchor: usize,
    /// The last selected entry.
    cursor: usize,
}

impl EntrySelection {
    #[must_use]
    pub(super) const fn single(index: usize) -> Self {
        Self {
            anchor: index,
            cursor: index,
        }
    }

    #[must_use]
    pub(super) const fn extend_to(self, index: usize) -> Self {
        Self {
            anchor: self.anchor,
            cursor: index,
        }
    }

    #[must_use]
    pub(super) fn indices(self) -> RangeInclusive<usize> {
        self.anchor.min(self.cursor)..=self.anchor.max(self.cursor)
    }

    #[must_use]
    pub(super) fn range(self) -> Range<usize> {
        let indices = self.indices();
        *indices.start()..*indices.end() + 1
    }

    #[must_use]
    pub(super) fn contains(self, index: usize) -> bool {
        self.indices().contains(&index)
    }

    /// Follow the entries after moving them.
    #[must_use]
    pub(super) const fn moved(self, delta: isize) -> Option<Self> {
        let (Some(anchor), Some(cursor)) = (
            self.anchor.checked_add_signed(delta),
            self.cursor.checked_add_signed(delta),
        ) else {
            return None;
        };
        Some(Self { anchor, cursor })
    }

    /// Follow the entries after they have been shifted.
    ///
    /// Discards the selection if entries have been inserted in between.
    #[must_use]
    fn shifted(self, shift: &EntriesShift) -> Option<Self> {
        let range = self.range();
        match *shift {
            EntriesShift::Move {
                range: ref moved,
                delta,
            } if *moved == range => self.moved(delta),
            EntriesShift::Move { .. } => Some(self),
            EntriesShift::Insert { before, count } => {
                if before <= range.start {
                    self.moved(count.try_into().ok()?)
                } else if range.end <= before {
                    Some(self)
                } else {
                    None
                }
            }
        }
    }

    /// Discard the selection if it exceeds the entries.
    #[must_use]
    pub(super) fn retain_within(self, entries_len: usize) -> Option<Self> {
        (self.range().end <= entries_len).then_some(self)
    }
}

/// User input that is preserved between frames.
#[derive(Debug, Default)]
pub(super) struct PlaylistDraft {
    /// The title of a new playlist.
    new_title: String,
    /// The entity that the edited properties have been initialized from.
    origin: Option<Entity>,
    title: String,
    notes: String,
    locked: bool,
    entry_selection: Option<EntrySelection>,
    is_delete_confirmation_open: bool,
}

impl PlaylistDraft {
    /// Re-initialize the draft whenever the selected playlist has been modified.
    ///
    /// Unsaved modifications of the properties are preserved when only
    /// the entries of the same playlist have been modified. The entry
    /// selection follows successfully shifted entries.
    pub(super) fn sync_with(
        &mut self,
        selected: Option<&LoadedPlaylist>,
        shifted_entries: Option<&ShiftedEntries>,
    ) {
        let Some(selected) = selected else {
            self.origin = None;
            self.entry_selection = None;
            self.is_delete_confirmation_open = false;
            return;
        };
        if self
            .origin
            .as_ref()
            .is_some_and(|origin| origin.hdr == selected.entity.hdr)
        {
            return;
        }
        let origin = self
            .origin
            .as_ref()
            .filter(|origin| origin.hdr.uid == selected.entity.hdr.uid);
        let is_same_playlist = origin.is_some();
        let is_modified = origin.is_some_and(|origin| self.is_modified(&origin.body));
        let playlist = &selected.entity.body.playlist;
        self.origin = Some(Entity::new(selected.entity.hdr.clone(), playlist.clone()));
        if !is_modified {
            self.title.clone_from(&playlist.title);
            self.notes = playlist.notes.clone().unwrap_or_default();
            self.locked = playlist.flags.contains(Flags::LOCKED);
        }
        if is_same_playlist {
            let shift = shifted_entries
                .filter(|shifted| shifted.entity_header == selected.entity.hdr)
                .map(|shifted| &shifted.shift);
            self.entry_selection = self
                .entry_selection
                .and_then(|selection| match shift {
                    Some(shift) => selection.shifted(shift),
                    None => Some(selection),
                })
                .and_then(|selection| selection.retain_within(selected.entries().len()));
        } else {
            self.entry_selection = None;
            self.is_delete_confirmation_open = false;
        }
    }

    #[must_use]
    fn is_modified(&self, playlist: &Playlist) -> bool {
        self.title.trim() != playlist.title.trim()
            || self.notes.trim() != playlist.notes.as_deref().unwrap_or_default().trim()
            || self.locked != playlist.flags.contains(Flags::LOCKED)
    }

    /// The action for saving the title, notes, and lock.
    #[must_use]
    fn update_action(&self) -> PlaylistAction {
        PlaylistAction::Update {
            title: self.title.clone(),
            notes: self.notes.clone(),
            locked: self.locked,
        }
    }

    /// Synchronize the draft and return the unsaved changes.
    #[must_use]
    pub(super) fn sync_pending_edit(
        &mut self,
        editor: Option<&PlaylistEditor>,
    ) -> PlaylistDraftEdit {
        let selected = editor.and_then(PlaylistEditor::selected);
        self.sync_with(selected, editor.and_then(PlaylistEditor::shifted_entries));
        let Some((editor, selected)) = editor.zip(selected) else {
            return PlaylistDraftEdit::Unmodified;
        };
        if !self.is_modified(&selected.entity.body.playlist) {
            PlaylistDraftEdit::Unmodified
        } else if editor.selected_for_update().is_some() && normalize_title(&self.title).is_some() {
            PlaylistDraftEdit::Savable(self.update_action())
        } else {
            PlaylistDraftEdit::NotSavable
        }
    }
}

/// The unsaved title, notes, and lock of the selected playlist.
#[derive(Debug)]
pub(super) enum PlaylistDraftEdit {
    Unmodified,
    /// Could be saved by the action.
    Savable(PlaylistAction),
    /// Either the title is missing or the playlist is currently busy.
    NotSavable,
}

/// The context of the track list for adding tracks.
#[derive(Debug, Clone, Copy)]
pub(super) struct PlaylistTrackContext<'a> {
    /// The tracks that are selected or edited in the track list, in order.
    pub(super) track_uids: &'a [TrackUid],
    /// Opening other tracks would discard pending edits.
    pub(super) is_track_editor_draft_modified: bool,
}

/// The side panel with all playlists and the selected playlist.
pub(super) fn render_playlist_panel(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    editor: &PlaylistEditor,
    draft: &mut PlaylistDraft,
    track_context: PlaylistTrackContext<'_>,
) {
    draft.sync_with(editor.selected(), editor.shifted_entries());
    if let Some(dragged) = DragAndDrop::payload::<DraggedTracks>(ui.ctx()) {
        paint_dragged_text(ui.ctx(), dragged.label.clone());
    }
    // Selecting another playlist or closing the panel would discard the draft.
    let is_modified = editor
        .selected()
        .is_some_and(|selected| draft.is_modified(&selected.entity.body.playlist));
    render_header(ui, msg_tx, editor, is_modified);
    if let Some(last_error) = editor.last_error() {
        ui.colored_label(ui.visuals().error_fg_color, last_error);
    }
    render_create_playlist(ui, msg_tx, editor, draft, is_modified);
    ui.separator();
    render_playlist_list(ui, msg_tx, editor, is_modified);
    ui.separator();
    if let Some(selected) = editor.selected() {
        render_selected_playlist(ui, msg_tx, editor, selected, draft, track_context);
        if draft.is_delete_confirmation_open {
            render_delete_dialog(ui.ctx(), msg_tx, selected, draft);
        }
    } else if editor.selected_uid().is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Loading playlist…");
        });
    } else if !editor.playlists().is_empty() {
        ui.weak("Select a playlist to view and edit its tracks.");
    }
}

fn render_header(ui: &mut Ui, msg_tx: &MessageSender, editor: &PlaylistEditor, is_modified: bool) {
    ui.horizontal(|ui| {
        ui.heading("Playlists");
        help_icon(
            ui,
            "Select a playlist to view and edit its tracks.\n\
             Drag tracks from the track list into the entries of the selected playlist,\n\
             or right-click them to append them.\n\
             Click an entry to select it, Shift+click to select a range.\n\
             Double-click an entry to open the track editor.\n\
             Changes of the title, notes, and lock need to be saved. All other changes\n\
             are saved immediately.",
        );
        if editor.is_pending() {
            ui.spinner();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(!is_modified, Button::new("✖"))
                .on_hover_text("Close the playlists.")
                .on_disabled_hover_text(UNSAVED_CHANGES_HINT)
                .clicked()
            {
                msg_tx.send_action(PlaylistAction::Close);
            }
            if ui
                .add_enabled(!editor.is_pending(), Button::new("🔄"))
                .on_hover_text("Reload the playlists.")
                .clicked()
            {
                msg_tx.send_action(PlaylistAction::Reload);
            }
        });
    });
}

fn render_create_playlist(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    editor: &PlaylistEditor,
    draft: &mut PlaylistDraft,
    is_modified: bool,
) {
    ui.horizontal(|ui| {
        // The new playlist is selected after it has been created.
        let could_create =
            !is_modified && editor.could_modify() && normalize_title(&draft.new_title).is_some();
        let button_response = ui
            .add_enabled(could_create, Button::new("➕ Create"))
            .on_hover_text("Create a new playlist with this title.");
        let button_response = if is_modified {
            button_response.on_disabled_hover_text(UNSAVED_CHANGES_HINT)
        } else {
            button_response
        };
        let input_response = ui.add(
            TextEdit::singleline(&mut draft.new_title)
                .hint_text("New playlist…")
                .desired_width(ui.available_width()),
        );
        let is_submitted =
            input_response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        if button_response.clicked() || (could_create && is_submitted) {
            msg_tx.send_action(PlaylistAction::Create {
                title: std::mem::take(&mut draft.new_title),
            });
        }
    });
}

fn render_playlist_list(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    editor: &PlaylistEditor,
    is_modified: bool,
) {
    let playlists = editor.playlists();
    if playlists.is_empty() {
        if editor.is_pending() {
            ui.weak("Loading playlists…");
        } else {
            ui.weak("No playlists.");
        }
        return;
    }
    let max_height = ui.available_height() * PLAYLIST_LIST_MAX_HEIGHT_RATIO;
    ScrollArea::vertical()
        .id_salt("playlist-list")
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for summary in playlists {
                let playlist = &summary.entity.body;
                let uid = &summary.entity.hdr.uid;
                let is_selected = editor.selected_uid() == Some(uid);
                let title = if playlist.flags.contains(Flags::LOCKED) {
                    RichText::new(format!("🔒 {}", playlist.title))
                } else {
                    RichText::new(&playlist.title)
                };
                let response = ui.add_enabled(
                    !editor.is_pending() && (is_selected || !is_modified),
                    Button::selectable(is_selected, title)
                        .right_text(RichText::new(summary.entries.total_count.to_string()).weak())
                        .truncate()
                        .min_size(egui::vec2(ui.available_width(), 0.0)),
                );
                let response = if let Some(notes) = &playlist.notes {
                    response.on_hover_text(notes)
                } else {
                    response
                };
                let response = if is_modified && !is_selected {
                    response.on_disabled_hover_text(UNSAVED_CHANGES_HINT)
                } else {
                    response
                };
                if response.clicked() && !is_selected {
                    msg_tx.send_action(PlaylistAction::Select(Some(uid.clone())));
                }
            }
        });
}

fn render_selected_playlist(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    editor: &PlaylistEditor,
    selected: &LoadedPlaylist,
    draft: &mut PlaylistDraft,
    track_context: PlaylistTrackContext<'_>,
) {
    render_playlist_properties(ui, msg_tx, editor, selected, draft);
    ui.separator();
    let is_editable = editor.editable_selected().is_some();
    render_entries_toolbar(ui, msg_tx, selected, draft, track_context, is_editable);
    render_entries(ui, msg_tx, selected, draft, track_context, is_editable);
}

fn render_playlist_properties(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    editor: &PlaylistEditor,
    selected: &LoadedPlaylist,
    draft: &mut PlaylistDraft,
) {
    let playlist = &selected.entity.body.playlist;
    let could_update = editor.selected_for_update().is_some();
    let is_title_valid = normalize_title(&draft.title).is_some();
    egui::Grid::new("playlist-properties")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label("Title:");
            let mut title_edit = TextEdit::singleline(&mut draft.title)
                .desired_width(ui.available_width())
                .interactive(could_update && !draft.locked);
            if !is_title_valid {
                title_edit = title_edit.text_color(ui.visuals().error_fg_color);
            }
            ui.add(title_edit);
            ui.end_row();
            ui.label("Notes:");
            ui.add(
                TextEdit::multiline(&mut draft.notes)
                    .desired_rows(NOTES_ROWS)
                    .desired_width(ui.available_width())
                    .interactive(could_update && !draft.locked),
            );
            ui.end_row();
        });
    ui.horizontal(|ui| {
        let is_modified = draft.is_modified(playlist);
        if ui
            .add_enabled(
                could_update && is_modified && is_title_valid,
                Button::new("Save"),
            )
            .on_hover_text("Save the title, notes, and lock of the playlist.")
            .clicked()
        {
            msg_tx.send_action(draft.update_action());
        }
        if ui
            .add_enabled(could_update && is_modified, Button::new("Revert"))
            .on_hover_text("Discard the changes of the title, notes, and lock.")
            .clicked()
        {
            // Re-initialized from the entity when rendering the next frame.
            draft.origin = None;
        }
        ui.add_enabled(
            could_update,
            egui::Checkbox::new(&mut draft.locked, "Locked"),
        )
        .on_hover_text("Prevent modifications of the playlist until unlocked. Needs to be saved.");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(editor.editable_selected().is_some(), Button::new("Delete…"))
                .on_hover_text("Delete the playlist. Asks for confirmation.")
                .clicked()
            {
                draft.is_delete_confirmation_open = true;
            }
        });
    });
}

fn render_entries_toolbar(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    selected: &LoadedPlaylist,
    draft: &mut PlaylistDraft,
    track_context: PlaylistTrackContext<'_>,
    is_editable: bool,
) {
    let entries_len = selected.entries().len();
    let selection = draft.entry_selection;
    let could_edit =
        |edit: &EntriesEdit| is_editable && is_applicable_entries_edit(edit, entries_len);
    ui.horizontal_wrapped(|ui| {
        let track_count = track_context.track_uids.len();
        let add_text = match track_count {
            0 | 1 => "➕ Add track".to_owned(),
            count => format!("➕ Add {count} tracks"),
        };
        // Only applicable with tracks. The tracks are only copied when clicked.
        let could_append = is_editable && track_count > 0;
        if ui
            .add_enabled(could_append, Button::new(add_text))
            .on_hover_text("Append the edited or selected tracks of the track list.")
            .on_disabled_hover_text(
                "Select or edit tracks in the track list to add them to the playlist.",
            )
            .clicked()
        {
            msg_tx.send_action(PlaylistAction::EditEntries(EntriesEdit::Append(
                track_context.track_uids.to_vec(),
            )));
        }
        let move_entries = |delta| {
            selection.map(|selection| EntriesEdit::Move {
                range: selection.range(),
                delta,
            })
        };
        for (delta, text, hover_text) in [
            (-1, "⏶", "Move the selected entries up."),
            (1, "⏷", "Move the selected entries down."),
        ] {
            let edit = move_entries(delta);
            if ui
                .add_enabled(edit.as_ref().is_some_and(could_edit), Button::new(text))
                .on_hover_text(hover_text)
                .clicked()
                && let Some(edit) = edit
            {
                // The selection follows the entries after they have been moved.
                msg_tx.send_action(PlaylistAction::EditEntries(edit));
            }
        }
        let remove = selection.map(|selection| EntriesEdit::Remove(selection.range()));
        if ui
            .add_enabled(remove.as_ref().is_some_and(could_edit), Button::new("🗑"))
            .on_hover_text("Remove the selected entries from the playlist.")
            .clicked()
            && let Some(remove) = remove
        {
            msg_tx.send_action(PlaylistAction::EditEntries(remove));
            draft.entry_selection = None;
        }
        ui.menu_button("☰", |ui| {
            for (edit, text) in [
                (EntriesEdit::Reverse, "Reverse order"),
                (EntriesEdit::Shuffle, "Shuffle"),
            ] {
                if ui
                    .add_enabled(could_edit(&edit), Button::new(text))
                    .clicked()
                {
                    msg_tx.send_action(PlaylistAction::EditEntries(edit));
                    draft.entry_selection = None;
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text("Reorder all entries.");
    });
}

fn render_entries(
    ui: &mut Ui,
    msg_tx: &MessageSender,
    selected: &LoadedPlaylist,
    draft: &mut PlaylistDraft,
    track_context: PlaylistTrackContext<'_>,
    is_editable: bool,
) {
    let entries = selected.entries();
    let dragged = DragAndDrop::payload::<DraggedTracks>(ui.ctx()).filter(|_| is_editable);
    if entries.is_empty() {
        ui.weak("No entries.");
    }
    let row_height = ui.spacing().interact_size.y;
    let index_width = entries.len().to_string().len();
    let pointer_y = ui
        .ctx()
        .pointer_interact_pos()
        .map(|pointer_pos| pointer_pos.y);
    // The index of the entry to insert before and the position of the insertion marker.
    let mut drop_position_of_hovered_entry = None;
    // Tracks that are dropped below the entries are appended.
    let mut last_entry_bottom = None;
    let output = ScrollArea::vertical()
        .id_salt("playlist-entries")
        .auto_shrink(false)
        .show_rows(ui, row_height, entries.len(), |ui, row_range| {
            for index in row_range {
                let entry = &entries[index];
                let is_selected = draft
                    .entry_selection
                    .is_some_and(|selection| selection.contains(index));
                let track_uid = entry_track_uid(entry);
                let label = track_uid.map(|uid| selected.track_labels.get(uid));
                let mut text = format!(
                    "{:>index_width$}. {}",
                    index + 1,
                    match label {
                        Some(Some(label)) => label.as_str(),
                        Some(None) => "⚠ Missing track",
                        None => "———",
                    }
                );
                if let Some(title) = &entry.title {
                    text = format!("{text} ({title})");
                }
                let text = match label {
                    Some(Some(_)) => RichText::new(text),
                    Some(None) => RichText::new(text).color(ui.visuals().warn_fg_color),
                    None => RichText::new(text).weak(),
                };
                let response = ui.add(
                    Button::selectable(is_selected, text)
                        .truncate()
                        .min_size(egui::vec2(ui.available_width(), row_height))
                        .sense(Sense::click()),
                );
                if dragged.is_some()
                    && let Some(pointer_y) = pointer_y
                    && ui.rect_contains_pointer(response.rect)
                {
                    drop_position_of_hovered_entry =
                        Some(drop_position(index, response.rect, pointer_y));
                }
                if index + 1 == entries.len() {
                    last_entry_bottom = Some(response.rect.bottom());
                }
                let response = entry_hover_text(response, entry, track_uid.is_some());
                if response.clicked() {
                    let is_extending = ui.input(|input| input.modifiers.shift);
                    draft.entry_selection = Some(match draft.entry_selection {
                        Some(selection) if is_extending => selection.extend_to(index),
                        _ => EntrySelection::single(index),
                    });
                }
                if response.double_clicked()
                    && let Some(track_uid) = track_uid
                    && !track_context.is_track_editor_draft_modified
                {
                    msg_tx.send_action(TrackEditAction::Open(track_uid.clone()));
                }
            }
        });
    if let Some(dragged) = dragged {
        let (before, marker_y) = drop_position_of_hovered_entry
            .map_or((entries.len(), last_entry_bottom), |(before, marker_y)| {
                (before, Some(marker_y))
            });
        handle_dropped_tracks(ui, msg_tx, &dragged, output.inner_rect, before, marker_y);
    }
}

/// Highlight the drop target while hovering and insert the tracks when dropped.
fn handle_dropped_tracks(
    ui: &Ui,
    msg_tx: &MessageSender,
    dragged: &DraggedTracks,
    drop_rect: Rect,
    before: usize,
    marker_y: Option<f32>,
) {
    if !ui.rect_contains_pointer(drop_rect) {
        return;
    }
    let stroke = drop_target_stroke(ui.visuals());
    let painter = ui.painter_at(drop_rect);
    if let Some(marker_y) = marker_y {
        painter.hline(drop_rect.x_range(), marker_y, stroke);
    } else {
        painter.rect_stroke(
            drop_rect,
            egui::CornerRadius::ZERO,
            stroke,
            egui::StrokeKind::Inside,
        );
    }
    if ui.input(|input| input.pointer.any_released()) {
        // The selected entries follow the inserted entries when succeeded.
        msg_tx.send_action(PlaylistAction::EditEntries(EntriesEdit::Insert {
            before,
            track_uids: dragged.track_uids.clone(),
        }));
    }
}

fn entry_hover_text(
    response: Response,
    entry: &aoide::playlist::Entry,
    is_track: bool,
) -> Response {
    let added = entry.added_ts.strftime("%Y-%m-%d %H:%M:%S UTC");
    let mut hover_text = format!("Added: {added}");
    if let Some(notes) = &entry.notes {
        hover_text.push('\n');
        hover_text.push_str(notes);
    }
    if is_track {
        hover_text.push_str("\nDouble-click to open the track editor.");
    }
    response.on_hover_text(hover_text)
}

/// Ask for confirmation, because deleting could not be undone.
fn render_delete_dialog(
    ctx: &Context,
    msg_tx: &MessageSender,
    selected: &LoadedPlaylist,
    draft: &mut PlaylistDraft,
) {
    let response = Modal::new(Id::unique("playlist-delete-dialog")).show(ctx, |ui| {
        ui.set_width(super::pending_edits::DIALOG_WIDTH);
        ui.heading("Delete playlist?");
        ui.add_space(4.0);
        let playlist = &selected.entity.body.playlist;
        let entries_len = selected.entries().len();
        ui.label(format!(
            "The playlist “{title}” with {entries_len} {entries} will be deleted. The tracks \
             remain in the collection.",
            title = playlist.title,
            entries = if entries_len == 1 { "entry" } else { "entries" },
        ));
        ui.colored_label(ui.visuals().warn_fg_color, "This cannot be undone.");
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Delete").clicked() {
                msg_tx.send_action(PlaylistAction::Delete);
                draft.is_delete_confirmation_open = false;
            }
            if ui.button("Cancel").clicked() {
                draft.is_delete_confirmation_open = false;
            }
        });
    });
    if response.should_close() {
        draft.is_delete_confirmation_open = false;
    }
}

#[cfg(test)]
mod tests;

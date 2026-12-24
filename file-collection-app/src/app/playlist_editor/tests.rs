// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;

use aoide::{
    EntityUid,
    api::playlist::EntityWithEntriesSummary,
    playlist::{Entity, EntriesSummary, Item, PlaylistWithEntries},
};

use crate::{
    app::{Action, Message},
    library::playlist::{Snapshot, track_entry},
};

use super::*;

fn new_track_uid() -> TrackUid {
    TrackUid::from_untyped(EntityUid::random())
}

fn new_collection_uid() -> CollectionUid {
    CollectionUid::from_untyped(EntityUid::random())
}

fn new_loaded_playlist(playlist: Playlist, track_count: usize) -> LoadedPlaylist {
    let entries = (0..track_count)
        .map(|_| track_entry(new_track_uid(), jiff::Timestamp::UNIX_EPOCH))
        .collect();
    LoadedPlaylist {
        entity: aoide::playlist::EntityWithEntries::new(
            EntityHeader::initial_random(),
            PlaylistWithEntries { playlist, entries },
        ),
        track_labels: HashMap::new(),
    }
}

fn summary_of(loaded: &LoadedPlaylist) -> PlaylistSummary {
    EntityWithEntriesSummary {
        entity: Entity::new(
            loaded.entity.hdr.clone(),
            loaded.entity.body.playlist.clone(),
        ),
        entries: EntriesSummary {
            total_count: loaded.entries().len(),
            ..EntriesSummary::EMPTY
        },
    }
}

fn outcome(request_id: u64, selected: Option<LoadedPlaylist>) -> Outcome {
    let playlists = selected.iter().map(summary_of).collect();
    Outcome {
        request_id,
        collection_uid: new_collection_uid(),
        operation_error: None,
        snapshot: Ok(Snapshot {
            playlists,
            selected,
        }),
    }
}

/// An editor with a loaded and selected playlist.
fn editor_with_selected(playlist: Playlist, track_count: usize) -> PlaylistEditor {
    let mut editor = PlaylistEditor::new();
    let selected = new_loaded_playlist(playlist, track_count);
    let request_id =
        editor.start_request(&Operation::Reload, Some(selected.entity.hdr.uid.clone()));
    assert!(editor.finish_request(outcome(request_id, Some(selected))));
    editor
}

#[test]
fn outdated_results_are_discarded() {
    let mut editor = PlaylistEditor::new();
    let outdated_request_id = editor.start_request(&Operation::Reload, None);
    let request_id = editor.start_request(&Operation::Reload, None);
    assert!(!editor.finish_request(outcome(outdated_request_id, None)));
    assert!(editor.is_pending());
    assert!(editor.finish_request(outcome(request_id, None)));
    assert!(!editor.is_pending());
}

#[test]
fn results_after_reset_are_discarded() {
    let mut editor = PlaylistEditor::new();
    let request_id = editor.start_request(&Operation::Reload, None);
    editor.reset();
    assert!(!editor.is_pending());
    assert!(!editor.finish_request(outcome(request_id, None)));
    assert_eq!(None, editor.collection_uid());
}

#[test]
fn selection_is_updated_immediately_and_reset_from_the_result() {
    let mut editor = PlaylistEditor::new();
    let deleted_uid = PlaylistUid::from_untyped(EntityUid::random());
    let request_id = editor.start_request(&Operation::Reload, Some(deleted_uid.clone()));
    assert_eq!(Some(&deleted_uid), editor.selected_uid());
    // The playlist does not exist anymore.
    assert!(editor.finish_request(outcome(request_id, None)));
    assert_eq!(None, editor.selected_uid());
    assert!(editor.selected().is_none());
}

#[test]
fn aborted_request_restores_the_selection() {
    let mut editor = editor_with_selected(new_playlist("Playlist".to_owned()), 0);
    let selected_uid = editor.selected_uid().cloned();
    editor.start_request(
        &Operation::Reload,
        Some(PlaylistUid::from_untyped(EntityUid::random())),
    );
    editor.abort_request();
    assert!(!editor.is_pending());
    assert_eq!(selected_uid.as_ref(), editor.selected_uid());
}

#[test]
fn failed_reload_keeps_the_playlists_and_reports_the_error() {
    let mut editor = editor_with_selected(new_playlist("Playlist".to_owned()), 2);
    let request_id = editor.start_request(&Operation::Reload, editor.selected_uid().cloned());
    let failed = Outcome {
        request_id,
        collection_uid: new_collection_uid(),
        operation_error: Some("operation failed".to_owned()),
        snapshot: Err("reload failed".to_owned()),
    };
    assert!(editor.finish_request(failed));
    assert_eq!(1, editor.playlists().len());
    assert!(editor.selected().is_some());
    // The error of the operation is more relevant.
    assert_eq!(Some("operation failed"), editor.last_error());

    // Errors are cleared by the next successful request.
    let request_id = editor.start_request(&Operation::Reload, None);
    assert!(editor.finish_request(outcome(request_id, None)));
    assert_eq!(None, editor.last_error());
}

#[test]
fn no_operations_while_pending() {
    let mut editor = editor_with_selected(new_playlist("Playlist".to_owned()), 2);
    editor.start_request(&Operation::Reload, editor.selected_uid().cloned());
    assert!(editor.operation(PlaylistAction::Reload).is_none());
    assert!(
        editor
            .operation(PlaylistAction::Create {
                title: "New".to_owned()
            })
            .is_none()
    );
    assert!(editor.operation(PlaylistAction::Delete).is_none());
    assert!(editor.editable_selected().is_none());
}

#[test]
fn create_requires_a_title() {
    let editor = PlaylistEditor::new();
    assert!(
        editor
            .operation(PlaylistAction::Create {
                title: " \t".to_owned()
            })
            .is_none()
    );
    let Some((Operation::Create(playlist), None)) = editor.operation(PlaylistAction::Create {
        title: "  New playlist ".to_owned(),
    }) else {
        panic!("not created");
    };
    assert_eq!("New playlist", playlist.title);
    assert!(playlist.flags.is_empty());
}

#[test]
fn select_reloads_with_another_playlist() {
    let editor = editor_with_selected(new_playlist("Playlist".to_owned()), 0);
    let other_uid = PlaylistUid::from_untyped(EntityUid::random());
    let Some((Operation::Reload, Some(selected_uid))) =
        editor.operation(PlaylistAction::Select(Some(other_uid.clone())))
    else {
        panic!("not selected");
    };
    assert_eq!(other_uid, selected_uid);
}

#[test]
fn update_normalizes_the_properties() {
    let editor = editor_with_selected(new_playlist("Playlist".to_owned()), 0);
    let Some((
        Operation::Update {
            entity_header,
            playlist,
        },
        _,
    )) = editor.operation(PlaylistAction::Update {
        title: " Renamed ".to_owned(),
        notes: "  ".to_owned(),
        locked: true,
    })
    else {
        panic!("not updated");
    };
    assert_eq!(editor.selected().unwrap().entity.hdr, entity_header);
    assert_eq!("Renamed", playlist.title);
    assert_eq!(None, playlist.notes);
    assert!(playlist.flags.contains(Flags::LOCKED));
}

#[test]
fn update_without_changes_or_title_is_discarded() {
    let editor = editor_with_selected(new_playlist("Playlist".to_owned()), 0);
    let update = |title: &str| PlaylistAction::Update {
        title: title.to_owned(),
        notes: String::new(),
        locked: false,
    };
    assert!(editor.operation(update("Playlist ")).is_none());
    assert!(editor.operation(update("")).is_none());
}

#[test]
fn locked_playlists_could_only_be_unlocked() {
    let mut playlist = new_playlist("Locked".to_owned());
    playlist.flags.insert(Flags::LOCKED);
    let editor = editor_with_selected(playlist, 2);
    assert!(editor.editable_selected().is_none());
    assert!(editor.operation(PlaylistAction::Delete).is_none());
    assert!(
        editor
            .operation(PlaylistAction::EditEntries(EntriesEdit::Shuffle))
            .is_none()
    );
    let Some((Operation::Update { playlist, .. }, _)) = editor.operation(PlaylistAction::Update {
        title: "Locked".to_owned(),
        notes: String::new(),
        locked: false,
    }) else {
        panic!("not unlocked");
    };
    assert!(!playlist.flags.contains(Flags::LOCKED));
}

#[test]
fn delete_the_selected_playlist() {
    let editor = editor_with_selected(new_playlist("Playlist".to_owned()), 0);
    let selected_uid = editor.selected_uid().cloned().unwrap();
    let Some((Operation::Purge(purged_uid), _)) = editor.operation(PlaylistAction::Delete) else {
        panic!("not deleted");
    };
    assert_eq!(selected_uid, purged_uid);
}

#[test]
fn entries_edits_require_a_selected_playlist() {
    let editor = PlaylistEditor::new();
    assert!(
        editor
            .operation(PlaylistAction::EditEntries(EntriesEdit::Append(vec![
                new_track_uid()
            ])))
            .is_none()
    );
}

#[test]
fn inapplicable_entries_edits_are_discarded() {
    let editor = editor_with_selected(new_playlist("Playlist".to_owned()), 3);
    let is_applicable = |edit| {
        editor
            .operation(PlaylistAction::EditEntries(edit))
            .is_some()
    };
    assert!(is_applicable(EntriesEdit::Append(vec![new_track_uid()])));
    assert!(!is_applicable(EntriesEdit::Append(Vec::new())));
    assert!(is_applicable(EntriesEdit::Remove(0..3)));
    assert!(!is_applicable(EntriesEdit::Remove(1..1)));
    assert!(!is_applicable(EntriesEdit::Remove(2..4)));
    assert!(is_applicable(EntriesEdit::Move {
        range: 1..3,
        delta: -1
    }));
    assert!(is_applicable(EntriesEdit::Move {
        range: 0..2,
        delta: 1
    }));
    assert!(!is_applicable(EntriesEdit::Move {
        range: 0..2,
        delta: -1
    }));
    assert!(!is_applicable(EntriesEdit::Move {
        range: 1..3,
        delta: 1
    }));
    assert!(!is_applicable(EntriesEdit::Move {
        range: 1..2,
        delta: 0
    }));
    assert!(is_applicable(EntriesEdit::Reverse));
    assert!(is_applicable(EntriesEdit::Shuffle));

    let single = editor_with_selected(new_playlist("Single".to_owned()), 1);
    assert!(
        single
            .operation(PlaylistAction::EditEntries(EntriesEdit::Shuffle))
            .is_none()
    );
}

#[test]
fn entry_selection_ranges() {
    let selection = EntrySelection::single(3);
    assert_eq!(3..4, selection.range());
    // Extending backwards.
    let selection = selection.extend_to(1);
    assert_eq!(1..4, selection.range());
    assert!(selection.contains(1));
    assert!(selection.contains(3));
    assert!(!selection.contains(4));
    // The anchor remains when extending again.
    assert_eq!(3..6, selection.extend_to(5).range());
}

#[test]
fn entry_selection_follows_shifted_entries() {
    let selection = EntrySelection::single(1).extend_to(2);
    assert_eq!(Some(0..2), selection.moved(-1).map(EntrySelection::range));
    assert_eq!(Some(2..4), selection.moved(1).map(EntrySelection::range));
    assert_eq!(None, EntrySelection::single(0).moved(-1));
}

#[test]
fn entry_selection_is_discarded_beyond_the_entries() {
    let selection = EntrySelection::single(1).extend_to(2);
    assert_eq!(Some(selection), selection.retain_within(3));
    assert_eq!(None, selection.retain_within(2));
}

#[test]
fn draft_is_reinitialized_after_modifications() {
    let mut playlist = new_loaded_playlist(new_playlist("Playlist".to_owned()), 3);
    let mut draft = PlaylistDraft::default();
    draft.sync_with(Some(&playlist), None);
    assert_eq!("Playlist", draft.title.as_str());
    draft.entry_selection = Some(EntrySelection::single(1).extend_to(2));

    // The same revision preserves the edited title.
    draft.title = "Edited".to_owned();
    draft.sync_with(Some(&playlist), None);
    assert_eq!("Edited", draft.title.as_str());

    // Another revision of the same playlist preserves the entry selection.
    draft.title = "Playlist".to_owned();
    playlist.entity.raw.hdr = playlist.entity.hdr.clone().next_rev().unwrap();
    playlist.entity.raw.body.playlist.title = "Renamed".to_owned();
    draft.sync_with(Some(&playlist), None);
    assert_eq!("Renamed", draft.title.as_str());
    assert_eq!(Some(1..3), draft.entry_selection.map(EntrySelection::range));

    // Removing entries discards a selection that exceeds the entries.
    playlist.entity.raw.hdr = playlist.entity.hdr.clone().next_rev().unwrap();
    playlist.entity.raw.body.entries.pop();
    draft.sync_with(Some(&playlist), None);
    assert_eq!(None, draft.entry_selection);
}

#[test]
fn unsaved_properties_are_preserved_when_modifying_entries() {
    let mut playlist = new_loaded_playlist(new_playlist("Playlist".to_owned()), 3);
    let mut draft = PlaylistDraft::default();
    draft.sync_with(Some(&playlist), None);
    draft.title = "Edited".to_owned();
    draft.notes = "Notes".to_owned();
    draft.locked = true;

    // Append an entry.
    playlist.entity.raw.hdr = playlist.entity.hdr.clone().next_rev().unwrap();
    let entry = playlist.entity.body.entries[0].clone();
    playlist.entity.raw.body.entries.push(entry);
    draft.sync_with(Some(&playlist), None);
    assert_eq!("Edited", draft.title.as_str());
    assert_eq!("Notes", draft.notes.as_str());
    assert!(draft.locked);

    // Reverting re-initializes the draft from the entity.
    draft.origin = None;
    draft.sync_with(Some(&playlist), None);
    assert_eq!("Playlist", draft.title.as_str());
    assert_eq!("", draft.notes.as_str());
    assert!(!draft.locked);
}

#[test]
fn entry_selection_follows_only_successfully_shifted_entries() {
    let mut editor = editor_with_selected(new_playlist("Playlist".to_owned()), 4);
    let mut draft = PlaylistDraft::default();
    draft.sync_with(editor.selected(), editor.shifted_entries());
    draft.entry_selection = Some(EntrySelection::single(2).extend_to(3));

    let move_up = |editor: &PlaylistEditor| {
        editor
            .operation(PlaylistAction::EditEntries(EntriesEdit::Move {
                range: 2..4,
                delta: -1,
            }))
            .expect("applicable")
    };
    let next_revision = |editor: &PlaylistEditor| {
        let mut selected = new_loaded_playlist(new_playlist("Playlist".to_owned()), 4);
        selected.entity.raw.hdr = editor
            .selected()
            .unwrap()
            .entity
            .hdr
            .clone()
            .next_rev()
            .unwrap();
        selected
    };

    // Failed: The selection is unchanged.
    let (operation, selected_uid) = move_up(&editor);
    let request_id = editor.start_request(&operation, selected_uid);
    let mut unchanged = new_loaded_playlist(new_playlist("Playlist".to_owned()), 4);
    unchanged.entity.raw.hdr = editor.selected().unwrap().entity.hdr.clone();
    let mut failed = outcome(request_id, Some(unchanged));
    failed.operation_error = Some("conflict".to_owned());
    assert!(editor.finish_request(failed));
    assert!(editor.shifted_entries().is_none());
    draft.sync_with(editor.selected(), editor.shifted_entries());
    assert_eq!(Some(2..4), draft.entry_selection.map(EntrySelection::range));

    // Succeeded: The selection follows the entries.
    let (operation, selected_uid) = move_up(&editor);
    let request_id = editor.start_request(&operation, selected_uid);
    let moved = next_revision(&editor);
    assert!(editor.finish_request(outcome(request_id, Some(moved))));
    draft.sync_with(editor.selected(), editor.shifted_entries());
    assert_eq!(Some(1..3), draft.entry_selection.map(EntrySelection::range));
}

#[test]
fn failed_reload_after_successful_operation_discards_the_selected_playlist() {
    let mut editor = editor_with_selected(new_playlist("Playlist".to_owned()), 2);
    let request_id = editor.start_request(&Operation::Reload, editor.selected_uid().cloned());
    let failed = Outcome {
        request_id,
        collection_uid: new_collection_uid(),
        operation_error: None,
        snapshot: Err("reload failed".to_owned()),
    };
    assert!(editor.finish_request(failed));
    // The revision of the selected playlist might be outdated.
    assert!(editor.selected().is_none());
    assert_eq!(Some("reload failed"), editor.last_error());
}

#[test]
fn no_modifications_while_the_collection_is_busy() {
    let mut editor = editor_with_selected(new_playlist("Playlist".to_owned()), 2);
    editor.set_collection_busy(true);
    assert!(editor.editable_selected().is_none());
    assert!(editor.operation(PlaylistAction::Delete).is_none());
    assert!(
        editor
            .operation(PlaylistAction::Create {
                title: "New".to_owned()
            })
            .is_none()
    );
    // The playlists could still be viewed.
    assert!(editor.operation(PlaylistAction::Reload).is_some());
    editor.set_collection_busy(false);
    assert!(editor.editable_selected().is_some());
}

#[test]
fn deferred_refresh_is_consumed_once() {
    let mut editor = PlaylistEditor::new();
    assert!(!editor.take_deferred_refresh());
    editor.defer_refresh();
    assert!(editor.take_deferred_refresh());
    assert!(!editor.take_deferred_refresh());
}

#[test]
fn results_for_a_previous_editor_are_discarded() {
    let mut previous = PlaylistEditor::new();
    let outdated_request_id = previous.start_request(&Operation::Reload, None);
    // Closing and re-opening the playlists replaces the editor.
    let mut editor = PlaylistEditor::new();
    let request_id = editor.start_request(&Operation::Reload, None);
    assert!(!editor.finish_request(outcome(outdated_request_id, None)));
    assert!(editor.is_pending());
    assert!(editor.finish_request(outcome(request_id, None)));
}

#[test]
fn entry_selection_follows_inserted_entries() {
    let selection = EntrySelection::single(2).extend_to(3);
    let insert = |before| EntriesShift::Insert { before, count: 2 };
    // Before the selection.
    assert_eq!(
        Some(4..6),
        selection.shifted(&insert(2)).map(EntrySelection::range)
    );
    // After the selection.
    assert_eq!(
        Some(2..4),
        selection.shifted(&insert(4)).map(EntrySelection::range)
    );
    // In between.
    assert_eq!(None, selection.shifted(&insert(3)));
}

#[test]
fn drop_position_depends_on_the_pointed_half_of_the_entry() {
    let rect = Rect::from_min_max(egui::pos2(0.0, 20.0), egui::pos2(100.0, 40.0));
    assert_eq!((3, 20.0), drop_position(3, rect, 25.0));
    assert_eq!((4, 40.0), drop_position(3, rect, 35.0));
}

#[test]
fn inserting_requires_tracks_and_a_valid_position() {
    let insert = |before, track_uids| EntriesEdit::Insert { before, track_uids };
    assert!(is_applicable_entries_edit(
        &insert(1, vec![new_track_uid()]),
        2
    ));
    // At the end.
    assert!(is_applicable_entries_edit(
        &insert(2, vec![new_track_uid()]),
        2
    ));
    assert!(!is_applicable_entries_edit(
        &insert(3, vec![new_track_uid()]),
        2
    ));
    assert!(!is_applicable_entries_edit(&insert(0, Vec::new()), 2));
}

#[test]
fn draft_is_reset_for_another_playlist() {
    let playlist = new_loaded_playlist(new_playlist("Playlist".to_owned()), 3);
    let mut draft = PlaylistDraft::default();
    draft.sync_with(Some(&playlist), None);
    draft.entry_selection = Some(EntrySelection::single(0));
    draft.is_delete_confirmation_open = true;

    let other = new_loaded_playlist(new_playlist("Other".to_owned()), 3);
    draft.sync_with(Some(&other), None);
    assert_eq!("Other", draft.title.as_str());
    assert_eq!(None, draft.entry_selection);
    assert!(!draft.is_delete_confirmation_open);
}

#[test]
fn draft_detects_modifications() {
    let playlist = new_loaded_playlist(new_playlist("Playlist".to_owned()), 0);
    let mut draft = PlaylistDraft::default();
    draft.sync_with(Some(&playlist), None);
    let properties = &playlist.entity.body.playlist;
    assert!(!draft.is_modified(properties));
    // Surrounding whitespace is ignored.
    draft.title = " Playlist ".to_owned();
    assert!(!draft.is_modified(properties));
    draft.notes = "Notes".to_owned();
    assert!(draft.is_modified(properties));
    draft.notes.clear();
    draft.locked = true;
    assert!(draft.is_modified(properties));
}

#[test]
fn render_panel_without_panicking() {
    let ctx = Context::default();
    let (tx, _rx) = std::sync::mpsc::channel();
    let msg_tx = MessageSender::new(ctx.clone(), tx);
    let mut selected = new_loaded_playlist(new_playlist("Playlist".to_owned()), 3);
    let labeled_uid = entry_track_uid(&selected.entries()[0]).cloned().unwrap();
    selected
        .track_labels
        .insert(labeled_uid.clone(), "Artist - Title".to_owned());
    selected.entity.raw.body.entries[1].item = Item::Separator(Default::default());
    let mut editor = PlaylistEditor::new();
    let request_id =
        editor.start_request(&Operation::Reload, Some(selected.entity.hdr.uid.clone()));
    assert!(editor.finish_request(outcome(request_id, Some(selected))));
    let mut draft = PlaylistDraft::default();
    for _ in 0..2 {
        let mut output = ctx.run_ui(Default::default(), |ui| {
            render_playlist_panel(
                ui,
                &msg_tx,
                &editor,
                &mut draft,
                PlaylistTrackContext {
                    track_uids: std::slice::from_ref(&labeled_uid),
                    is_track_editor_draft_modified: false,
                },
            );
        });
        // No renderer is available for applying the textures.
        output.textures_delta.clear();
    }
    assert_eq!("Playlist", draft.title.as_str());
}

/// Release the dragged tracks at the given position over the panel.
fn drop_tracks_on_panel(
    editor: &PlaylistEditor,
    track_uids: &[TrackUid],
    pos: egui::Pos2,
) -> Vec<Message> {
    let ctx = Context::default();
    let (tx, rx) = std::sync::mpsc::channel();
    let msg_tx = MessageSender::new(ctx.clone(), tx);
    let mut draft = PlaylistDraft::default();
    DragAndDrop::set_payload(
        &ctx,
        DraggedTracks {
            track_uids: track_uids.to_vec(),
            label: "Dragged".to_owned(),
        },
    );
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    ] {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 600.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            render_playlist_panel(
                ui,
                &msg_tx,
                editor,
                &mut draft,
                PlaylistTrackContext {
                    track_uids: &[],
                    is_track_editor_draft_modified: false,
                },
            );
        });
        output.textures_delta.clear();
    }
    assert!(DragAndDrop::payload::<DraggedTracks>(&ctx).is_none());
    rx.try_iter().collect()
}

/// Below all entries.
const BOTTOM_OF_PANEL: egui::Pos2 = egui::pos2(100.0, 590.0);

fn dropped_edits(messages: &[Message]) -> Vec<&EntriesEdit> {
    messages
        .iter()
        .filter_map(|msg| match msg {
            Message::Action(Action::Playlist(PlaylistAction::EditEntries(edit))) => Some(edit),
            _ => None,
        })
        .collect()
}

#[test]
fn tracks_dropped_below_the_entries_are_inserted_at_the_end() {
    let track_uids = [new_track_uid(), new_track_uid()];
    for entries_len in [0, 3] {
        let editor = editor_with_selected(new_playlist("Playlist".to_owned()), entries_len);
        let messages = drop_tracks_on_panel(&editor, &track_uids, BOTTOM_OF_PANEL);
        assert_eq!(
            vec![&EntriesEdit::Insert {
                before: entries_len,
                track_uids: track_uids.to_vec()
            }],
            dropped_edits(&messages)
        );
    }
}

#[test]
fn tracks_are_not_dropped_into_locked_playlists() {
    let mut playlist = new_playlist("Playlist".to_owned());
    playlist.flags.set(Flags::LOCKED, true);
    let editor = editor_with_selected(playlist, 3);
    let messages = drop_tracks_on_panel(&editor, &[new_track_uid()], BOTTOM_OF_PANEL);
    assert_eq!(Vec::<&EntriesEdit>::new(), dropped_edits(&messages));
}

#[test]
fn unsaved_changes_are_reported_as_pending_edit() {
    let mut editor = editor_with_selected(new_playlist("Playlist".to_owned()), 0);
    let mut draft = PlaylistDraft::default();
    assert!(matches!(
        draft.sync_pending_edit(Some(&editor)),
        PlaylistDraftEdit::Unmodified
    ));
    draft.notes = "Notes".to_owned();
    assert!(matches!(
        draft.sync_pending_edit(Some(&editor)),
        PlaylistDraftEdit::Savable(PlaylistAction::Update { notes, .. }) if notes == "Notes"
    ));
    draft.title.clear();
    assert!(matches!(
        draft.sync_pending_edit(Some(&editor)),
        PlaylistDraftEdit::NotSavable
    ));
    draft.title = "Playlist".to_owned();
    editor.set_collection_busy(true);
    assert!(matches!(
        draft.sync_pending_edit(Some(&editor)),
        PlaylistDraftEdit::NotSavable
    ));
    // The panel has been closed.
    assert!(matches!(
        draft.sync_pending_edit(None),
        PlaylistDraftEdit::Unmodified
    ));
}

/// Click everywhere in the upper part of the panel and return all actions
/// that would discard the draft.
fn click_discarding_actions(is_modified: bool) -> Vec<&'static str> {
    let ctx = Context::default();
    let (tx, rx) = std::sync::mpsc::channel();
    let msg_tx = MessageSender::new(ctx.clone(), tx);
    let selected = new_loaded_playlist(new_playlist("Playlist".to_owned()), 0);
    let other = new_loaded_playlist(new_playlist("Other".to_owned()), 0);
    let mut editor = PlaylistEditor::new();
    let request_id =
        editor.start_request(&Operation::Reload, Some(selected.entity.hdr.uid.clone()));
    let mut outcome = outcome(request_id, Some(selected));
    outcome
        .snapshot
        .as_mut()
        .unwrap()
        .playlists
        .push(summary_of(&other));
    assert!(editor.finish_request(outcome));

    let mut discarding = Vec::new();
    for y in (6..120).step_by(6) {
        for x in [20.0, 100.0, 384.0, 392.0] {
            let mut draft = PlaylistDraft::default();
            drop(draft.sync_pending_edit(Some(&editor)));
            draft.new_title = "New".to_owned();
            if is_modified {
                draft.notes = "Notes".to_owned();
            }
            #[expect(clippy::cast_precision_loss)]
            let pos = egui::pos2(x, y as f32);
            for events in std::iter::once(vec![]).chain(crate::test_util::click_events(pos)) {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    render_playlist_panel(
                        ui,
                        &msg_tx,
                        &editor,
                        &mut draft,
                        PlaylistTrackContext {
                            track_uids: &[],
                            is_track_editor_draft_modified: false,
                        },
                    );
                });
                output.textures_delta.clear();
            }
            discarding.extend(rx.try_iter().filter_map(|msg| match msg {
                Message::Action(Action::Playlist(PlaylistAction::Select(_))) => Some("select"),
                Message::Action(Action::Playlist(PlaylistAction::Create { .. })) => Some("create"),
                Message::Action(Action::Playlist(PlaylistAction::Close)) => Some("close"),
                _ => None,
            }));
        }
    }
    discarding.sort_unstable();
    discarding.dedup();
    discarding
}

#[test]
fn unsaved_changes_could_not_be_discarded_unintentionally() {
    assert_eq!(
        vec!["close", "create", "select"],
        click_discarding_actions(false)
    );
    assert_eq!(Vec::<&str>::new(), click_discarding_actions(true));
}

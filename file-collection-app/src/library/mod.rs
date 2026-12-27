// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

use anyhow::anyhow;
use aoide::{
    CollectionUid,
    desktop_app::{
        ActionEffect, Environment,
        collection::{State as CollectionState, SynchronizingVfsState, SynchronizingVfsTask},
    },
    media::content::ContentPath,
    util::fs::DirPath,
};
use discro::{Ref, Subscriber};
use tokio::task::AbortHandle;

use crate::NoReceiverForEvent;

mod batch_task;
pub use batch_task::{BatchTaskId, BatchTaskKind};

pub mod collection;
pub mod export_unsynchronized_tracks;
pub mod playlist;
pub mod revert_unsynchronized_tracks;
pub mod settings;
pub mod track_edit;
pub mod track_search;
pub mod ui;
pub mod update_tracks;

#[derive(Debug)]
pub enum Event {
    Settings(settings::Event),
    Collection(collection::Event),
    TrackSearch(track_search::Event),
    TrackEdit(Box<track_edit::Event>),
    MusicDirSyncProgress(
        Option<aoide::backend_embedded::batch::synchronize_collection_vfs::Progress>,
    ),
    MusicDirSyncFinished(Box<aoide::desktop_app::collection::SynchronizingVfsFinishedState>),
    ExportUnsynchronizedTracksProgress {
        task_id: BatchTaskId,
        progress: export_unsynchronized_tracks::Progress,
    },
    ExportUnsynchronizedTracksFinished {
        task_id: BatchTaskId,
        result: Box<anyhow::Result<export_unsynchronized_tracks::Outcome>>,
    },
    RevertUnsynchronizedTracksProgress {
        task_id: BatchTaskId,
        progress: revert_unsynchronized_tracks::Progress,
    },
    RevertUnsynchronizedTracksFinished {
        task_id: BatchTaskId,
        result: Box<anyhow::Result<revert_unsynchronized_tracks::Outcome>>,
    },
    UnsynchronizedTracksCounted {
        request_id: u64,
        result: anyhow::Result<usize>,
    },
    /// The labels of all plain tags with the number of tracks.
    TagLabelsCounted {
        request_id: u64,
        result: anyhow::Result<Vec<(String, usize)>>,
    },
    /// An operation on playlists has finished and the playlists have been reloaded.
    PlaylistTaskFinished(Box<playlist::Outcome>),
    UpdateTracksProgress {
        task_id: BatchTaskId,
        progress: update_tracks::Progress,
    },
    UpdateTracksFinished {
        task_id: BatchTaskId,
        result: Box<anyhow::Result<update_tracks::Outcome>>,
    },
    MusicDirListResult {
        collection_uid: CollectionUid,
        params: aoide::api::media::tracker::count_sources_in_directories::Params,
        result: anyhow::Result<Vec<(ContentPath<'static>, usize)>>,
    },
}

impl From<settings::Event> for Event {
    fn from(event: settings::Event) -> Self {
        Self::Settings(event)
    }
}

impl From<collection::Event> for Event {
    fn from(event: collection::Event) -> Self {
        Self::Collection(event)
    }
}

impl From<track_edit::Event> for Event {
    fn from(event: track_edit::Event) -> Self {
        Self::TrackEdit(Box::new(event))
    }
}

impl From<track_search::Event> for Event {
    fn from(event: track_search::Event) -> Self {
        Self::TrackSearch(event)
    }
}

/// Event emitter.
///
/// No locks must be held when calling `emit_event()`!
pub trait EventEmitter: Send + Sync + 'static {
    fn emit_event(&self, event: Event) -> Result<(), NoReceiverForEvent>;
}

/// Stateful library frontend.
///
/// Manages the application state that should not depend on any
/// particular UI technology.
#[expect(missing_debug_implementations)]
pub struct SharedState {
    pub settings: Arc<settings::SharedState>,
    pub collection: Arc<collection::SharedState>,
    pub track_search: Arc<track_search::SharedState>,
}

impl SharedState {
    #[must_use]
    fn new(initial_settings: settings::State) -> Self {
        let settings = Arc::new(settings::SharedState::new(initial_settings));
        let collection = Arc::new(collection::SharedState::default());
        let track_search = Arc::new(track_search::SharedState::new(track_search::State::new(
            track_search::default_params(),
        )));
        Self {
            settings,
            collection,
            track_search,
        }
    }
}

/// Stateful library frontend.
///
/// Manages the application state that should not depend on any
/// particular UI technology.
#[derive(Debug, Default)]
pub enum State {
    #[default]
    Idle,
    SynchronizingMusicDir {
        task: SynchronizingVfsTask,
    },
    BatchTask {
        id: BatchTaskId,
        kind: BatchTaskKind,
        abort_flag: Arc<AtomicBool>,
    },
}

#[expect(missing_debug_implementations)]
pub struct CurrentState<'a> {
    pub settings: Ref<'a, settings::State>,
    pub collection: Ref<'a, collection::State>,
    pub track_search: Ref<'a, track_search::State>,
    pub library: &'a State,
}

impl CurrentState<'_> {
    #[must_use]
    pub fn could_reset_music_dir(&self) -> bool {
        self.settings.music_dir().is_some()
    }

    #[must_use]
    pub fn could_synchronize_music_dir_task(&self) -> bool {
        self.collection.is_ready() && matches!(self.library, State::Idle)
    }

    #[must_use]
    pub fn could_abort_synchronize_music_dir_task(&self) -> bool {
        matches!(
            *self.collection,
            CollectionState::SynchronizingVfs {
                state: SynchronizingVfsState::Pending { .. },
                ..
            }
        )
    }

    #[must_use]
    pub fn could_view_music_dir_list(&self) -> bool {
        self.collection.is_ready() && !self.could_abort_synchronize_music_dir_task()
    }

    #[must_use]
    pub fn could_export_unsynchronized_tracks(&self) -> bool {
        self.collection.is_ready() && matches!(self.library, State::Idle)
    }

    #[must_use]
    pub const fn could_abort_export_unsynchronized_tracks(&self) -> bool {
        matches!(
            self.library,
            State::BatchTask {
                kind: BatchTaskKind::ExportUnsynchronizedTracks,
                ..
            }
        )
    }

    #[must_use]
    pub const fn could_abort_revert_unsynchronized_tracks(&self) -> bool {
        matches!(
            self.library,
            State::BatchTask {
                kind: BatchTaskKind::RevertUnsynchronizedTracks,
                ..
            }
        )
    }

    #[must_use]
    pub const fn is_updating_tracks(&self) -> bool {
        matches!(
            self.library,
            State::BatchTask {
                kind: BatchTaskKind::UpdateTracks,
                ..
            }
        )
    }

    #[must_use]
    pub fn could_search_tracks(&self) -> bool {
        self.collection.is_ready() && self.track_search.pending_since().is_none()
    }

    #[must_use]
    pub fn could_fetch_more_track_search_results(&self) -> bool {
        self.track_search.can_fetch_more().unwrap_or(false)
    }
}

/// The library.
///
/// The runtime environment of the embedded backend and various stateful
/// components.
#[expect(missing_debug_implementations)]
pub struct Library {
    env: Arc<Environment>,
    shared_state: SharedState,
    state: State,
    last_batch_task_id: BatchTaskId,
}

impl Library {
    #[must_use]
    pub fn new(env: Environment, initial_settings: settings::State) -> Self {
        Self {
            env: Arc::new(env),
            shared_state: SharedState::new(initial_settings),
            state: Default::default(),
            last_batch_task_id: Default::default(),
        }
    }

    #[must_use]
    pub const fn env(&self) -> &Arc<Environment> {
        &self.env
    }

    #[must_use]
    pub const fn state(&self) -> &State {
        &self.state
    }

    #[must_use]
    pub fn read_current_state(&self) -> CurrentState<'_> {
        let Self {
            env: _,
            shared_state,
            state: library,
            last_batch_task_id: _,
        } = self;
        let SharedState {
            settings,
            collection,
            track_search,
        } = shared_state;
        let settings = settings.read();
        let collection = collection.read();
        let track_search = track_search.read();
        CurrentState {
            settings,
            collection,
            track_search,
            library,
        }
    }

    #[must_use]
    pub fn read_settings_state(&self) -> settings::StateRef<'_> {
        self.shared_state.settings.read()
    }

    #[must_use]
    pub fn read_collection_state(&self) -> collection::StateRef<'_> {
        self.shared_state.collection.read()
    }

    #[must_use]
    pub fn subscribe_collection_state_changed(&self) -> collection::StateSubscriber {
        self.shared_state.collection.subscribe_changed()
    }

    #[must_use]
    pub fn subscribe_track_search_state_changed(&self) -> track_search::StateSubscriber {
        self.shared_state.track_search.subscribe_changed()
    }

    pub fn on_track_search_state_changed<'a>(
        &'a self,
        memo_state: &'a mut track_search::MemoState,
    ) -> Option<(&'a track_search::Memo, track_search::MemoDiff)> {
        memo_state.try_start_pending(&self.shared_state.track_search)
    }

    fn reset_idle(&mut self) -> ActionEffect {
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => ActionEffect::Unchanged,
            State::SynchronizingMusicDir { task } => {
                // Abort pending task.
                task.abort();
                ActionEffect::Changed
            }
            State::BatchTask {
                id: _,
                kind: _,
                abort_flag,
            } => {
                // Abort pending task. The task continues to run until noticing
                // the flag and its subsequent events must be ignored.
                abort_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                ActionEffect::Changed
            }
        }
    }

    pub fn update_music_dir(&mut self, music_dir: Option<&DirPath<'_>>) -> ActionEffect {
        let mut effect = self.shared_state.settings.update_music_dir(music_dir);
        if !matches!(effect, ActionEffect::Unchanged) {
            effect += self.reset_idle();
        }
        effect
    }

    pub fn reset_music_dir(&mut self) -> ActionEffect {
        self.update_music_dir(None)
    }

    pub fn sync_music_dir<E>(
        &mut self,
        rt: &tokio::runtime::Handle,
        event_emitter: &E,
    ) -> (ActionEffect, anyhow::Result<()>)
    where
        E: EventEmitter + Clone + 'static,
    {
        if !matches!(self.state, State::Idle) {
            let rejected = anyhow!("already/still pending");
            return (ActionEffect::Unchanged, Err(rejected));
        }
        let (mut effect, result) = self
            .shared_state
            .collection
            .spawn_synchronizing_vfs_task(rt, &self.env);
        let sync_music_dir_task = match result {
            Ok(task) => task,
            Err(err) => {
                return (effect, Err(err));
            }
        };

        let _monitor_progress = rt.spawn({
            let event_emitter = event_emitter.clone();
            let mut subscriber = sync_music_dir_task.progress().subscribe_changed();
            async move {
                log::debug!("Start sync_music_dir progress");
                // Emit the first event immediately.
                loop {
                    let progress = subscriber.read_ack().clone();
                    drop(event_emitter.emit_event(Event::MusicDirSyncProgress(progress)));

                    log::debug!("Suspend sync_music_dir progress");
                    if subscriber.changed().await.is_err() {
                        log::debug!("Finish sync_music_dir progress after publisher(s) dropped");
                        break;
                    }
                    log::debug!("Resume sync_music_dir progress");
                }
            }
        });

        let _emit_finished_state = rt.spawn({
            let rt = rt.clone();
            let env = Arc::clone(&self.env);
            let collection = Arc::clone(&self.shared_state.collection);
            let event_emitter = event_emitter.clone();
            async move {
                let (finish_effect, finish_result) =
                    collection.finish_synchronizing_vfs_task(&rt, &env).await;
                match finish_result {
                    Ok(finished_state) => {
                        debug_assert!(!matches!(finish_effect, ActionEffect::Unchanged));
                        log::debug!(
                            "Finished synchronization of music directory: {finished_state:?}"
                        );
                        drop(
                            event_emitter
                                .emit_event(Event::MusicDirSyncFinished(Box::new(finished_state))),
                        );
                    }
                    Err(err) => {
                        log::warn!("Failed to finish synchronization of music directory: {err:#}");
                    }
                }
            }
        });

        self.state = State::SynchronizingMusicDir {
            task: sync_music_dir_task,
        };
        effect += ActionEffect::Changed;

        (effect, Ok(()))
    }

    pub fn sync_music_dir_abort(&mut self) -> ActionEffect {
        let State::SynchronizingMusicDir { task } = &self.state else {
            log::info!("Not synchronizing music directory");
            return ActionEffect::Unchanged;
        };
        log::info!("Aborting synchronize music directory task");
        task.abort();
        ActionEffect::Changed
    }

    pub(crate) fn sync_music_dir_finished(&mut self) -> ActionEffect {
        debug_assert!(!matches!(
            *self.shared_state.collection.read(),
            CollectionState::SynchronizingVfs { .. }
        ));
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => ActionEffect::Unchanged,
            State::SynchronizingMusicDir { task } => {
                debug_assert!(task.is_finished());
                ActionEffect::Changed
            }
            state @ State::BatchTask { .. } => {
                // Restore the unexpected state.
                self.state = state;
                ActionEffect::Unchanged
            }
        }
    }

    /// Spawn a one-shot task for the current collection.
    ///
    /// Emits the resulting event when finished.
    ///
    /// Returns [`ActionEffect::Unchanged`] without a collection.
    fn spawn_collection_task<E, F, T>(
        &self,
        rt: &tokio::runtime::Handle,
        event_emitter: &E,
        new_task: F,
    ) -> ActionEffect
    where
        E: EventEmitter + Clone + 'static,
        F: FnOnce(Arc<Environment>, CollectionUid) -> T,
        T: Future<Output = Event> + Send + 'static,
    {
        let Some(collection_uid) = self.shared_state.collection.read().entity_uid().cloned() else {
            log::info!("No collection");
            return ActionEffect::Unchanged;
        };
        let task = new_task(Arc::clone(self.env()), collection_uid);
        let event_emitter = event_emitter.clone();
        rt.spawn(async move {
            let event = task.await;
            drop(event_emitter.emit_event(event));
        });
        ActionEffect::MaybeChanged
    }

    pub fn view_music_dir_list<E>(
        &self,
        rt: &tokio::runtime::Handle,
        event_emitter: &E,
        params: aoide::api::media::tracker::count_sources_in_directories::Params,
    ) -> ActionEffect
    where
        E: EventEmitter + Clone + 'static,
    {
        self.spawn_collection_task(rt, event_emitter, |env, collection_uid| async move {
            let result = aoide::backend_embedded::media::tracker::count_sources_in_directories(
                env.db_gatekeeper(),
                collection_uid.clone(),
                params.clone(),
            )
            .await
            .map_err(Into::into);
            Event::MusicDirListResult {
                collection_uid,
                params,
                result,
            }
        })
    }

    /// Count the tracks of the current collection per plain tag label.
    ///
    /// Emits [`Event::TagLabelsCounted`] when finished.
    ///
    /// Returns [`ActionEffect::Unchanged`] without a collection.
    pub fn count_tag_labels<E>(
        &self,
        rt: &tokio::runtime::Handle,
        event_emitter: &E,
        request_id: u64,
    ) -> ActionEffect
    where
        E: EventEmitter + Clone + 'static,
    {
        self.spawn_collection_task(rt, event_emitter, |env, collection_uid| async move {
            let result = aoide::backend_embedded::track::count_tag_labels(
                env.db_gatekeeper(),
                collection_uid,
                None,
            )
            .await
            .map(|label_counts| {
                label_counts
                    .into_iter()
                    .map(|(label, count)| (label.as_str().to_owned(), count))
                    .collect()
            })
            .map_err(Into::into);
            Event::TagLabelsCounted { request_id, result }
        })
    }

    /// Execute an operation on playlists and reload them afterwards.
    ///
    /// Emits [`Event::PlaylistTaskFinished`] when finished.
    ///
    /// Returns [`ActionEffect::Unchanged`] without a collection.
    pub fn spawn_playlist_task<E>(
        &self,
        rt: &tokio::runtime::Handle,
        event_emitter: &E,
        request_id: u64,
        operation: playlist::Operation,
        selected_uid: Option<aoide::playlist::EntityUid>,
    ) -> ActionEffect
    where
        E: EventEmitter + Clone + 'static,
    {
        let collection = Arc::clone(&self.shared_state.collection);
        self.spawn_collection_task(rt, event_emitter, |env, collection_uid| async move {
            let outcome =
                playlist::run_task(&env, request_id, collection_uid, operation, selected_uid).await;
            if let Ok(snapshot) = &outcome.snapshot {
                let _ = collection.update_playlist_count(
                    &outcome.collection_uid,
                    snapshot.playlists.len() as u64,
                );
            }
            Event::PlaylistTaskFinished(Box::new(outcome))
        })
    }

    pub fn refresh_collection_from_db(
        &self,
        rt: &tokio::runtime::Handle,
    ) -> (ActionEffect, Option<AbortHandle>) {
        self.shared_state
            .collection
            .spawn_loading_from_database_task(rt, &self.env)
    }

    pub fn search_tracks(&self, input: &str) -> ActionEffect {
        let filter = track_search::parse_filter_from_input(input);
        let params = aoide::api::track::search::Params {
            filter,
            ..track_search::default_params()
        };
        self.search_tracks_with_params(params)
    }

    pub fn search_tracks_with_params(
        &self,
        mut params: aoide::api::track::search::Params,
    ) -> ActionEffect {
        log::debug!("Updating track search params: {params:?}");
        // Argument is consumed when updating succeeds.
        self.shared_state.track_search.update_params(&mut params)
    }

    /// Discard the fetched track search results.
    ///
    /// The results are fetched again in the background.
    pub fn reset_track_search_fetched(&self) -> ActionEffect {
        self.shared_state.track_search.reset_fetched()
    }

    pub fn fetch_more_track_search_results(&self, rt: &tokio::runtime::Handle) -> ActionEffect {
        self.shared_state.track_search.spawn_fetching_more_task(
            rt,
            &self.env,
            Some(track_search::DEFAULT_PREFETCH_LIMIT),
        )
    }

    /// Spawn reactive background tasks
    pub fn spawn_background_tasks(&self, rt: &tokio::runtime::Handle, settings_dir: PathBuf) {
        rt.spawn(settings::tasklet::on_state_changed_save_to_file(
            &self.shared_state.settings.observe(),
            settings_dir,
            |err| {
                log::error!("Failed to save settings to file: {err}");
            },
        ));
        rt.spawn(collection::tasklet::on_settings_state_changed(
            rt.clone(),
            Arc::downgrade(&self.env),
            Arc::downgrade(&self.shared_state.collection),
            &self.shared_state.settings,
            collection::RESTORE_ENTITY_STRATEGY,
            collection::NESTED_MUSIC_DIRS_STRATEGY,
        ));
        rt.spawn(track_search::tasklet::on_collection_state_changed(
            &self.shared_state.collection,
            Arc::downgrade(&self.shared_state.track_search),
        ));
        rt.spawn(track_search::tasklet::on_should_prefetch(
            rt.clone(),
            Arc::downgrade(&self.env),
            &self.shared_state.track_search,
            Some(track_search::DEFAULT_PREFETCH_LIMIT),
        ));
    }

    pub fn spawn_event_tasks<E>(&self, rt: &tokio::runtime::Handle, event_emitter: &E)
    where
        E: EventEmitter + Clone + 'static,
    {
        rt.spawn(watch_state(
            "settings",
            self.shared_state.settings.subscribe_changed(),
            event_emitter.clone(),
            || settings::Event::StateChanged.into(),
        ));
        rt.spawn(watch_state(
            "collection",
            self.shared_state.collection.subscribe_changed(),
            event_emitter.clone(),
            || collection::Event::StateChanged.into(),
        ));
        rt.spawn(watch_state(
            "track search",
            self.shared_state.track_search.subscribe_changed(),
            event_emitter.clone(),
            || track_search::Event::StateChanged.into(),
        ));
    }
}

/// Emit an event for each change of a shared state.
///
/// The first event is always emitted immediately. Finishes after the
/// publisher of the state has been dropped.
///
/// The `name` of the state is only used for logging.
async fn watch_state<S, E>(
    name: &'static str,
    mut subscriber: Subscriber<S>,
    event_emitter: E,
    new_event: fn() -> Event,
) where
    E: EventEmitter,
{
    log::debug!("Start watching {name} state");
    loop {
        // The state must not be locked while emitting the event.
        drop(subscriber.read_ack());
        drop(event_emitter.emit_event(new_event()));

        log::debug!("Suspend watching {name} state");
        if subscriber.changed().await.is_err() {
            log::debug!("Finish watching {name} state after publisher has been dropped");
            break;
        }
        log::debug!("Resume watching {name} state");
    }
}

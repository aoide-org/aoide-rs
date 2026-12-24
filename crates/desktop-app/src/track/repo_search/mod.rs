// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{collections::HashSet, hash::Hash, num::NonZeroUsize, sync::Arc, time::Instant};

use discro::Publisher;
use highway::{HighwayHash as _, HighwayHasher, Key};
use tokio::task::AbortHandle;

use aoide_backend_embedded::track::search;
use aoide_core::{
    CollectionUid, TrackUid,
    track::{Entity, EntityHeader},
};
use aoide_core_api::{Pagination, track::search::Params};

use crate::{ActionEffect, Environment, JoinedTask, modify_shared_state_action_effect};

pub mod tasklet;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Context {
    pub collection_uid: Option<CollectionUid>,
    pub params: Params,
}

#[derive(Debug, Clone)]
pub struct FetchedEntity {
    pub offset_hash: u64,
    pub entity: Entity,
}

const HIGHWAY_HASH_KEY: Key = Key([0, 0, 0, 0]);

const INITIAL_OFFSET_HASH_SEED: u64 = 0;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FetchedEntitiesMemo {
    offset: usize,
    offset_hash: u64,
}

impl FetchedEntitiesMemo {
    #[must_use]
    const fn empty() -> Self {
        Self {
            offset: 0,
            offset_hash: INITIAL_OFFSET_HASH_SEED,
        }
    }

    #[must_use]
    fn next(&self, entity_header: &EntityHeader) -> Self {
        let offset = self.offset + 1;
        let offset_hash = {
            let mut hasher = HighwayHasher::new(HIGHWAY_HASH_KEY);
            self.hash(&mut hasher);
            entity_header.hash(&mut hasher);
            hasher.finalize64()
        };
        Self {
            offset,
            offset_hash,
        }
    }

    #[must_use]
    fn from_slice(fetched_entities: &[FetchedEntity]) -> Self {
        fetched_entities
            .last()
            .map_or_else(Self::empty, |last| Self {
                offset: fetched_entities.len(),
                offset_hash: last.offset_hash,
            })
    }

    #[must_use]
    pub const fn offset(&self) -> usize {
        self.offset
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FetchStateMemo {
    #[default]
    Initial,
    Pending {
        since: Instant,
    },
    Ready,
    Failed,
}

impl FetchStateMemo {
    /// Check whether the state is pending.
    #[must_use]
    const fn pending_since(&self) -> Option<Instant> {
        match self {
            Self::Initial | Self::Ready { .. } | Self::Failed { .. } => None,
            Self::Pending { since, .. } => Some(*since),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct FetchMemo {
    pub state: FetchStateMemo,
    pub fetched_entities: Option<FetchedEntitiesMemo>,
}

/// The position in the search results for fetching more of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct FetchCursor {
    /// The number of search results that have been covered so far.
    ///
    /// Might differ from the number of fetched entities after entities
    /// have been modified.
    offset: usize,

    /// Entities have been modified in the meantime.
    ///
    /// Modified entities might not match the filter anymore or appear at
    /// a different position. The offset of all other entities is unreliable.
    is_outdated: bool,
}

impl FetchCursor {
    /// The range of search results to fetch next.
    ///
    /// Starts from the beginning if the offset is unreliable. Entities
    /// that have already been fetched need to be skipped.
    #[must_use]
    fn next_range(self, limit: Option<NonZeroUsize>) -> FetchRange {
        let Self {
            offset,
            is_outdated,
        } = self;
        if is_outdated {
            FetchRange {
                offset: 0,
                limit: limit.map(|limit| limit.saturating_add(offset)),
            }
        } else {
            FetchRange { offset, limit }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FetchRange {
    offset: usize,
    limit: Option<NonZeroUsize>,
}

#[derive(Debug, Default)]
enum FetchState {
    #[default]
    Initial,
    Pending {
        fetched_entities_before: Option<Vec<FetchedEntity>>,
        since: Instant,
        task: AbortHandle,
    },
    Ready {
        fetched_entities: Vec<FetchedEntity>,
        can_fetch_more: bool,
    },
    Failed {
        fetched_entities_before: Option<Vec<FetchedEntity>>,
        error: anyhow::Error,
    },
}

impl FetchState {
    #[must_use]
    const fn fetch_state_memo(&self) -> FetchStateMemo {
        match self {
            Self::Initial => FetchStateMemo::Initial,
            Self::Ready { .. } => FetchStateMemo::Ready,
            Self::Failed { .. } => FetchStateMemo::Failed,
            Self::Pending { since, .. } => FetchStateMemo::Pending { since: *since },
        }
    }

    #[must_use]
    const fn pending_since(&self) -> Option<Instant> {
        self.fetch_state_memo().pending_since()
    }

    #[must_use]
    const fn is_pending(&self) -> bool {
        self.pending_since().is_some()
    }

    fn abort_pending_task(&self) -> ActionEffect {
        match self {
            Self::Initial | Self::Ready { .. } | Self::Failed { .. } => ActionEffect::Unchanged,
            Self::Pending { task, .. } => {
                task.abort();
                ActionEffect::MaybeChanged
            }
        }
    }

    #[must_use]
    fn fetched_entities(&self) -> Option<&[FetchedEntity]> {
        match self {
            Self::Initial => None,
            Self::Ready {
                fetched_entities, ..
            } => Some(fetched_entities),
            Self::Pending {
                fetched_entities_before,
                ..
            }
            | Self::Failed {
                fetched_entities_before,
                ..
            } => fetched_entities_before.as_deref(),
        }
    }

    #[must_use]
    fn fetched_entities_mut(&mut self) -> Option<&mut [FetchedEntity]> {
        match self {
            Self::Initial => None,
            Self::Ready {
                fetched_entities, ..
            } => Some(fetched_entities),
            Self::Pending {
                fetched_entities_before,
                ..
            }
            | Self::Failed {
                fetched_entities_before,
                ..
            } => fetched_entities_before.as_deref_mut(),
        }
    }

    fn replace_fetched_entity(&mut self, mut entity: Entity) -> ActionEffect {
        let Some(fetched_entity) = self.fetched_entities_mut().and_then(|fetched_entities| {
            fetched_entities
                .iter_mut()
                .find(|fetched_entity| fetched_entity.entity.hdr.uid == entity.hdr.uid)
        }) else {
            log::debug!("Fetched entity {uid} not found", uid = entity.hdr.uid);
            return ActionEffect::Unchanged;
        };
        if fetched_entity.entity.hdr.rev >= entity.hdr.rev {
            log::debug!(
                "Not replacing fetched entity {old_hdr:?} with {new_hdr:?}",
                old_hdr = fetched_entity.entity.hdr,
                new_hdr = entity.hdr
            );
            return ActionEffect::Unchanged;
        }
        if entity.body.content_url.is_none() {
            // The content path and therefore the resolved URL is not supposed to change.
            debug_assert_eq!(
                fetched_entity
                    .entity
                    .body
                    .track
                    .media_source
                    .content
                    .link
                    .path,
                entity.body.track.media_source.content.link.path
            );
            entity
                .body
                .content_url
                .clone_from(&fetched_entity.entity.body.content_url);
        }
        // The offset hash is preserved intentionally! Otherwise all subsequent offset
        // hashes would need to be recalculated and the memo would change, forcing
        // consumers to replace all fetched entities instead of only a single one.
        fetched_entity.entity = entity;
        ActionEffect::Changed
    }

    #[must_use]
    fn memo(&self) -> FetchMemo {
        let state = self.fetch_state_memo();
        let fetched_entities = self.fetched_entities().map(FetchedEntitiesMemo::from_slice);
        FetchMemo {
            state,
            fetched_entities,
        }
    }

    #[must_use]
    const fn should_prefetch(&self) -> bool {
        matches!(self, Self::Initial)
    }

    #[must_use]
    const fn can_fetch_more(&self) -> Option<bool> {
        match self {
            Self::Initial => Some(true), // always, i.e. try at least once
            Self::Pending { .. } | Self::Failed { .. } => None, // undefined
            Self::Ready { can_fetch_more, .. } => Some(*can_fetch_more), // maybe
        }
    }

    #[must_use]
    const fn last_error(&self) -> Option<&anyhow::Error> {
        match self {
            Self::Initial | Self::Pending { .. } | Self::Ready { .. } => None,
            Self::Failed { error, .. } => Some(error),
        }
    }

    fn reset(&mut self) -> ActionEffect {
        if matches!(self, Self::Initial) {
            // No effect
            return ActionEffect::Unchanged;
        }
        *self = Default::default();
        debug_assert!(matches!(self, Self::Initial));
        ActionEffect::Changed
    }

    /// Append the newly fetched entities.
    ///
    /// Entities that have already been fetched before are skipped.
    fn fetching_more_succeeded(&mut self, mut fetched_entities: Vec<Entity>, can_fetch_more: bool) {
        let Self::Pending {
            fetched_entities_before,
            since: _,
            task,
        } = self
        else {
            unreachable!();
        };
        debug_assert!(task.is_finished());
        let mut fetched_entities_before =
            std::mem::take(fetched_entities_before).unwrap_or_default();
        {
            let fetched_uids_before: HashSet<&TrackUid> = fetched_entities_before
                .iter()
                .map(|fetched_entity| &fetched_entity.entity.hdr.uid)
                .collect();
            fetched_entities.retain(|entity| !fetched_uids_before.contains(&entity.hdr.uid));
        }
        let num_fetched_entities = fetched_entities.len();
        log::debug!("Fetching more succeeded with {num_fetched_entities} newly fetched entities");
        fetched_entities_before.reserve(num_fetched_entities);
        {
            let mut last_memo = FetchedEntitiesMemo::from_slice(&fetched_entities_before);
            fetched_entities_before.extend(fetched_entities.into_iter().map(|entity| {
                last_memo = last_memo.next(&entity.hdr);
                FetchedEntity {
                    offset_hash: last_memo.offset_hash,
                    entity,
                }
            }));
        }

        let fetched_entities = fetched_entities_before;
        let num_cached_entities = fetched_entities.len();

        *self = Self::Ready {
            fetched_entities,
            can_fetch_more,
        };

        debug_assert!(num_fetched_entities <= num_cached_entities);
        if num_fetched_entities < num_cached_entities {
            log::debug!(
                "Caching {num_cached_entities_before} + {num_fetched_entities} fetched entities",
                num_cached_entities_before = num_cached_entities - num_fetched_entities
            );
        } else {
            log::debug!("Caching {num_fetched_entities} fetched entities");
        }
    }

    fn fetching_more_failed(&mut self, error: anyhow::Error) {
        log::warn!("Fetching more failed: {error}");
        let Self::Pending {
            fetched_entities_before,
            since: _,
            task,
        } = self
        else {
            unreachable!();
        };
        debug_assert!(task.is_finished());
        let fetched_entities_before = std::mem::take(fetched_entities_before);
        *self = Self::Failed {
            fetched_entities_before,
            error,
        };
    }

    fn fetching_more_cancelled(&mut self) {
        log::debug!("Fetching more cancelled");
        let Self::Pending {
            fetched_entities_before,
            since: _,
            task,
        } = self
        else {
            unreachable!();
        };
        debug_assert!(task.is_finished());
        let fetched_entities_before = std::mem::take(fetched_entities_before);
        if let Some(fetched_entities) = fetched_entities_before {
            *self = Self::Ready {
                fetched_entities,
                can_fetch_more: true,
            };
        } else {
            *self = Self::Initial;
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FetchedEntitiesDiff {
    /// Replace all fetched entities.
    ///
    /// This is the fallback and safe default.
    #[default]
    Replace,

    /// Append entities after more have been fetched.
    ///
    /// This is a common case that enables optimizations. It allows
    /// consumers to avoid rebuilding and re-rendering the entire
    /// list of fetched entities.
    Append,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoDiff {
    Unchanged,
    Changed {
        fetched_entities: FetchedEntitiesDiff,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Memo {
    pub default_params: Params,
    pub context: Context,
    pub fetch: FetchMemo,
}

impl Memo {
    pub fn apply_delta(&mut self, delta: MemoDelta) -> &mut Self {
        let Self {
            default_params,
            context,
            fetch,
        } = self;
        let MemoDelta {
            default_params: new_default_params,
            context: new_context,
            fetch: new_fetch,
        } = delta;
        if let Some(new_default_params) = new_default_params {
            *default_params = new_default_params;
        }
        if let Some(new_context) = new_context {
            *context = new_context;
        }
        if let Some(new_fetch) = new_fetch {
            *fetch = new_fetch;
        }
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemoDelta {
    pub default_params: Option<Params>,
    pub context: Option<Context>,
    pub fetch: Option<FetchMemo>,
}

#[derive(Debug, Default)]
pub struct State {
    default_params: Params,
    context: Context,
    fetch: FetchState,
    /// Only applicable after entities have been fetched.
    fetch_cursor: FetchCursor,
}

impl State {
    #[must_use]
    pub fn new(default_params: Params) -> Self {
        let context = Context {
            params: default_params.clone(),
            ..Default::default()
        };
        Self {
            default_params,
            context,
            fetch: Default::default(),
            fetch_cursor: Default::default(),
        }
    }

    #[must_use]
    pub const fn default_params(&self) -> &Params {
        &self.default_params
    }

    #[must_use]
    pub const fn context(&self) -> &Context {
        &self.context
    }

    #[must_use]
    pub const fn pending_since(&self) -> Option<Instant> {
        self.fetch.pending_since()
    }

    #[must_use]
    pub const fn is_pending(&self) -> bool {
        self.fetch.is_pending()
    }

    pub fn abort_pending_task(&self) -> ActionEffect {
        self.fetch.abort_pending_task()
    }

    #[must_use]
    pub const fn should_prefetch(&self) -> bool {
        self.context.collection_uid.is_some() && self.fetch.should_prefetch()
    }

    #[must_use]
    pub const fn can_fetch_more(&self) -> Option<bool> {
        if self.context.collection_uid.is_none() {
            // Not applicable
            return Some(false);
        }
        self.fetch.can_fetch_more()
    }

    /// The error of the last fetch operation.
    ///
    /// Only set if the last fetch operation failed, i.e. if the state tag is `Failed`.
    #[must_use]
    pub const fn last_fetch_error(&self) -> Option<&anyhow::Error> {
        self.fetch.last_error()
    }

    #[must_use]
    pub fn fetched_entities(&self) -> Option<&[FetchedEntity]> {
        self.fetch.fetched_entities()
    }

    #[must_use]
    pub fn fetched_entities_len(&self) -> Option<usize> {
        self.fetch.fetched_entities().map(<[_]>::len)
    }

    #[must_use]
    fn clone_memo(&self) -> Memo {
        let Self {
            default_params,
            context,
            fetch,
            fetch_cursor: _,
        } = self;
        Memo {
            default_params: default_params.clone(),
            context: context.clone(),
            fetch: fetch.memo(),
        }
    }

    #[must_use]
    #[expect(clippy::missing_panics_doc)] // Never panics
    pub fn update_memo_delta(&self, memo: &Memo) -> (MemoDelta, MemoDiff) {
        let Self {
            default_params,
            context,
            fetch,
            fetch_cursor: _,
        } = self;
        let Memo {
            default_params: memo_default_params,
            context: memo_context,
            fetch: memo_fetch,
        } = memo;
        let mut delta = MemoDelta::default();
        if memo_default_params != default_params {
            delta.default_params = Some(default_params.clone());
        }
        if memo_context != context {
            delta.context = Some(context.clone());
        }
        let fetch = fetch.memo();
        if delta != Default::default() {
            delta.fetch = Some(fetch);
            debug_assert_eq!(memo.clone().apply_delta(delta.clone()), &self.clone_memo());
            return (
                delta,
                MemoDiff::Changed {
                    fetched_entities: FetchedEntitiesDiff::Replace,
                },
            );
        }
        if *memo_fetch == fetch {
            debug_assert_eq!(memo.clone().apply_delta(delta.clone()), &self.clone_memo());
            return (delta, MemoDiff::Unchanged);
        }
        let mut fetched_entities_diff = FetchedEntitiesDiff::Replace;
        if let (Some(fetched_entities), Some(memo_fetched_entities)) =
            (&fetch.fetched_entities, &memo_fetch.fetched_entities)
        {
            let FetchedEntitiesMemo {
                offset,
                offset_hash: _,
            } = fetched_entities;
            let FetchedEntitiesMemo {
                offset: memo_offset,
                offset_hash: memo_offset_hash,
            } = memo_fetched_entities;
            if *memo_offset > 0
                && memo_offset <= offset
                && *memo_offset_hash
                    == self
                        .fetched_entities()
                        .unwrap()
                        .get(*memo_offset - 1)
                        .unwrap()
                        .offset_hash
            {
                // Optimize update by only appending the newly fetched entities.
                fetched_entities_diff = FetchedEntitiesDiff::Append;
            }
        }
        delta.fetch = Some(fetch);
        debug_assert_eq!(memo.clone().apply_delta(delta.clone()), &self.clone_memo());
        (
            delta,
            MemoDiff::Changed {
                fetched_entities: fetched_entities_diff,
            },
        )
    }

    #[must_use]
    pub fn update_memo(&self, memo: &mut Memo) -> MemoDiff {
        let (delta, diff) = self.update_memo_delta(memo);
        memo.apply_delta(delta);
        diff
    }

    fn reset(&mut self) -> ActionEffect {
        let Self {
            default_params: _,
            context,
            fetch,
            fetch_cursor: _,
        } = self;
        let reset_context = Default::default();
        let reset_fetch_effect = fetch.reset();
        if *context == reset_context && matches!(reset_fetch_effect, ActionEffect::Unchanged) {
            // No effect.
            log::debug!("State doesn't need to be reset");
            return ActionEffect::Unchanged;
        }
        self.context = reset_context;
        let reset_context_effect = ActionEffect::Changed;
        debug_assert!(!self.should_prefetch());
        log::debug!("State has been reset");
        reset_context_effect + reset_fetch_effect
    }

    /// Update the collection UID
    ///
    /// Consumed the argument when returning `true`.
    fn update_collection_uid(
        &mut self,
        collection_uid: &mut Option<CollectionUid>,
    ) -> ActionEffect {
        if collection_uid.as_ref() == self.context.collection_uid.as_ref() {
            // No effect.
            log::debug!("Collection UID unchanged: {collection_uid:?}");
            return ActionEffect::Unchanged;
        }
        self.context.collection_uid = collection_uid.take();
        log::debug!(
            "Collection UID updated: {uid:?}",
            uid = self.context.collection_uid
        );
        ActionEffect::Changed + self.fetch.reset()
    }

    /// Update the search parameters
    ///
    /// Consumed the argument when returning `true`.
    fn update_params(&mut self, params: &mut Params) -> ActionEffect {
        if params == &self.context.params {
            // No effect.
            log::debug!("Params unchanged: {params:?}");
            return ActionEffect::Unchanged;
        }
        self.context.params = std::mem::take(params);
        log::debug!("Params updated: {params:?}", params = self.context.params);
        ActionEffect::Changed + self.fetch.reset()
    }

    fn continue_after_fetching_more_task_joined(
        &mut self,
        joined: JoinedTask<FetchMoreResult>,
        continuation: FetchMoreTaskContinuation,
    ) -> ActionEffect {
        let Self {
            default_params,
            context,
            fetch:
                FetchState::Pending {
                    fetched_entities_before,
                    since: pending_since,
                    task,
                },
            fetch_cursor,
        } = self
        else {
            return ActionEffect::Unchanged;
        };

        let FetchMoreTaskContinuation {
            pending_since: continuation_pending_since,
            default_params: continuation_default_params,
            context: continuation_context,
            fetched_entities_before: continuation_fetched_entities_before_memo,
            range: FetchRange { offset, limit },
        } = continuation;
        if continuation_pending_since != *pending_since
            || continuation_default_params != *default_params
            || continuation_context != *context
            || continuation_fetched_entities_before_memo
                != fetched_entities_before
                    .as_deref()
                    .map(FetchedEntitiesMemo::from_slice)
        {
            // Outdated, i.e. the pending task is not the one that has been joined.
            return ActionEffect::Unchanged;
        }
        debug_assert!(task.is_finished());
        match joined {
            JoinedTask::Completed(Ok(fetched_entities)) => {
                fetch_cursor.offset = offset + fetched_entities.len();
                let is_limit_reached =
                    limit.is_some_and(|limit| limit.get() <= fetched_entities.len());
                // Entities might have been missed if others have been modified while pending.
                let can_fetch_more = is_limit_reached || fetch_cursor.is_outdated;
                self.fetch
                    .fetching_more_succeeded(fetched_entities, can_fetch_more);
            }
            JoinedTask::Completed(Err(err)) => {
                self.fetch.fetching_more_failed(err.into());
            }
            JoinedTask::Cancelled => {
                // Has been reset when spawning the task.
                fetch_cursor.is_outdated = true;
                self.fetch.fetching_more_cancelled();
            }
            JoinedTask::Panicked(err) => {
                self.fetch.fetching_more_failed(err);
            }
        }

        ActionEffect::MaybeChanged
    }

    fn reset_fetched(&mut self) -> ActionEffect {
        self.fetch.reset()
    }

    fn replace_fetched_entity(&mut self, entity: Entity) -> ActionEffect {
        let is_modified = !self.fetched_entities().is_some_and(|fetched_entities| {
            fetched_entities.iter().any(|fetched_entity| {
                fetched_entity.entity.hdr.uid == entity.hdr.uid
                    && fetched_entity.entity.hdr.rev >= entity.hdr.rev
            })
        });
        // Modified entities that have not been fetched yet are also affected.
        self.fetch_cursor.is_outdated |= is_modified;
        self.fetch.replace_fetched_entity(entity)
    }

    fn spawn_fetching_more_task(
        &mut self,
        this: &SharedState,
        rt: &tokio::runtime::Handle,
        env: &Arc<Environment>,
        fetch_limit: Option<NonZeroUsize>,
    ) -> ActionEffect {
        let Some(collection_uid) = &self.context.collection_uid else {
            debug_assert_ne!(self.can_fetch_more(), Some(true));
            return ActionEffect::Unchanged;
        };

        let fetched_entities_before = match &mut self.fetch {
            FetchState::Initial => None,
            FetchState::Pending { .. }
            | FetchState::Failed { .. }
            | FetchState::Ready {
                can_fetch_more: false,
                ..
            } => {
                debug_assert_ne!(self.can_fetch_more(), Some(true));
                return ActionEffect::Unchanged;
            }
            FetchState::Ready {
                can_fetch_more: true,
                fetched_entities,
                ..
            } => Some(std::mem::take(fetched_entities)),
        };

        debug_assert_eq!(self.can_fetch_more(), Some(true));
        let pending_since = Instant::now();

        if fetched_entities_before.is_none() {
            // Start from the beginning.
            self.fetch_cursor = Default::default();
        }
        let range = self.fetch_cursor.next_range(fetch_limit);
        // Modifications are detected again while the task is pending.
        self.fetch_cursor.is_outdated = false;

        let continuation = {
            let default_params = self.default_params.clone();
            let context = self.context.clone();
            let fetched_entities_before = fetched_entities_before
                .as_deref()
                .map(FetchedEntitiesMemo::from_slice);
            FetchMoreTaskContinuation {
                pending_since,
                default_params,
                context,
                fetched_entities_before,
                range,
            }
        };

        let worker_task = rt.spawn({
            let env = Arc::clone(env);
            let collection_uid = collection_uid.clone();
            let params = continuation.context.params.clone();
            let FetchRange { offset, limit } = range;
            let offset = (offset > 0).then(|| offset.try_into().expect("convertible"));
            let limit = limit.map(|limit| limit.get().try_into().expect("convertible"));
            let pagination = Pagination { limit, offset };
            async move { search(env.db_gatekeeper(), collection_uid, params, pagination).await }
        });
        let abort_worker_task = worker_task.abort_handle();
        let _supervisor_task = rt.spawn({
            let this = this.clone();
            async move {
                let joined = JoinedTask::join(worker_task).await;
                let _ = this.continue_after_fetching_more_task_joined(joined, continuation);
            }
        });

        self.fetch = FetchState::Pending {
            fetched_entities_before,
            since: pending_since,
            task: abort_worker_task,
        };

        ActionEffect::MaybeChanged
    }
}

#[derive(Debug)]
pub struct FetchMoreTaskContinuation {
    pending_since: Instant,
    default_params: Params,
    context: Context,
    fetched_entities_before: Option<FetchedEntitiesMemo>,
    range: FetchRange,
}

pub type FetchMoreResult = aoide_backend_embedded::Result<Vec<Entity>>;

pub type SharedStateObserver = discro::Observer<State>;
pub type SharedStateSubscriber = discro::Subscriber<State>;

/// Shared, mutable state.
#[derive(Debug, Clone, Default)]
pub struct SharedState(Publisher<State>);

impl SharedState {
    #[must_use]
    pub fn new(initial_state: State) -> Self {
        Self(Publisher::new(initial_state))
    }

    #[must_use]
    pub fn read(&self) -> SharedStateRef<'_> {
        self.0.read()
    }

    #[must_use]
    pub fn observe(&self) -> SharedStateObserver {
        self.0.observe()
    }

    #[must_use]
    pub fn subscribe_changed(&self) -> SharedStateSubscriber {
        self.0.subscribe_changed()
    }

    pub fn reset(&self) -> ActionEffect {
        modify_shared_state_action_effect(&self.0, State::reset)
    }

    pub fn update_collection_uid(
        &self,
        collection_uid: &mut Option<CollectionUid>,
    ) -> ActionEffect {
        modify_shared_state_action_effect(&self.0, |state| {
            state.update_collection_uid(collection_uid)
        })
    }

    pub fn update_params(&self, params: &mut Params) -> ActionEffect {
        modify_shared_state_action_effect(&self.0, |state| state.update_params(params))
    }

    pub fn spawn_fetching_more_task(
        &self,
        rt: &tokio::runtime::Handle,
        env: &Arc<Environment>,
        fetch_limit: Option<NonZeroUsize>,
    ) -> ActionEffect {
        modify_shared_state_action_effect(&self.0, |state| {
            state.spawn_fetching_more_task(self, rt, env, fetch_limit)
        })
    }

    fn continue_after_fetching_more_task_joined(
        &self,
        joined: JoinedTask<FetchMoreResult>,
        continuation: FetchMoreTaskContinuation,
    ) -> ActionEffect {
        modify_shared_state_action_effect(&self.0, |state| {
            state.continue_after_fetching_more_task_joined(joined, continuation)
        })
    }

    pub fn reset_fetched(&self) -> ActionEffect {
        modify_shared_state_action_effect(&self.0, State::reset_fetched)
    }

    /// Replace a single fetched entity with a newer revision.
    ///
    /// Intended for updating the fetched entities after modifying an
    /// entity, i.e. without re-fetching and without changing the order.
    ///
    /// Must also be invoked for modified entities that have not been
    /// fetched. Otherwise fetching more entities might skip some of them,
    /// because the modified entity could appear at a different position.
    ///
    /// The memo of the fetched entities is not affected, i.e. consumers
    /// that maintain a copy of the fetched entities must replace the
    /// modified entity explicitly.
    pub fn replace_fetched_entity(&self, entity: Entity) -> ActionEffect {
        modify_shared_state_action_effect(&self.0, |state| state.replace_fetched_entity(entity))
    }
}

pub type SharedStateRef<'a> = discro::Ref<'a, State>;

#[cfg(test)]
mod tests;

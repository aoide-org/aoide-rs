// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use discro::{Ref, Subscriber};

// Re-exports
pub use aoide::collection::*;
pub use aoide::desktop_app::collection::*;

pub(super) const RESTORE_ENTITY_STRATEGY: RestoreEntityStrategy =
    RestoreEntityStrategy::LoadOrCreateNew;

pub(super) const NESTED_MUSIC_DIRS_STRATEGY: NestedMusicDirectoriesStrategy =
    NestedMusicDirectoriesStrategy::Permit;

#[derive(Debug)]
pub enum Event {
    StateChanged,
}

pub type StateRef<'a> = Ref<'a, State>;
pub type StateSubscriber = Subscriber<State>;

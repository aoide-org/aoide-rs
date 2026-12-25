// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::collection::Entity;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadScope {
    Entity,
    EntityWithSummary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaSourceSummary {
    pub total_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackSummary {
    pub total_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistSummary {
    pub total_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub media_sources: MediaSourceSummary,
    pub playlists: PlaylistSummary,
    pub tracks: TrackSummary,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct EntityWithSummary {
    pub entity: Entity,
    pub summary: Option<Summary>,
}

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::{Entity, EntityRevision, media::content::ContentLink, track, util::url::BaseUrl};

use crate::{filter::StringPredicate, media::source::ResolveUrlFromContentPath};

#[derive(Debug, Clone, Default)]
pub struct Params {
    /// Only consider tracks within the subtree at this URL or all tracks
    /// of the collection if `None`.
    pub root_url: Option<BaseUrl>,

    pub resolve_url_from_content_path: Option<ResolveUrlFromContentPath>,

    /// Additional restriction of the content path as stored in the collection.
    pub content_path_predicate: Option<StringPredicate<'static>>,
}

#[derive(Debug, Clone)]
pub struct UnsynchronizedTrack {
    pub content_link: ContentLink,
    pub last_synchronized_rev: Option<EntityRevision>,
}

pub type UnsynchronizedTrackEntity = Entity<track::EntityType, UnsynchronizedTrack, ()>;

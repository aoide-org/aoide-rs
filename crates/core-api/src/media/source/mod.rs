// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::util::url::BaseUrl;

pub mod purge_orphaned;
pub mod purge_untracked;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ResolveUrlFromContentPath {
    /// Use the root URL from the collection.
    #[default]
    CanonicalRootUrl,

    /// Use a custom root URL that overrides the collection's root URL.
    OverrideRootUrl { root_url: BaseUrl },
}

impl From<Option<BaseUrl>> for ResolveUrlFromContentPath {
    fn from(override_root_url: Option<BaseUrl>) -> Self {
        override_root_url.map_or(Self::CanonicalRootUrl, |root_url| Self::OverrideRootUrl {
            root_url,
        })
    }
}

impl ResolveUrlFromContentPath {
    #[must_use]
    pub const fn override_root_url(&self) -> Option<&BaseUrl> {
        match self {
            Self::CanonicalRootUrl => None,
            Self::OverrideRootUrl { root_url } => Some(root_url),
        }
    }
}

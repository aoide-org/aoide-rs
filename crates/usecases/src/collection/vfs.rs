// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use anyhow::anyhow;

use aoide_core::{
    CollectionUid,
    media::content::{
        ContentPathConfig, ContentPathKind, VirtualFilePathConfig,
        resolver::vfs::RemappingVfsResolver,
    },
    util::url::BaseUrl,
};
use aoide_core_api::media::source::ResolveUrlFromContentPath;
use aoide_repo::{CollectionId, collection::EntityRepo};

use crate::{Error, Result};

#[derive(Debug)]
pub struct RepoContext {
    pub collection_id: CollectionId,
    pub content_path_kind: ContentPathKind,

    /// Only available for [`ContentPathKind::VirtualFilePath`].
    pub resolver: Option<RemappingVfsResolver>,
}

impl RepoContext {
    fn load_from_repo(
        repo: &mut impl EntityRepo,
        uid: &CollectionUid,
        root_url: Option<&BaseUrl>,
        override_root_url: Option<BaseUrl>,
    ) -> Result<Self> {
        let collection_id = repo.resolve_collection_id(uid)?;
        let (_, entity) = repo.load_collection_entity(collection_id)?;
        let content_path_config = entity.raw.body.media_source_config.content_path;
        let content_path_kind = content_path_config.kind();
        let resolver = match content_path_config {
            ContentPathConfig::Uri | ContentPathConfig::Url | ContentPathConfig::FileUrl => None,
            ContentPathConfig::VirtualFilePath(VirtualFilePathConfig {
                root_url: canonical_root_url,
                excluded_paths: _,
            }) => Some(
                // Only fails if the given `root_url` is invalid.
                RemappingVfsResolver::new(canonical_root_url, root_url, override_root_url)
                    .map_err(Error::Input)?,
            ),
        };
        Ok(Self {
            collection_id,
            content_path_kind,
            resolver,
        })
    }

    /// Resolve the collection, optionally restricted to the subtree at `root_url`.
    pub fn resolve(
        repo: &mut impl EntityRepo,
        uid: &CollectionUid,
        root_url: Option<&BaseUrl>,
    ) -> Result<Self> {
        Self::load_from_repo(repo, uid, root_url, None)
    }

    /// Common prefix of all content paths in the subtree at `root_url`.
    ///
    /// Expects the same `root_url` that has been passed to [`Self::resolve()`].
    /// An empty prefix matches all content paths.
    #[must_use]
    pub fn content_path_prefix<'a>(&'a self, root_url: Option<&'a BaseUrl>) -> &'a str {
        self.resolver
            .as_ref()
            .map(|resolver| resolver.root_path().as_str())
            .or_else(|| root_url.map(|root_url| root_url.as_str()))
            .unwrap_or_default()
    }

    /// Resolve the collection, optionally with a different root URL.
    pub fn resolve_override(
        repo: &mut impl EntityRepo,
        uid: &CollectionUid,
        override_root_url: Option<BaseUrl>,
    ) -> Result<Self> {
        Self::load_from_repo(repo, uid, None, override_root_url)
    }

    /// Same as [`Self::resolve()`], but fails if the collection doesn't use virtual file paths.
    pub fn resolve_vfs(
        repo: &mut impl EntityRepo,
        uid: &CollectionUid,
        root_url: Option<&BaseUrl>,
    ) -> Result<(CollectionId, RemappingVfsResolver)> {
        Self::resolve(repo, uid, root_url)?.try_into_vfs()
    }

    /// Resolve the collection with an optional resolver for content URLs.
    ///
    /// Fails if resolving URLs is requested, but the collection doesn't use
    /// virtual file paths.
    pub fn resolve_content_url_resolver(
        repo: &mut impl EntityRepo,
        uid: &CollectionUid,
        resolve_url_from_content_path: Option<&ResolveUrlFromContentPath>,
    ) -> Result<(CollectionId, Option<RemappingVfsResolver>)> {
        let Some(resolve_url_from_content_path) = resolve_url_from_content_path else {
            let collection_id = repo.resolve_collection_id(uid)?;
            return Ok((collection_id, None));
        };
        let override_root_url = resolve_url_from_content_path.override_root_url().cloned();
        let (collection_id, resolver) =
            Self::resolve_override(repo, uid, override_root_url)?.try_into_vfs()?;
        Ok((collection_id, Some(resolver)))
    }

    fn try_into_vfs(self) -> Result<(CollectionId, RemappingVfsResolver)> {
        let Self {
            collection_id,
            content_path_kind,
            resolver,
        } = self;
        let resolver = resolver
            .ok_or_else(|| Error::Other(anyhow!("unsupported path kind: {content_path_kind:?}")))?;
        Ok((collection_id, resolver))
    }
}

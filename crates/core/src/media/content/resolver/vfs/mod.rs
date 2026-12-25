// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use anyhow::anyhow;
use url::Url;

use super::{ContentPath, ContentPathResolver, ResolveFromPathError, ResolveFromUrlError};
use crate::{
    media::content::ContentPathKind,
    util::url::{BaseUrl, is_file_url, is_valid_base_url},
};

#[derive(Debug, Clone, Default)]
pub struct VfsResolver {
    pub root_url: Option<BaseUrl>,
    root_file_path: Option<PathBuf>,
    root_slash_path: Option<String>,
}

fn has_trailing_path_separator(path: &std::path::Path) -> Option<bool> {
    // Path::ends_with() cannot be used for this purpose. This
    // function is only used in a debug assertion and performance
    // doesn't matter.
    path.to_str()
        .map(|s| s.ends_with(std::path::MAIN_SEPARATOR))
}

fn path_to_slash(path: &std::path::Path) -> Option<std::borrow::Cow<'_, str>> {
    let slash_path = path_slash::PathExt::to_slash(path);
    debug_assert_eq!(
        has_trailing_path_separator(path),
        slash_path
            .as_deref()
            .map(|slash_path| slash_path.ends_with('/'))
    );
    slash_path
}

impl VfsResolver {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            root_url: None,
            root_file_path: None,
            root_slash_path: None,
        }
    }

    #[must_use]
    pub fn is_valid_root_url(root_url: &Url) -> bool {
        !root_url.cannot_be_a_base() && is_file_url(root_url)
    }

    #[must_use]
    pub fn with_root_url(root_url: BaseUrl) -> Self {
        debug_assert!(Self::is_valid_root_url(&root_url));
        let root_file_path = root_url.to_file_path();
        debug_assert!(
            root_file_path
                .as_deref()
                .ok()
                .and_then(has_trailing_path_separator)
                .unwrap_or(true)
        );
        let root_url = Some(root_url);
        debug_assert_eq!(
            root_url,
            root_file_path
                .as_ref()
                .ok()
                .and_then(|path| Url::from_directory_path(path).ok())
                .and_then(|url| BaseUrl::try_from(url).ok())
        );
        let root_slash_path = root_file_path
            .as_deref()
            .ok()
            .and_then(path_to_slash)
            .map(std::borrow::Cow::into_owned);
        debug_assert!(
            root_slash_path
                .as_ref()
                .is_none_or(|path| path.ends_with('/'))
        );
        debug_assert_eq!(root_file_path.is_ok(), root_slash_path.is_some());
        Self {
            root_url,
            root_file_path: root_file_path.ok(),
            root_slash_path,
        }
    }

    #[must_use]
    pub fn build_file_path(&self, content_path: &ContentPath<'_>) -> PathBuf {
        let path_suffix = <Cow<'_, Path> as path_slash::CowExt>::from_slash(content_path.as_str());
        if let Some(root_file_path) = &self.root_file_path {
            let mut path_buf = PathBuf::with_capacity(
                root_file_path.as_os_str().len() + content_path.as_str().len(),
            );
            path_buf.push(root_file_path);
            path_buf.push(path_suffix);
            path_buf
        } else {
            path_suffix.into_owned()
        }
    }
}

impl ContentPathResolver for VfsResolver {
    fn path_kind(&self) -> ContentPathKind {
        ContentPathKind::VirtualFilePath
    }

    fn resolve_path_from_url(
        &self,
        content_url: &Url,
    ) -> Result<Option<ContentPath<'static>>, ResolveFromUrlError> {
        if let Some(root_url) = &self.root_url {
            if !content_url.as_str().starts_with(root_url.as_str()) {
                return Ok(None);
            }
        } else if !is_file_url(content_url) {
            return Err(ResolveFromUrlError::InvalidUrl);
        }
        match content_url.to_file_path() {
            Ok(file_path) => {
                if file_path.is_absolute()
                    && let Some(slash_path) = path_to_slash(&file_path)
                {
                    if let Some(root_slash_path) = &self.root_slash_path {
                        let stripped_path = slash_path.strip_prefix(root_slash_path);
                        if let Some(stripped_path) = stripped_path {
                            return Ok(Some(stripped_path.to_owned().into()));
                        }
                    } else {
                        return Ok(Some(slash_path.into_owned().into()));
                    }
                }
                Ok(None)
            }
            Err(()) => Err(ResolveFromUrlError::InvalidUrl),
        }
    }

    fn resolve_url_from_path(
        &self,
        content_path: &ContentPath<'_>,
    ) -> Result<Url, ResolveFromPathError> {
        let file_path = self.build_file_path(content_path);
        let content_url = if content_path.is_directory() {
            // Preserve the trailing slash
            Url::from_directory_path(&file_path)
        } else {
            Url::from_file_path(&file_path)
        }
        .map_err(|()| ResolveFromPathError::InvalidFilePath(file_path))?;
        debug_assert_eq!(
            content_path.is_directory(),
            content_url.as_str().ends_with(ContentPath::SEPARATOR)
        );
        debug_assert!(!content_path.is_empty() || is_valid_base_url(&content_url));
        Ok(content_url)
    }
}

#[derive(Debug)]
pub struct RemappingVfsResolver {
    canonical_root_url: BaseUrl,

    /// The root path relative to the canonical root URL.
    ///
    /// Denotes a subtree within the tree starting at the canonical root URL.
    /// Empty for the whole tree.
    root_path: ContentPath<'static>,

    /// Resolves paths relative to either the canonical or the overridden root URL.
    path_resolver: VfsResolver,
}

impl RemappingVfsResolver {
    /// Create a new resolver.
    ///
    /// Fails if `root_url` is not located within `canonical_root_url`.
    pub fn new(
        canonical_root_url: BaseUrl,
        root_url: Option<&BaseUrl>,
        override_root_url: Option<BaseUrl>,
    ) -> anyhow::Result<Self> {
        let canonical_path_resolver = VfsResolver::with_root_url(canonical_root_url.clone());
        let root_path = root_url
            .map(|root_url| resolve_path_prefix_from_base_url(&canonical_path_resolver, root_url))
            .transpose()?
            .unwrap_or_default();
        let path_resolver =
            override_root_url.map_or(canonical_path_resolver, VfsResolver::with_root_url);
        Ok(Self {
            canonical_root_url,
            root_path,
            path_resolver,
        })
    }

    #[must_use]
    pub const fn canonical_root_url(&self) -> &BaseUrl {
        &self.canonical_root_url
    }

    /// Remapping is only required if both root URLs differ.
    #[must_use]
    fn is_remapped(&self) -> bool {
        self.path_resolver.root_url.as_ref() != Some(&self.canonical_root_url)
    }

    #[must_use]
    pub const fn root_path(&self) -> &ContentPath<'_> {
        &self.root_path
    }

    #[must_use]
    fn remap_content_path<'a>(&self, content_path: &'a ContentPath<'a>) -> ContentPath<'a> {
        if !self.is_remapped() {
            return content_path.to_borrowed();
        }
        debug_assert!(
            self.root_path.is_empty() || content_path.as_str().starts_with(self.root_path.as_str())
        );
        if self.root_path.as_str().is_empty()
            || !content_path.as_str().starts_with(self.root_path.as_str())
        {
            return content_path.to_borrowed();
        }
        let content_path_suffix = &content_path.as_str()[self.root_path.as_str().len()..];
        ContentPath::new(Cow::Borrowed(content_path_suffix))
    }

    #[must_use]
    pub fn build_file_path(&self, content_path: &ContentPath<'_>) -> std::path::PathBuf {
        self.path_resolver
            .build_file_path(&self.remap_content_path(content_path))
    }

    #[must_use]
    pub fn canonical_resolver(&self) -> &VfsResolver {
        debug_assert!(!self.is_remapped());
        &self.path_resolver
    }

    #[must_use]
    pub fn dismantle(self) -> (BaseUrl, ContentPath<'static>) {
        let Self {
            canonical_root_url,
            root_path,
            path_resolver: _,
        } = self;
        (canonical_root_url, root_path)
    }
}

impl ContentPathResolver for RemappingVfsResolver {
    fn path_kind(&self) -> ContentPathKind {
        self.path_resolver.path_kind()
    }

    fn resolve_url_from_path(
        &self,
        content_path: &ContentPath<'_>,
    ) -> Result<url::Url, ResolveFromPathError> {
        self.path_resolver
            .resolve_url_from_path(&self.remap_content_path(content_path))
    }

    fn resolve_path_from_url(
        &self,
        url: &Url,
    ) -> Result<Option<ContentPath<'static>>, ResolveFromUrlError> {
        if self.is_remapped() {
            unimplemented!("inverse remapping from URL to content path is not supported");
        }
        self.path_resolver.resolve_path_from_url(url)
    }
}

fn resolve_path_prefix_from_base_url(
    content_path_resolver: &impl ContentPathResolver,
    url_path_prefix: &BaseUrl,
) -> anyhow::Result<ContentPath<'static>> {
    content_path_resolver
        .resolve_path_from_url(url_path_prefix)
        .map_err(|err| anyhow!("Invalid URL path prefix: {err}"))?
        .ok_or_else(|| anyhow!("URL outside of the root directory: {url_path_prefix}"))
}

///////////////////////////////////////////////////////////////////////
// Tests
///////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests;

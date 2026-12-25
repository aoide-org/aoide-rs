// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use mime::Mime;
use semval::prelude::*;

use crate::util::clock::OffsetDateTimeMs;

pub mod artwork;
use self::artwork::{Artwork, ArtworkInvalidity};

pub mod content;
use self::content::{
    AudioContentMetadataInvalidity, ContentLink, ContentMetadata, ContentMetadataFlags,
    ContentMetadataFlagsInvalidity,
};

mod digest;
pub use self::digest::{
    MediaDigest, digest_duration, digest_os_str, digest_system_time, digest_u64, digest_u128,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    /// Revisioned link to an external source with the actual contents
    pub link: ContentLink,

    pub r#type: Mime,

    /// Digest of immutable content data
    ///
    /// Fingerprint for identifying sources independent of their URI,
    /// e.g. to detect moved files.
    ///
    /// The fingerprint should be calculated from the raw stream data
    /// that is supposed to be read-only and immutable over time.
    /// Additional metadata like file tags that are modified frequently
    /// and change over time are not suitable to be included in the
    /// calculation of the fingerprint.
    pub digest: Option<Vec<u8>>,

    pub metadata: ContentMetadata,

    pub metadata_flags: ContentMetadataFlags,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub collected_at: OffsetDateTimeMs,

    pub content: Content,

    pub artwork: Option<Artwork>,
}

#[derive(Copy, Clone, Debug)]
pub enum SourceInvalidity {
    LinkPathEmpty,
    ContentTypeEmpty,
    ContentMetadataFlags(ContentMetadataFlagsInvalidity),
    AudioContentMetadata(AudioContentMetadataInvalidity),
    Artwork(ArtworkInvalidity),
}

impl Validate for Source {
    type Invalidity = SourceInvalidity;

    fn validate(&self) -> ValidationResult<Self::Invalidity> {
        let Self {
            collected_at: _,
            content:
                Content {
                    link:
                        ContentLink {
                            path: link_path,
                            rev: _,
                        },
                    r#type: content_type,
                    metadata: content_metadata,
                    metadata_flags: content_metadata_flags,
                    digest: _,
                },
            artwork,
        } = self;
        let context = ValidationContext::new()
            .invalidate_if(
                link_path.as_str().trim().is_empty(),
                Self::Invalidity::LinkPathEmpty,
            )
            .invalidate_if(
                content_type.essence_str().is_empty(),
                Self::Invalidity::ContentTypeEmpty,
            )
            .validate_with(
                &content_metadata_flags,
                Self::Invalidity::ContentMetadataFlags,
            )
            .validate_with(&artwork, Self::Invalidity::Artwork);
        // TODO: Validate MIME type
        match content_metadata {
            ContentMetadata::Audio(audio_content) => {
                context.validate_with(audio_content, Self::Invalidity::AudioContentMetadata)
            }
        }
        .into()
    }
}

///////////////////////////////////////////////////////////////////////
// Tests
///////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests;

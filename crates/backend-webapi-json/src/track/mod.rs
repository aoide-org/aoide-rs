// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::{tag::FacetId, track::EntityUid, util::url::BaseUrl};
use aoide_core_api::media::source::ResolveUrlFromContentPath;
use aoide_core_api_json::track::search::QueryParams;
use aoide_core_json::track::Entity;
use aoide_media_file::fmt::encode_gig_tags;
use aoide_repo::{RecordCollector, ReservableRecordCollector, track::RecordHeader};

use super::*;

mod _core {
    pub(super) use aoide_core::track::Entity;
}

pub mod export_metadata;
pub mod find_unsynchronized;
pub mod import_and_replace;
pub mod load_many;
pub mod load_one;
pub mod replace;
pub mod resolve;
pub mod search;
pub mod vfs;

const DEFAULT_PAGINATION: Pagination = Pagination {
    limit: Some(100),
    offset: None,
};

#[derive(Debug, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TrackQueryParams {
    pub encode_gigtags: Option<FacetId>,
}

#[derive(Debug)]
struct DecodedQueryParams {
    resolve_url_from_content_path: Option<ResolveUrlFromContentPath>,
    encode_gigtags: Option<FacetId>,
    pagination: Pagination,
}

/// Decode the query parameters shared by multiple use cases.
///
/// Applies the default pagination if none is requested.
fn decode_query_params(query_params: QueryParams) -> Result<DecodedQueryParams> {
    let QueryParams {
        resolve_url_from_content_path,
        override_root_url,
        encode_gigtags,
        limit,
        offset,
    } = query_params;
    let override_root_url = override_root_url
        .map(BaseUrl::try_autocomplete_from)
        .transpose()
        .map_err(Into::into)
        .map_err(Error::BadRequest)?;
    // Passing a base URL override implies resolving paths
    let resolve_url_from_content_path = (resolve_url_from_content_path.unwrap_or(false)
        || override_root_url.is_some())
    .then(|| override_root_url.into());
    let pagination = Pagination { limit, offset };
    let pagination = if pagination.is_paginated() {
        pagination
    } else {
        DEFAULT_PAGINATION
    };
    Ok(DecodedQueryParams {
        resolve_url_from_content_path,
        encode_gigtags,
        pagination,
    })
}

fn new_request_id() -> Uuid {
    Uuid::now_v7()
}

#[derive(Debug, Clone)]
pub struct EntityCollectorConfig {
    pub capacity: Option<usize>,

    pub encode_gigtags: Option<FacetId>,
}

#[derive(Debug)]
pub struct EntityCollector {
    encode_gigtags: Option<FacetId>,

    collected: Vec<Entity>,
}

impl EntityCollector {
    #[must_use]
    pub fn new(config: EntityCollectorConfig) -> Self {
        let EntityCollectorConfig {
            capacity,
            encode_gigtags,
        } = config;
        let collected = if let Some(capacity) = capacity {
            Vec::with_capacity(capacity)
        } else {
            Vec::new()
        };
        Self {
            encode_gigtags,
            collected,
        }
    }
}

impl From<EntityCollector> for Vec<Entity> {
    fn from(from: EntityCollector) -> Self {
        let EntityCollector { collected, .. } = from;
        collected
    }
}

impl RecordCollector for EntityCollector {
    type Header = RecordHeader;
    type Record = _core::Entity;

    fn collect(&mut self, _record_header: RecordHeader, mut entity: _core::Entity) {
        let Self {
            collected,
            encode_gigtags,
        } = self;
        if let Some(gigtag_facet_id) = encode_gigtags.as_ref() {
            let tags = std::mem::take(&mut entity.body.track.tags);
            entity.body.track.tags = encode_gig_tags(tags, gigtag_facet_id).expect("no error");
        }
        collected.push(entity.into());
    }
}

impl ReservableRecordCollector for EntityCollector {
    fn reserve(&mut self, additional: usize) {
        let Self { collected, .. } = self;
        collected.reserve(additional);
    }
}

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::ops::Deref;

use diesel::prelude::*;
use url::Url;

use aoide_core::{
    Collection, CollectionEntity, CollectionHeader, EntityRevision,
    collection::MediaSourceConfig,
    media::content::ContentPathConfig,
    util::{clock::*, url::BaseUrl},
};
use aoide_repo::collection::RecordHeader;

use crate::{
    RowId,
    db::media_source::{decode_content_path_kind, encode_content_path_kind},
    util::{
        color::{decode_color, encode_color},
        entity::{
            decode_entity_header, decode_record_header, encode_entity_revision, encode_entity_uid,
        },
    },
};

use super::schema::*;

#[derive(Debug, Queryable, Identifiable)]
#[diesel(table_name = collection, primary_key(row_id))]
pub struct QueryableRecord {
    pub row_id: RowId,
    pub row_created_ms: TimestampMillis,
    pub row_updated_ms: TimestampMillis,
    pub entity_uid: String,
    pub entity_rev: i64,
    pub title: String,
    pub kind: Option<String>,
    pub notes: Option<String>,
    pub color_rgb: Option<i32>,
    pub color_idx: Option<i16>,
    pub media_source_path_kind: i16,
    pub media_source_root_url: Option<String>,
}

impl TryFrom<QueryableRecord> for (RecordHeader, CollectionEntity) {
    type Error = anyhow::Error;

    fn try_from(from: QueryableRecord) -> anyhow::Result<Self> {
        let QueryableRecord {
            row_id,
            row_created_ms,
            row_updated_ms,
            entity_uid,
            entity_rev,
            title,
            kind,
            notes,
            color_rgb,
            color_idx,
            media_source_path_kind,
            media_source_root_url,
        } = from;
        let header = decode_record_header(row_id, row_created_ms, row_updated_ms);
        let media_source_path_kind = decode_content_path_kind(media_source_path_kind)?;
        let media_source_root_url = media_source_root_url
            .as_deref()
            .map(BaseUrl::parse_strict)
            .transpose()?;
        let excluded_content_paths = Vec::new();
        let content_path_config = ContentPathConfig::try_from((
            media_source_path_kind,
            media_source_root_url,
            excluded_content_paths,
        ))?;
        let media_source_config = MediaSourceConfig {
            content_path: content_path_config,
        };
        let entity_hdr = decode_entity_header(&entity_uid, entity_rev);
        let entity_body = Collection {
            title,
            kind,
            notes,
            color: decode_color(color_rgb, color_idx),
            media_source_config,
        };
        let entity = CollectionEntity::new(CollectionHeader::from_untyped(entity_hdr), entity_body);
        Ok((header, entity))
    }
}

#[derive(Debug, Insertable)]
#[diesel(table_name = collection)]
pub struct InsertableRecord<'a> {
    pub row_created_ms: TimestampMillis,
    pub entity_uid: String,
    #[diesel(embed)]
    pub updatable: UpdatableRecord<'a>,
}

impl<'a> InsertableRecord<'a> {
    pub fn bind(created_at: UtcDateTimeMs, entity: &'a CollectionEntity) -> Self {
        let CollectionHeader { uid, rev } = &entity.hdr;
        Self {
            row_created_ms: created_at.unix_timestamp_millis(),
            entity_uid: encode_entity_uid(uid).to_string(),
            updatable: UpdatableRecord::bind(created_at, *rev, &entity.body),
        }
    }
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = collection, treat_none_as_null = true, treat_none_as_default_value = false)]
pub struct UpdatableRecord<'a> {
    pub row_updated_ms: TimestampMillis,
    pub entity_rev: i64,
    pub title: &'a str,
    pub kind: Option<&'a str>,
    pub notes: Option<&'a str>,
    pub color_rgb: Option<i32>,
    pub color_idx: Option<i16>,
    pub media_source_path_kind: i16,
    pub media_source_root_url: Option<&'a str>,
}

impl<'a> UpdatableRecord<'a> {
    pub fn bind(
        updated_at: UtcDateTimeMs,
        entity_rev: EntityRevision,
        collection: &'a Collection,
    ) -> Self {
        let Collection {
            media_source_config:
                MediaSourceConfig {
                    content_path: content_path_config,
                },
            title,
            kind,
            notes,
            color,
        } = collection;
        let (color_rgb, color_idx) = encode_color(*color);
        let media_source_path_kind = encode_content_path_kind(content_path_config.kind());
        let media_source_root_url = content_path_config
            .root_url()
            .map(Deref::deref)
            .map(Url::as_str);
        Self {
            row_updated_ms: updated_at.unix_timestamp_millis(),
            entity_rev: encode_entity_revision(entity_rev),
            title,
            kind: kind.as_deref(),
            notes: notes.as_deref(),
            color_rgb,
            color_idx,
            media_source_path_kind,
            media_source_root_url,
        }
    }
}

#[derive(Debug, Insertable)]
#[diesel(table_name = collection_vfs)]
pub struct InsertableVfsExcludedContentPathRecord<'a> {
    pub collection_id: RowId,
    pub excluded_content_path: &'a str,
}

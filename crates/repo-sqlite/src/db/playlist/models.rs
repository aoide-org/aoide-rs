// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use diesel::prelude::*;
use jiff::tz::TimeZone;

use aoide_core::{
    EntityRevision, Playlist, PlaylistEntity, PlaylistHeader, playlist::Flags, util::clock::*,
};
use aoide_repo::{CollectionId, playlist::RecordHeader};

use crate::{
    RowId,
    util::{
        clock::parse_iana_tz,
        color::{decode_color, encode_color},
        entity::{
            decode_entity_header, decode_record_header, encode_entity_revision, encode_entity_uid,
        },
    },
};

use super::schema::*;

#[derive(Debug, Queryable, Identifiable)]
#[diesel(table_name = playlist, primary_key(row_id))]
pub struct QueryableRecord {
    pub row_id: RowId,
    pub row_created_ms: TimestampMillis,
    pub row_updated_ms: TimestampMillis,
    pub entity_uid: String,
    pub entity_rev: i64,
    pub collection_id: Option<RowId>,
    pub title: String,
    pub kind: Option<String>,
    pub notes: Option<String>,
    pub color_rgb: Option<i32>,
    pub color_idx: Option<i16>,
    pub iana_tz: Option<String>,
    pub flags: i16,
}

impl From<QueryableRecord> for (RecordHeader, Option<CollectionId>, PlaylistEntity) {
    fn from(from: QueryableRecord) -> Self {
        let QueryableRecord {
            row_id,
            row_created_ms,
            row_updated_ms,
            entity_uid,
            entity_rev,
            collection_id,
            title,
            kind,
            notes,
            color_rgb,
            color_idx,
            flags,
            iana_tz,
        } = from;
        let header = decode_record_header(row_id, row_created_ms, row_updated_ms);
        let collection_id = collection_id.map(Into::into);
        let entity_hdr = decode_entity_header(&entity_uid, entity_rev);
        let entity_body = Playlist {
            title,
            kind,
            notes,
            color: decode_color(color_rgb, color_idx),
            time_zone: iana_tz.as_deref().and_then(parse_iana_tz),
            flags: Flags::from_bits_truncate(flags as u8),
        };
        (
            header,
            collection_id,
            PlaylistEntity::new(PlaylistHeader::from_untyped(entity_hdr), entity_body),
        )
    }
}

#[derive(Debug, Insertable)]
#[diesel(table_name = playlist, treat_none_as_default_value = false)]
pub struct InsertableRecord<'a> {
    pub row_created_ms: TimestampMillis,
    pub entity_uid: String,
    pub collection_id: Option<RowId>,
    #[diesel(embed)]
    pub updatable: UpdatableRecord<'a>,
}

impl<'a> InsertableRecord<'a> {
    pub fn bind(
        collection_id: Option<CollectionId>,
        created_at: UtcDateTimeMs,
        entity: &'a PlaylistEntity,
    ) -> Self {
        let PlaylistHeader { uid, rev } = &entity.hdr;
        Self {
            row_created_ms: created_at.unix_timestamp_millis(),
            entity_uid: encode_entity_uid(uid).to_string(),
            collection_id: collection_id.map(Into::into),
            updatable: UpdatableRecord::bind(created_at, *rev, &entity.body),
        }
    }
}

#[derive(Debug, AsChangeset)]
#[diesel(table_name = playlist, treat_none_as_null = true)]
pub struct TouchableRecord {
    pub row_updated_ms: TimestampMillis,
    pub entity_rev: i64,
}

impl TouchableRecord {
    pub const fn bind(updated_at: UtcDateTimeMs, next_rev: EntityRevision) -> Self {
        let entity_rev = encode_entity_revision(next_rev);
        Self {
            row_updated_ms: updated_at.unix_timestamp_millis(),
            entity_rev,
        }
    }
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = playlist, treat_none_as_null = true, treat_none_as_default_value = false)]
pub struct UpdatableRecord<'a> {
    pub row_updated_ms: TimestampMillis,
    pub entity_rev: i64,
    pub title: &'a str,
    pub kind: Option<&'a str>,
    pub notes: Option<&'a str>,
    pub color_rgb: Option<i32>,
    pub color_idx: Option<i16>,
    pub iana_tz: Option<&'a str>,
    pub flags: i16,
}

impl<'a> UpdatableRecord<'a> {
    pub fn bind(
        updated_at: UtcDateTimeMs,
        entity_rev: EntityRevision,
        playlist: &'a Playlist,
    ) -> Self {
        let Playlist {
            title,
            kind,
            notes,
            color,
            time_zone,
            flags,
        } = playlist;
        let (color_rgb, color_idx) = encode_color(*color);
        Self {
            row_updated_ms: updated_at.unix_timestamp_millis(),
            entity_rev: encode_entity_revision(entity_rev),
            title,
            kind: kind.as_deref(),
            notes: notes.as_deref(),
            color_rgb,
            color_idx,
            flags: i16::from(flags.bits()),
            iana_tz: time_zone.as_ref().and_then(TimeZone::iana_name),
        }
    }
}

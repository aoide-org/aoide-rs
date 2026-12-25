// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use diesel::prelude::*;

use aoide_core::{
    EntityRevision, Track, TrackBody, TrackEntity, TrackHeader,
    music::{
        key::KeySignature,
        tempo::{TempoBpm, TempoBpmValue},
    },
    track::{Actors, Titles, actor, album::Album, index::*, metric::*},
    util::clock::*,
};
use aoide_repo::media::source::RecordId as MediaSourceId;

use crate::{
    RowId,
    util::{
        clock::encode_date_or_date_time,
        color::encode_color,
        entity::{encode_entity_revision, encode_entity_uid},
    },
};

use super::{encode_advisory_rating, encode_album_kind, encode_music_key_code, schema::*};

#[derive(Debug, Insertable)]
#[diesel(table_name = track)]
pub(crate) struct InsertableRecord<'a> {
    pub(crate) row_created_ms: TimestampMillis,
    pub(crate) entity_uid: String,
    #[diesel(embed)]
    pub(crate) updatable: UpdatableRecord<'a>,
}

impl<'a> InsertableRecord<'a> {
    pub(crate) fn bind(media_source_id: MediaSourceId, entity: &'a TrackEntity) -> Self {
        let TrackHeader { uid, rev } = &entity.hdr;
        Self {
            row_created_ms: entity.body.updated_at.unix_timestamp_millis(),
            entity_uid: encode_entity_uid(uid).to_string(),
            updatable: UpdatableRecord::bind(*rev, media_source_id, &entity.body),
        }
    }
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = track, treat_none_as_null = true, treat_none_as_default_value = false)]
pub(crate) struct UpdatableRecord<'a> {
    pub(crate) row_updated_ms: TimestampMillis,
    pub(crate) entity_rev: i64,
    pub(crate) media_source_id: RowId,
    pub(crate) last_synchronized_rev: Option<i64>,
    pub(crate) recorded_at: Option<String>,
    pub(crate) recorded_ms: Option<TimestampMillis>,
    pub(crate) recorded_at_yyyymmdd: Option<YyyyMmDdDateValue>,
    pub(crate) released_at: Option<String>,
    pub(crate) released_ms: Option<TimestampMillis>,
    pub(crate) released_at_yyyymmdd: Option<YyyyMmDdDateValue>,
    pub(crate) released_orig_at: Option<String>,
    pub(crate) released_orig_ms: Option<TimestampMillis>,
    pub(crate) released_orig_at_yyyymmdd: Option<YyyyMmDdDateValue>,
    pub(crate) publisher: Option<&'a str>,
    pub(crate) copyright: Option<&'a str>,
    pub(crate) advisory_rating: Option<i16>,
    pub(crate) album_kind: Option<i16>,
    pub(crate) track_number: Option<i16>,
    pub(crate) track_total: Option<i16>,
    pub(crate) disc_number: Option<i16>,
    pub(crate) disc_total: Option<i16>,
    pub(crate) movement_number: Option<i16>,
    pub(crate) movement_total: Option<i16>,
    pub(crate) music_tempo_bpm: Option<TempoBpmValue>,
    pub(crate) music_key_code: Option<i16>,
    pub(crate) music_beats_per_measure: Option<i16>,
    pub(crate) music_beat_unit: Option<i16>,
    pub(crate) music_flags: i16,
    pub(crate) color_rgb: Option<i32>,
    pub(crate) color_idx: Option<i16>,
    pub(crate) sort_track_artist: Option<&'a str>,
    pub(crate) sort_album_artist: Option<&'a str>,
    pub(crate) sort_track_title: Option<&'a str>,
    pub(crate) sort_album_title: Option<&'a str>,
}

impl<'a> UpdatableRecord<'a> {
    pub(crate) fn bind(
        entity_rev: EntityRevision,
        media_source_id: MediaSourceId,
        entity_body: &'a TrackBody,
    ) -> Self {
        let TrackBody {
            track,
            updated_at,
            last_synchronized_rev,
            content_url: _,
        } = entity_body;
        let Track {
            media_source: _,
            recorded_at,
            released_at,
            released_orig_at,
            publisher,
            copyright,
            advisory_rating,
            album,
            actors: track_actors,
            titles: track_titles,
            indexes,
            metrics,
            color,
            cues: _,
            tags: _,
        } = track;
        let (recorded_at, recorded_ms, recorded_at_yyyymmdd) =
            encode_date_or_date_time(recorded_at.as_ref());
        let (released_at, released_ms, released_at_yyyymmdd) =
            encode_date_or_date_time(released_at.as_ref());
        let (released_orig_at, released_orig_ms, released_orig_at_yyyymmdd) =
            encode_date_or_date_time(released_orig_at.as_ref());
        let (color_rgb, color_idx) = encode_color(*color);
        let Album {
            actors: album_actors,
            titles: album_titles,
            kind: album_kind,
        } = album.as_ref();
        let Indexes {
            track: track_index,
            disc: disc_index,
            movement: movement_index,
        } = indexes;
        let Metrics {
            tempo_bpm,
            key_signature,
            time_signature,
            flags: music_flags,
        } = metrics;
        let sort_track_artist =
            Actors::sort_or_summary_actor(track_actors.iter(), actor::Role::Artist);
        let sort_album_artist =
            Actors::sort_or_summary_actor(album_actors.iter(), actor::Role::Artist);
        let sort_track_title = Titles::sort_or_main_title(track_titles.iter());
        let sort_album_title = Titles::sort_or_main_title(album_titles.iter());
        Self {
            row_updated_ms: updated_at.unix_timestamp_millis(),
            entity_rev: encode_entity_revision(entity_rev),
            media_source_id: media_source_id.into(),
            last_synchronized_rev: last_synchronized_rev.map(encode_entity_revision),
            recorded_at,
            recorded_ms,
            recorded_at_yyyymmdd,
            released_at,
            released_ms,
            released_at_yyyymmdd,
            released_orig_at,
            released_orig_ms,
            released_orig_at_yyyymmdd,
            publisher: publisher.as_deref(),
            copyright: copyright.as_deref(),
            advisory_rating: advisory_rating.map(encode_advisory_rating),
            album_kind: album_kind.map(encode_album_kind),
            track_number: track_index.number.map(u16::cast_signed),
            track_total: track_index.total.map(u16::cast_signed),
            disc_number: disc_index.number.map(u16::cast_signed),
            disc_total: disc_index.total.map(u16::cast_signed),
            movement_number: movement_index.number.map(u16::cast_signed),
            movement_total: movement_index.total.map(u16::cast_signed),
            music_tempo_bpm: tempo_bpm.map(TempoBpm::value),
            music_key_code: key_signature
                .map(KeySignature::code)
                .map(encode_music_key_code),
            music_beats_per_measure: time_signature
                .map(|time_sig| time_sig.beats_per_measure.cast_signed()),
            music_beat_unit: time_signature
                .and_then(|time_sig| time_sig.beat_unit)
                .map(u16::cast_signed),
            music_flags: i16::from(music_flags.bits()),
            color_rgb,
            color_idx,
            sort_track_artist: sort_track_artist.map(|actor| actor.name.as_str()),
            sort_album_artist: sort_album_artist.map(|actor| actor.name.as_str()),
            sort_track_title: sort_track_title.map(|title| title.name.as_str()),
            sort_album_title: sort_album_title.map(|title| title.name.as_str()),
        }
    }
}

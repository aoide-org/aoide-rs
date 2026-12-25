// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use diesel::prelude::*;

use aoide_core::{
    audio::{PositionMs, PositionMsValue},
    track::cue::*,
};

use crate::{
    RowId,
    util::{
        color::{decode_color, encode_color},
        decode_repr,
    },
};

use super::{Record, RecordId, schema::*};

///////////////////////////////////////////////////////////////////////

#[derive(Debug, Queryable, Identifiable)]
#[diesel(table_name = track_cue, primary_key(row_id))]
pub struct QueryableRecord {
    pub row_id: RowId,
    pub track_id: RowId,
    pub bank_idx: i16,
    pub slot_idx: Option<i16>,
    pub in_position_ms: Option<PositionMsValue>,
    pub out_position_ms: Option<PositionMsValue>,
    pub out_mode: Option<i16>,
    pub kind: Option<String>,
    pub label: Option<String>,
    pub color_rgb: Option<i32>,
    pub color_idx: Option<i16>,
    pub flags: i16,
}

impl From<QueryableRecord> for Record {
    fn from(from: QueryableRecord) -> Self {
        let QueryableRecord {
            row_id: _,
            track_id,
            bank_idx,
            slot_idx,
            in_position_ms,
            out_position_ms,
            out_mode,
            kind,
            label,
            color_rgb,
            color_idx,
            flags,
        } = from;
        let in_marker = in_position_ms.map(|position_ms| InMarker {
            position: PositionMs::new(position_ms),
        });
        let out_marker = out_position_ms.map(|position_ms| OutMarker {
            position: PositionMs::new(position_ms),
            mode: out_mode.and_then(|out_mode| {
                decode_repr(out_mode, OutMode::from_repr, "track cue OutMode").ok()
            }),
        });
        let cue = Cue {
            bank_index: bank_idx,
            slot_index: slot_idx,
            in_marker,
            out_marker,
            kind,
            label,
            color: decode_color(color_rgb, color_idx),
            flags: CueFlags::from_bits_truncate(flags as u8),
        };
        Self {
            track_id: track_id.into(),
            cue,
        }
    }
}

#[derive(Debug, Insertable)]
#[diesel(table_name = track_cue, treat_none_as_default_value = false)]
pub struct InsertableRecord<'a> {
    pub track_id: RowId,
    pub bank_idx: BankIndex,
    pub slot_idx: Option<SlotIndex>,
    pub in_position_ms: Option<PositionMsValue>,
    pub out_position_ms: Option<PositionMsValue>,
    pub out_mode: Option<i16>,
    pub kind: Option<&'a str>,
    pub label: Option<&'a str>,
    pub color_rgb: Option<i32>,
    pub color_idx: Option<i16>,
    pub flags: i16,
}

impl<'a> InsertableRecord<'a> {
    pub fn bind(track_id: RecordId, cue: &'a Cue) -> Self {
        let Cue {
            bank_index,
            slot_index,
            in_marker,
            out_marker,
            kind,
            label,
            color,
            flags,
        } = cue;
        let (color_rgb, color_idx) = encode_color(*color);
        let in_position = in_marker.as_ref().map(|InMarker { position }| *position);
        let (out_position, out_mode) = out_marker
            .clone()
            .map_or((None, None), |OutMarker { position, mode }| {
                (Some(position), mode)
            });
        Self {
            track_id: track_id.into(),
            bank_idx: *bank_index,
            slot_idx: *slot_index,
            in_position_ms: in_position.map(PositionMs::value),
            out_position_ms: out_position.map(PositionMs::value),
            out_mode: out_mode.map(|out_mode| out_mode as _),
            kind: kind.as_deref(),
            label: label.as_deref(),
            color_rgb,
            color_idx,
            flags: i16::from(flags.bits()),
        }
    }
}

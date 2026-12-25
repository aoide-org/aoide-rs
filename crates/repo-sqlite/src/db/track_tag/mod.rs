// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::tag::{FacetId, Label, PlainTag, Score};
use aoide_repo::track::RecordId;

pub(crate) mod models;
pub(crate) mod schema;

#[derive(Debug)]
pub(crate) struct Record {
    pub(crate) track_id: RecordId,
    pub(crate) facet_id: Option<FacetId>,
    pub(crate) label: Option<Label<'static>>,
    pub(crate) score: Score,
}

impl From<Record> for (Option<FacetId>, PlainTag<'static>) {
    fn from(from: Record) -> Self {
        let Record {
            track_id: _,
            facet_id,
            label,
            score,
        } = from;
        let plain_tag = PlainTag { label, score };
        (facet_id, plain_tag)
    }
}

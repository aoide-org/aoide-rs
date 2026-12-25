// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::{
    EncodedEntityUid, EntityHeader, EntityRevision, EntityRevisionValue, EntityUid, EntityUidTyped,
    util::clock::{TimestampMillis, UtcDateTimeMs},
};
use aoide_repo::RecordHeader;

use crate::RowId;

pub(crate) fn decode_record_header<Id>(
    row_id: RowId,
    row_created_ms: TimestampMillis,
    row_updated_ms: TimestampMillis,
) -> RecordHeader<Id>
where
    Id: From<RowId>,
{
    RecordHeader {
        id: row_id.into(),
        created_at: UtcDateTimeMs::from_unix_timestamp_millis(row_created_ms),
        updated_at: UtcDateTimeMs::from_unix_timestamp_millis(row_updated_ms),
    }
}

pub(crate) fn decode_entity_uid(uid: &str) -> EntityUid {
    uid.parse().expect("valid entity UID")
}

pub(crate) fn decode_entity_uid_typed<T: 'static>(uid: &str) -> EntityUidTyped<T> {
    EntityUidTyped::from_untyped(decode_entity_uid(uid))
}

pub(crate) fn encode_entity_uid(uid: &impl AsRef<EntityUid>) -> EncodedEntityUid {
    uid.as_ref().encode_str()
}

pub(crate) fn decode_entity_revision(rev: i64) -> EntityRevision {
    let decoded = EntityRevision::new_unchecked(rev as EntityRevisionValue);
    debug_assert!(decoded.is_valid());
    decoded
}

pub(crate) const fn encode_entity_revision(rev: EntityRevision) -> i64 {
    rev.value() as _
}

pub(crate) fn decode_entity_header(uid: &str, rev: i64) -> EntityHeader {
    let uid = decode_entity_uid(uid);
    let rev = decode_entity_revision(rev);
    EntityHeader { uid, rev }
}

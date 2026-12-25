// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use jiff::{Timestamp, tz};

use aoide_core::util::clock::*;

/// Try to parse a `DateTime` value and fallback to the timestamp
/// milliseconds on error (should never happen).
pub(crate) fn parse_datetime(s: &str, timestamp_millis: TimestampMillis) -> OffsetDateTimeMs {
    let res = s.parse();
    debug_assert!(res.is_ok());
    res.unwrap_or_else(|_| OffsetDateTimeMs::from_unix_timestamp_millis(timestamp_millis))
}

/// Decodes a date with an optional time from its 3 columns.
///
/// The columns `at` and `ms` are only present if the time is known.
pub(crate) fn decode_date_or_date_time(
    at: Option<&str>,
    ms: Option<TimestampMillis>,
    yyyymmdd: Option<YyyyMmDdDateValue>,
) -> Option<DateOrDateTime> {
    debug_assert_eq!(at.is_some(), ms.is_some());
    let date = yyyymmdd.map(YyyyMmDdDate::new_unchecked);
    let decoded = at
        .zip(ms)
        .map(|(at, ms)| parse_datetime(at, ms).into())
        .or_else(|| date.map(Into::into));
    debug_assert_eq!(decoded.as_ref().map(YyyyMmDdDate::from), date);
    debug_assert!(decoded.as_ref().is_none_or(DateOrDateTime::is_valid));
    decoded
}

/// Encodes a date with an optional time into its 3 columns.
///
/// The inverse of [`decode_date_or_date_time()`].
pub(crate) fn encode_date_or_date_time(
    decoded: Option<&DateOrDateTime>,
) -> (
    Option<String>,
    Option<TimestampMillis>,
    Option<YyyyMmDdDateValue>,
) {
    let date_time = decoded.and_then(DateOrDateTime::date_time);
    (
        date_time.map(ToString::to_string),
        date_time.map(OffsetDateTimeMs::unix_timestamp_millis),
        decoded.map(YyyyMmDdDate::from).map(YyyyMmDdDate::value),
    )
}

pub(crate) fn parse_iana_tz(iana_tz: &str) -> Option<tz::TimeZone> {
    tz::db().get(iana_tz).ok()
}

pub(crate) fn timestamp_millis(timestamp_millis: TimestampMillis) -> Timestamp {
    Timestamp::from_millisecond(timestamp_millis).unwrap_or_default()
}

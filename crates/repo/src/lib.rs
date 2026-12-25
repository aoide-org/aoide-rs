// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::borrow::Cow;

use derive_more::derive::{Display, Error};

use aoide_core::util::clock::UtcDateTimeMs;

#[macro_use]
mod macros;

pub mod collection;
pub use self::collection::RecordId as CollectionId;

pub mod media;
pub use self::media::source::RecordId as MediaSourceId;

pub mod playlist;
pub use self::playlist::RecordId as PlaylistId;

pub mod track;
pub use self::track::RecordId as TrackId;

pub type RecordId = i64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordHeader<Id> {
    pub id: Id,
    pub created_at: UtcDateTimeMs,
    pub updated_at: UtcDateTimeMs,
}

pub trait RecordCollector {
    type Header;
    type Record;

    /// Collect a new element
    fn collect(&mut self, header: Self::Header, record: Self::Record);
}

impl<H, R> RecordCollector for Vec<(H, R)> {
    type Header = H;
    type Record = R;

    fn collect(&mut self, header: Self::Header, record: Self::Record) {
        self.push((header, record));
    }
}

pub trait ReservableRecordCollector: RecordCollector {
    /// Reserve additional capacity for new elements
    fn reserve(&mut self, additional: usize);
}

impl<H, R> ReservableRecordCollector for Vec<(H, R)> {
    fn reserve(&mut self, additional: usize) {
        Vec::reserve(self, additional);
    }
}

/// Collects only the records and discards their headers.
#[derive(Debug)]
pub struct RecordsCollector<H, R> {
    records: Vec<R>,
    _header: std::marker::PhantomData<fn(H)>,
}

impl<H, R> RecordsCollector<H, R> {
    #[must_use]
    pub const fn new(records: Vec<R>) -> Self {
        Self {
            records,
            _header: std::marker::PhantomData,
        }
    }

    #[must_use]
    pub fn finish(self) -> Vec<R> {
        self.records
    }
}

impl<H, R> Default for RecordsCollector<H, R> {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl<H, R> RecordCollector for RecordsCollector<H, R> {
    type Header = H;
    type Record = R;

    fn collect(&mut self, _header: Self::Header, record: Self::Record) {
        self.records.push(record);
    }
}

impl<H, R> ReservableRecordCollector for RecordsCollector<H, R> {
    fn reserve(&mut self, additional: usize) {
        self.records.reserve(additional);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KindFilter<'a> {
    IsNone,
    Equal(Cow<'a, str>),
    NotEqual(Cow<'a, str>),
}

#[derive(Debug, Display, Error)]
pub enum RepoError {
    #[display("not found")]
    NotFound,

    #[display("conflict")]
    Conflict,

    #[display("aborted")]
    Aborted,

    Other(anyhow::Error),
}

pub type RepoResult<T> = Result<T, RepoError>;

pub trait OptionalRepoResult<T> {
    fn optional(self) -> RepoResult<Option<T>>;
}

impl<T> OptionalRepoResult<T> for Result<T, RepoError> {
    fn optional(self) -> RepoResult<Option<T>> {
        self.map_or_else(
            |err| {
                if matches!(err, RepoError::NotFound) {
                    Ok(None)
                } else {
                    Err(err)
                }
            },
            |val| Ok(Some(val)),
        )
    }
}

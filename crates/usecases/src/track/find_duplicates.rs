// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::num::NonZeroUsize;

use bitflags::bitflags;
use static_assertions::const_assert_eq;

use aoide_core::{
    Track, TrackEntity, audio::DurationMs, media::content::ContentMetadata,
    track::actor::Role as ActorRole, util::clock::DateOrDateTime,
};
use aoide_core_api::{
    Pagination, PaginationLimit, SortDirection,
    filter::{DateTimePredicate, NumericPredicate},
    track::search::{
        ActorPhraseFilter, ConditionFilter, DateTimeField, DateTimeFieldFilter, Filter,
        NumericField, NumericFieldFilter, PhraseFieldFilter, Scope, SortField, SortOrder,
        StringField, TitlePhraseFilter,
    },
};
use aoide_repo::{CollectionId, RepoResult, TrackId, track::CollectionRepo as TrackCollectionRepo};

bitflags! {
    /// A bitmask for controlling how and if content metadata is
    /// re-imported from the source.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct SearchFlags: u8 {
        const NONE           = 0b0000_0000; // least restrictive
        const SOURCE_TRACKED   = 0b0000_0001;
        const ALBUM_ARTIST     = 0b0000_0010;
        const ALBUM_TITLE      = 0b0000_0100;
        const TRACK_ARTIST     = 0b0000_1000;
        const TRACK_TITLE      = 0b0001_0000;
        const RECORDED_AT      = 0b0010_0000;
        const RELEASED_AT      = 0b0100_0000;
        const RELEASED_ORIG_AT = 0b1000_0000;
        const ALL              = 0b1111_1111; // most restrictive
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    pub audio_duration_tolerance: DurationMs,
    pub max_results: NonZeroUsize,
    pub search_flags: SearchFlags,
}

/// More than one result is necessary to decide if it is unambiguous.
pub const MIN_MAX_RESULTS: NonZeroUsize = NonZeroUsize::MIN.saturating_add(1);

const_assert_eq!(2, MIN_MAX_RESULTS.get());

impl Params {
    #[must_use]
    pub const fn new() -> Params {
        Self {
            audio_duration_tolerance: DurationMs::new(500.0), // +/- 500 ms
            max_results: MIN_MAX_RESULTS,
            search_flags: SearchFlags::ALL,
        }
    }
}

impl Default for Params {
    fn default() -> Self {
        Self::new()
    }
}

fn artist_filter(scope: Scope, artist: Option<&str>) -> Option<Filter> {
    let artist = artist.map(str::trim).filter(|artist| !artist.is_empty())?;
    Some(Filter::ActorPhrase(ActorPhraseFilter {
        scope: Some(scope),
        roles: vec![ActorRole::Artist],
        name_terms: vec![artist.to_owned()],
        ..Default::default()
    }))
}

fn title_filter(scope: Scope, title: Option<&str>) -> Option<Filter> {
    let title = title.map(str::trim).filter(|title| !title.is_empty())?;
    Some(Filter::TitlePhrase(TitlePhraseFilter {
        scope: Some(scope),
        name_terms: vec![title.to_owned()],
        ..Default::default()
    }))
}

fn date_or_date_time_filter(
    date_field: NumericField,
    date_time_field: DateTimeField,
    value: Option<DateOrDateTime>,
) -> Filter {
    let date_time = match value {
        Some(DateOrDateTime::Date(date)) => {
            return Filter::Numeric(NumericFieldFilter {
                field: date_field,
                predicate: NumericPredicate::Equal(Some(date.value().into())),
            });
        }
        Some(DateOrDateTime::DateTime(date_time)) => Some(date_time),
        None => None,
    };
    Filter::DateTime(DateTimeFieldFilter {
        field: date_time_field,
        predicate: DateTimePredicate::Equal(date_time),
    })
}

fn audio_duration_filter(duration: Option<DurationMs>, tolerance: DurationMs) -> Filter {
    debug_assert!(duration.as_ref().is_none_or(DurationMs::is_valid));
    debug_assert!(tolerance.is_valid());
    let numeric_filter = |predicate| {
        Filter::Numeric(NumericFieldFilter {
            field: NumericField::AudioDurationMs,
            predicate,
        })
    };
    let duration = duration.map(DurationMs::value);
    let tolerance = tolerance.value();
    match duration {
        Some(duration) if tolerance > 0.0 => Filter::All(vec![
            numeric_filter(NumericPredicate::GreaterOrEqual(
                (duration - tolerance).max(0.0),
            )),
            numeric_filter(NumericPredicate::LessOrEqual(duration + tolerance)),
        ]),
        _ => numeric_filter(NumericPredicate::Equal(duration)),
    }
}

pub fn find_duplicates<Repo>(
    repo: &mut Repo,
    collection_id: CollectionId,
    track_id: TrackId,
    track: Track,
    params: &Params,
) -> RepoResult<Vec<(TrackId, TrackEntity)>>
where
    Repo: TrackCollectionRepo,
{
    let Params {
        audio_duration_tolerance,
        search_flags,
        max_results,
    } = params;
    let mut all_filters = Vec::with_capacity(10);
    if search_flags.contains(SearchFlags::TRACK_ARTIST) {
        all_filters.extend(artist_filter(Scope::Track, track.track_artist()));
    }
    if search_flags.contains(SearchFlags::TRACK_TITLE) {
        all_filters.extend(title_filter(Scope::Track, track.track_title()));
    }
    if search_flags.contains(SearchFlags::ALBUM_ARTIST) {
        all_filters.extend(artist_filter(Scope::Album, track.album_artist()));
    }
    if search_flags.contains(SearchFlags::ALBUM_TITLE) {
        all_filters.extend(title_filter(Scope::Album, track.album_title()));
    }
    if search_flags.contains(SearchFlags::RECORDED_AT) {
        all_filters.push(date_or_date_time_filter(
            NumericField::RecordedAtDate,
            DateTimeField::RecordedAt,
            track.recorded_at,
        ));
    }
    if search_flags.contains(SearchFlags::RELEASED_AT) {
        all_filters.push(date_or_date_time_filter(
            NumericField::ReleasedAtDate,
            DateTimeField::ReleasedAt,
            track.released_at,
        ));
    }
    if search_flags.contains(SearchFlags::RELEASED_ORIG_AT) {
        all_filters.push(date_or_date_time_filter(
            NumericField::ReleasedOrigAtDate,
            DateTimeField::ReleasedOrigAt,
            track.released_orig_at,
        ));
    }
    if search_flags.contains(SearchFlags::SOURCE_TRACKED) {
        all_filters.push(Filter::Condition(ConditionFilter::SourceTracked));
    }
    // Only sources with similar audio duration
    let audio_duration_ms = match track.media_source.content.metadata {
        ContentMetadata::Audio(content) => content.duration,
    };
    all_filters.push(audio_duration_filter(
        audio_duration_ms,
        *audio_duration_tolerance,
    ));
    // Only sources with equal content/file type
    all_filters.push(Filter::Phrase(PhraseFieldFilter {
        fields: vec![StringField::ContentType],
        terms: vec![track.media_source.content.r#type.to_string()],
    }));
    let filter = Filter::All(all_filters);
    // Prefer recently added sources, e.g. after scanning the file system
    let order = [SortOrder {
        field: SortField::CollectedAt,
        direction: SortDirection::Descending,
    }];
    // One more result than requested, because the track itself might be included.
    let pagination = Pagination {
        limit: Some(max_results.get() as PaginationLimit + 1),
        offset: None,
    };
    let mut candidates = Vec::new();
    repo.search_tracks(
        collection_id,
        &pagination,
        Some(&filter),
        &order,
        &mut candidates,
    )?;
    Ok(candidates
        .into_iter()
        .filter_map(|(record_header, entity)| {
            if record_header.id == track_id {
                // Exclude the track if contained in the search results
                None
            } else {
                Some((record_header.id, entity))
            }
        })
        .take(max_results.get())
        .collect())
}

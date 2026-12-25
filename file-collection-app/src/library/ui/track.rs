// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;

use egui::{ColorImage, Context, Id, TextureHandle, TextureOptions};

use aoide::{
    TrackUid,
    music::{key::KeySignature, tempo::TempoBpm},
    tag::FacetId,
    track::{
        AdvisoryRating,
        tag::{FACET_ID_COMMENT, FACET_ID_GROUPING},
    },
    util::clock::DateOrDateTime,
};
use url::Url;

use super::{
    artwork_thumbnail_image, artwork_thumbnail_image_placeholder, track_edit::genre_labels,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackYear {
    pub min: i16,
    pub max: i16,
}

/// Simplified, pre-rendered track data
pub struct TrackListItem {
    pub entity_uid: TrackUid,
    pub content_url: Option<Url>,

    /// Modifications have been written into the file.
    pub is_synchronized: bool,

    pub artist: Option<String>,
    pub title: Option<String>,
    pub album_artist: Option<String>,
    pub album_title: Option<String>,
    pub album_subtitle: Option<String>,
    pub copyright: Option<String>,
    pub advisory_rating: Option<AdvisoryRating>,
    pub grouping: Option<String>,
    pub comment: Option<String>,
    /// In their intended order.
    pub genres: Vec<String>,
    /// Labels of all plain tags without a facet, in no particular order.
    pub tags: Vec<String>,
    pub year: Option<TrackYear>,
    pub bpm: Option<TempoBpm>,
    pub key: Option<KeySignature>,

    pub artwork_thumbnail_texture: TextureHandle,
}

const MULTI_VALUED_TAG_LABEL_SEPARATOR: &str = "\n";

impl TrackListItem {
    #[must_use]
    pub fn new(
        ctx: &Context,
        entity_uid: aoide::TrackUid,
        content_url: Option<Url>,
        is_synchronized: bool,
        track: &aoide::Track,
    ) -> Self {
        let artist = track.track_artist().map(ToOwned::to_owned);
        let title = track.track_title().map(ToOwned::to_owned);
        let album_artist = track.album_artist().map(ToOwned::to_owned);
        let album_title = track.album_title().map(ToOwned::to_owned);
        let album_subtitle = track.album_subtitle().map(ToOwned::to_owned);
        let copyright = track.copyright.clone();
        let advisory_rating = track.advisory_rating;
        let genres = genre_labels(&track.tags)
            .into_iter()
            .map(ToOwned::to_owned)
            .collect();
        let tags = track
            .tags
            .plain
            .iter()
            .filter_map(|tag| tag.label.as_ref())
            .map(|label| label.as_str().to_owned())
            .collect();
        let grouping = concat_faceted_track_tag_labels(
            track,
            FACET_ID_GROUPING,
            MULTI_VALUED_TAG_LABEL_SEPARATOR,
        );
        let comment = concat_faceted_track_tag_labels(
            track,
            FACET_ID_COMMENT,
            MULTI_VALUED_TAG_LABEL_SEPARATOR,
        );
        let dates = track
            .recorded_at
            .as_ref()
            .into_iter()
            .chain(track.released_at.as_ref())
            .chain(track.released_orig_at.as_ref());
        let year_min = dates.clone().map(DateOrDateTime::year).min();
        let year_max = dates.map(DateOrDateTime::year).max();
        let year = match (year_min, year_max) {
            (Some(min), Some(max)) => Some(TrackYear { min, max }),
            (None, None) => None,
            _ => unreachable!(),
        };
        let bpm = track.metrics.tempo_bpm;
        let key = track.metrics.key_signature;
        let artwork_thumbnail_texture = track
            .media_source
            .artwork
            .as_ref()
            .and_then(|artwork| {
                let default_color = match track.color {
                    Some(aoide::util::color::Color::Rgb(rgb_color)) => Some(rgb_color),
                    _ => None,
                };
                artwork_thumbnail_image(artwork, default_color)
            })
            .map_or_else(
                || artwork_thumbnail_placeholder_texture(ctx),
                // TODO: Only load the texture once for each distinct image -> hash the image data.
                |image| load_artwork_thumbnail_texture(ctx, image),
            );
        Self {
            entity_uid,
            content_url,
            is_synchronized,
            artist,
            title,
            album_artist,
            album_title,
            album_subtitle,
            copyright,
            advisory_rating,
            grouping,
            comment,
            genres,
            tags,
            year,
            bpm,
            key,
            artwork_thumbnail_texture,
        }
    }
}

/// The tempo rounded to an integer value for display.
#[must_use]
pub fn rounded_bpm(bpm: Option<TempoBpm>) -> Option<u16> {
    bpm.and_then(|bpm| {
        let value = bpm.value().round();
        if value > 0.0 && value < f64::from(u16::MAX) {
            Some(value as u16)
        } else {
            None
        }
    })
}

/// The properties of a track for displaying it in a single line.
///
/// Formatted as `Artist - Title [Album by Album Artist] {BPM Key}`.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrackLabel<'a> {
    pub title: Option<&'a str>,
    pub artist: Option<&'a str>,
    pub album_title: Option<&'a str>,
    pub album_artist: Option<&'a str>,
    pub bpm: Option<TempoBpm>,
    pub key: Option<KeySignature>,
}

impl<'a> TrackLabel<'a> {
    #[must_use]
    pub fn from_track(track: &'a aoide::Track) -> Self {
        Self {
            title: track.track_title(),
            artist: track.track_artist(),
            album_title: track.album_title(),
            album_artist: track.album_artist(),
            bpm: track.metrics.tempo_bpm,
            key: track.metrics.key_signature,
        }
    }

    #[must_use]
    pub fn from_item(item: &'a TrackListItem) -> Self {
        Self {
            title: item.title.as_deref(),
            artist: item.artist.as_deref(),
            album_title: item.album_title.as_deref(),
            album_artist: item.album_artist.as_deref(),
            bpm: item.bpm,
            key: item.key,
        }
    }
}

impl fmt::Display for TrackLabel<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            title,
            artist,
            album_title,
            album_artist,
            bpm,
            key,
        } = *self;
        let title = title.unwrap_or("Untitled");
        match (artist, album_title, album_artist) {
            (Some(artist), Some(album_title), Some(album_artist)) => {
                if artist == album_artist {
                    write!(f, "{artist} - {title} [{album_title}]")?;
                } else {
                    write!(f, "{artist} - {title} [{album_title} by {album_artist}]")?;
                }
            }
            (None, Some(album_title), Some(album_artist)) => {
                write!(f, "{title} [{album_title} by {album_artist}]")?;
            }
            (Some(artist), Some(album_title), None) => {
                write!(f, "{artist} - {title} [{album_title}]")?;
            }
            (Some(artist), None, _) => {
                write!(f, "{artist} - {title}")?;
            }
            (None, Some(album_title), None) => {
                write!(f, "{title} [{album_title}]")?;
            }
            (None, None, _) => {
                f.write_str(title)?;
            }
        }
        let key = key.map_or_default(|key| key.code().as_lancelot_str());
        match (rounded_bpm(bpm), key.is_empty()) {
            (Some(bpm), true) => write!(f, " {{{bpm}}}"),
            (Some(bpm), false) => write!(f, " {{{bpm} {key}}}"),
            (None, false) => write!(f, " {{{key}}}"),
            (None, true) => Ok(()),
        }
    }
}

#[expect(clippy::missing_fields_in_debug)]
impl fmt::Debug for TrackListItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrackListItem")
            .field("entity_uid", &self.entity_uid)
            .field(
                "artwork_thumbnail_texture",
                &self.artwork_thumbnail_texture.id(),
            )
            .finish()
    }
}

fn load_artwork_thumbnail_texture(ctx: &Context, image: ColorImage) -> TextureHandle {
    ctx.load_texture(
        "", // anonymous
        image,
        TextureOptions::LINEAR,
    )
}

/// A single, transparent texture that is shared by all tracks without artwork.
fn artwork_thumbnail_placeholder_texture(ctx: &Context) -> TextureHandle {
    let id = Id::unique("artwork-thumbnail-placeholder");
    if let Some(texture) = ctx.data(|data| data.get_temp(id)) {
        return texture;
    }
    // The context must not be locked while loading the texture. If multiple
    // threads get here at the same time, the last texture is shared.
    let texture = load_artwork_thumbnail_texture(ctx, artwork_thumbnail_image_placeholder());
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

/// Returns `None` if the track has no labels for this facet.
#[must_use]
fn concat_faceted_track_tag_labels(
    track: &aoide::Track,
    facet_id: &FacetId,
    separator: &str,
) -> Option<String> {
    let labels = track
        .tags
        .facet_tags(facet_id)
        .filter_map(|tag| tag.label.as_ref())
        .map(aoide::tag::Label::as_str)
        .collect::<Vec<_>>();
    (!labels.is_empty()).then(|| labels.join(separator))
}

#[cfg(test)]
mod tests {
    use aoide::music::tempo::TempoBpm;

    use super::TrackLabel;

    #[test]
    fn track_label() {
        let label = TrackLabel {
            title: Some("Title"),
            artist: Some("Artist"),
            album_title: Some("Album"),
            album_artist: Some("Artist"),
            ..Default::default()
        };
        assert_eq!("Artist - Title [Album]", label.to_string());
        let label = TrackLabel {
            album_artist: Some("Various"),
            bpm: Some(TempoBpm::new(127.6)),
            ..label
        };
        assert_eq!("Artist - Title [Album by Various] {128}", label.to_string());
        assert_eq!("Untitled", TrackLabel::default().to_string());
    }
}

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    borrow::Cow,
    fmt,
    io::{Read, Seek},
    ops::Not as _,
};

use lofty::{
    config::ParseOptions,
    file::{AudioFile as _, FileType, TaggedFile, TaggedFileExt as _},
    picture::{MimeType, Picture, PictureType},
    probe::Probe,
    properties::FileProperties,
    tag::{Accessor as _, ItemKey, ItemValue, MergeTag, SplitTag, Tag, TagItem, TagType},
};
use nonicle::{Canonical, CanonicalizeInto as _};
use semval::prelude::*;

use aoide_core::{
    PlainTag, TagFacetId, TagsMap,
    audio::{
        BitrateBpsValue, ChannelFlags, Channels, DurationMs,
        channel::ChannelCount,
        signal::{BitrateBps, SampleRateHz},
    },
    media::{
        MediaDigest,
        artwork::{
            ApicType, Artwork, ArtworkImage, EditEmbeddedArtworkImage,
            EditOtherEmbeddedArtworkImages, EmbeddedArtwork, LoadedArtworkPicture,
            RemoveEmbeddedArtworkImage, ReplaceEmbeddedArtworkImage, load_artwork_picture,
            try_ingest_embedded_artwork_image,
        },
        content::{AudioContentMetadata, ContentMetadata, ContentMetadataFlags},
    },
    music::tempo::TempoBpm,
    track::{
        AdvisoryRating, Track,
        actor::{Actor, Kind as ActorKind, Role as ActorRole},
        album::Kind as AlbumKind,
        index::Index,
        metric::{Metrics, MetricsFlags},
        tag::{
            FACET_ID_COMMENT, FACET_ID_DESCRIPTION, FACET_ID_GENRE, FACET_ID_GROUPING,
            FACET_ID_ISRC, FACET_ID_MBID_ARTIST, FACET_ID_MBID_RECORDING, FACET_ID_MBID_RELEASE,
            FACET_ID_MBID_RELEASE_ARTIST, FACET_ID_MBID_RELEASE_GROUP, FACET_ID_MBID_TRACK,
            FACET_ID_MBID_WORK, FACET_ID_MOOD, FACET_ID_XID,
        },
        title::{Kind as TitleKind, Title, Titles},
    },
    util::{clock::DateOrDateTime, string::trimmed_non_empty_from},
};
#[cfg(feature = "gigtag")]
use aoide_core::{Tags, tag::FacetedTags};

use crate::{
    Error, Result,
    io::{
        export::{ExportTrackConfig, ExportTrackFlags, FilteredActorNames},
        import::{ImportTrackConfig, ImportTrackFlags, Importer, TrackScope},
    },
    util::{
        FormattedTempoBpm, TempoBpmFormat, format_valid_replay_gain, format_validated_tempo_bpm,
        ingest_title_from, key_signature_as_str, push_next_actor, tag::TagMappingConfig,
    },
};

pub(crate) mod aiff;

pub(crate) mod flac;

pub(crate) mod id3v2;

pub(crate) mod mp4;

pub(crate) mod mpeg;

pub(crate) mod ogg;

pub(crate) mod vorbis;

const ENCODER_FIELD_SEPARATOR: &str = "|";

/// All facets that could be stored as native file tags.
const DEFAULT_FILE_TAG_MAPPING: [(&TagFacetId, ItemKey); 14] = [
    (FACET_ID_COMMENT, ItemKey::Comment),
    (FACET_ID_DESCRIPTION, ItemKey::Description),
    (FACET_ID_GENRE, ItemKey::Genre),
    (FACET_ID_GROUPING, ItemKey::ContentGroup),
    (FACET_ID_ISRC, ItemKey::Isrc),
    (FACET_ID_MBID_ARTIST, ItemKey::MusicBrainzArtistId),
    (FACET_ID_MBID_RECORDING, ItemKey::MusicBrainzRecordingId),
    (FACET_ID_MBID_RELEASE, ItemKey::MusicBrainzReleaseId),
    (
        FACET_ID_MBID_RELEASE_ARTIST,
        ItemKey::MusicBrainzReleaseArtistId,
    ),
    (
        FACET_ID_MBID_RELEASE_GROUP,
        ItemKey::MusicBrainzReleaseGroupId,
    ),
    (FACET_ID_MBID_TRACK, ItemKey::MusicBrainzTrackId),
    (FACET_ID_MBID_WORK, ItemKey::MusicBrainzWorkId),
    (FACET_ID_MOOD, ItemKey::Mood),
    (FACET_ID_XID, ItemKey::AppleXid),
];

/// All track actors that could be stored as native file tags.
///
/// The entries of each role must be contiguous, starting with the
/// summary actor.
const TRACK_ACTOR_MAPPING: [(ItemKey, ActorKind, ActorRole); 16] = [
    (ItemKey::TrackArtist, ActorKind::Summary, ActorRole::Artist),
    (
        ItemKey::TrackArtists,
        ActorKind::Individual,
        ActorRole::Artist,
    ),
    (
        ItemKey::TrackArtistSortOrder,
        ActorKind::Sorting,
        ActorRole::Artist,
    ),
    (ItemKey::Arranger, ActorKind::Summary, ActorRole::Arranger),
    (ItemKey::Composer, ActorKind::Summary, ActorRole::Composer),
    (
        ItemKey::ComposerSortOrder,
        ActorKind::Sorting,
        ActorRole::Composer,
    ),
    (ItemKey::Conductor, ActorKind::Summary, ActorRole::Conductor),
    (ItemKey::Director, ActorKind::Summary, ActorRole::Director),
    (ItemKey::Engineer, ActorKind::Summary, ActorRole::Engineer),
    (ItemKey::MixDj, ActorKind::Summary, ActorRole::MixDj),
    (
        ItemKey::MixEngineer,
        ActorKind::Summary,
        ActorRole::MixEngineer,
    ),
    (ItemKey::Lyricist, ActorKind::Summary, ActorRole::Lyricist),
    (ItemKey::Performer, ActorKind::Summary, ActorRole::Performer),
    (ItemKey::Producer, ActorKind::Summary, ActorRole::Producer),
    (ItemKey::Remixer, ActorKind::Summary, ActorRole::Remixer),
    (ItemKey::Writer, ActorKind::Summary, ActorRole::Writer),
];

/// All album actors that could be stored as native file tags.
///
/// See also: [`TRACK_ACTOR_MAPPING`]
const ALBUM_ACTOR_MAPPING: [(ItemKey, ActorKind, ActorRole); 3] = [
    (ItemKey::AlbumArtist, ActorKind::Summary, ActorRole::Artist),
    (
        ItemKey::AlbumArtists,
        ActorKind::Individual,
        ActorRole::Artist,
    ),
    (
        ItemKey::AlbumArtistSortOrder,
        ActorKind::Sorting,
        ActorRole::Artist,
    ),
];

#[cfg(feature = "gigtag")]
fn file_tag_facets_without(
    excluded_facet_id: &TagFacetId,
) -> impl Iterator<Item = &TagFacetId> + Clone + '_ {
    DEFAULT_FILE_TAG_MAPPING
        .iter()
        .map(|(facet_id, _)| *facet_id)
        .filter(move |facet_id| *facet_id != excluded_facet_id)
}

/// Encode all tags that could not be stored as native file tags as gig tags
/// into the given facet.
#[cfg(feature = "gigtag")]
pub fn encode_gig_tags(
    tags: Canonical<Tags<'static>>,
    facet_id: &TagFacetId,
) -> std::result::Result<Canonical<Tags<'static>>, fmt::Error> {
    let mut tags_map = TagsMap::from(tags.untie());
    let mut encoded_tags = tags_map.remove(facet_id).map_or_default(|(_, tags)| tags);
    let mut remaining_tags = tags_map.canonicalize_into().untie();
    let mut facets = remaining_tags.split_off_faceted_tags(
        &file_tag_facets_without(facet_id),
        DEFAULT_FILE_TAG_MAPPING.len(),
    );
    crate::util::gigtag::export_and_encode_tags_into(
        Canonical::tie(remaining_tags).as_canonical_ref(),
        &mut encoded_tags,
    )?;
    facets.push(FacetedTags {
        facet_id: facet_id.clone(),
        tags: encoded_tags,
    });
    let tags = Tags {
        facets,
        plain: Default::default(),
    };
    Ok(tags.canonicalize_into())
}

/// Options for importing metadata from a file.
pub(crate) fn import_options(file_type: FileType, flags: ImportTrackFlags) -> ParseOptions {
    // Avoid reading pictures that are not imported.
    //
    // Exception: Without the pictures lofty considers FLAC files with only
    // pictures but no Vorbis Comments as untagged.
    let read_cover_art = file_type == FileType::Flac
        || flags.contains(ImportTrackFlags::METADATA | ImportTrackFlags::METADATA_EMBEDDED_ARTWORK);
    ParseOptions::new().read_cover_art(read_cover_art)
}

/// Options for reading the existing metadata of a file before exporting.
pub(crate) fn export_options() -> ParseOptions {
    // The audio properties are not needed.
    ParseOptions::new().read_properties(false)
}

/// Options for guessing the file type with [`lofty::probe::Probe`].
pub(crate) fn probe_options() -> ParseOptions {
    // Workaround for <https://github.com/Serial-ATA/lofty-rs/issues/260>
    ParseOptions::new().max_junk_bytes(usize::MAX)
}

fn import_audio_content_from_file_properties(properties: &FileProperties) -> AudioContentMetadata {
    let bitrate = properties
        .audio_bitrate()
        .map(|kbps| BitrateBps::new(BitrateBpsValue::from(kbps) * 1000.0))
        .filter(IsValid::is_valid);
    let channel_count = properties
        .channels()
        .map(|count| ChannelCount::new(count.into()));
    let channel_flags = properties
        .channel_mask()
        .map(|mask| ChannelFlags::from_bits_truncate(mask.bits()));
    let channels = Channels::try_from_flags_or_count(channel_flags, channel_count);
    let duration_ms = properties.duration().as_secs_f64() * 1000.0;
    let duration = Some(DurationMs::new(duration_ms)).filter(IsValid::is_valid);
    let sample_rate = properties
        .sample_rate()
        .map(|hz| SampleRateHz::new(hz.into()))
        .filter(IsValid::is_valid);
    AudioContentMetadata {
        bitrate,
        channels,
        duration,
        sample_rate,
        encoder: None,
        loudness: None,
    }
}

pub(crate) fn take_primary_or_first_tag(tagged_file: &mut TaggedFile) -> Option<Tag> {
    if let Some(tag) = tagged_file.remove(tagged_file.primary_tag_type()) {
        return Some(tag);
    }
    let first_tag_type = tagged_file.first_tag().map(Tag::tag_type)?;
    tagged_file.remove(first_tag_type)
}

fn apic_type_from_picture_type(picture_type: PictureType) -> Option<ApicType> {
    if matches!(picture_type, PictureType::Undefined(_)) {
        return None;
    }
    // Both lofty and aoide use the ID3v2 APIC picture type codes.
    let apic_type = ApicType::from_repr(picture_type.as_u8());
    if apic_type.is_none() {
        // non-exhaustive enum
        log::error!("Unhandled picture type: {picture_type:?}");
    }
    apic_type
}

fn picture_type_from_apic_type(apic_type: ApicType) -> PictureType {
    // Both lofty and aoide use the ID3v2 APIC picture type codes.
    PictureType::from_u8(apic_type as u8)
}

/// The content types (MIME essences) that are accepted for each file type.
///
/// Includes common, non-standard aliases. Unsupported file types accept
/// no content types.
#[must_use]
pub(crate) const fn accepted_content_types(file_type: FileType) -> &'static [&'static str] {
    match file_type {
        FileType::Aiff => &["audio/aiff", "audio/x-aiff"],
        FileType::Flac => &["audio/flac", "audio/x-flac"],
        FileType::Mp4 => &["audio/m4a", "audio/x-m4a", "audio/mp4", "video/mp4"],
        FileType::Mpeg => &["audio/mpeg", "audio/mp3"],
        // Ogg Opus files use the content type of the container (RFC 7845).
        FileType::Opus => &["audio/ogg", "audio/opus"],
        FileType::Vorbis => &["audio/ogg"],
        _ => &[],
    }
}

/// Ensure that the content type of the track is accepted for the file type.
pub(crate) fn ensure_content_type(track: &Track, file_type: FileType) -> Result<()> {
    let content_type = &track.media_source.content.r#type;
    if accepted_content_types(file_type).contains(&content_type.essence_str()) {
        Ok(())
    } else {
        Err(Error::UnsupportedContentType(content_type.clone()))
    }
}

#[must_use]
pub(crate) fn find_embedded_artwork_image(tag: &Tag) -> Option<(ApicType, &str, &[u8])> {
    const PREFERRED_PICTURE_TYPES: [PictureType; 4] = [
        PictureType::CoverFront,
        PictureType::Media,
        PictureType::Leaflet,
        PictureType::Other,
    ];
    let pictures = tag.pictures();
    PREFERRED_PICTURE_TYPES
        .iter()
        .flat_map(|pic_type| pictures.iter().filter(move |p| p.pic_type() == *pic_type))
        // otherwise take the first picture that could be parsed
        .chain(pictures)
        .find_map(|p| {
            let mime_type = p.mime_type()?.as_str();
            let apic_type = apic_type_from_picture_type(p.pic_type()).unwrap_or(ApicType::Other);
            Some((apic_type, mime_type, p.data()))
        })
}

/// Load the embedded artwork image that would be imported.
///
/// Returns `None` if the file does not contain any artwork.
pub fn load_embedded_artwork_picture<R>(reader: R) -> Result<Option<LoadedArtworkPicture>>
where
    R: Read + Seek,
{
    let mut tagged_file = Probe::new(reader)
        .options(probe_options().read_properties(false))
        .guess_file_type()?
        .read()?;
    let Some(tag) = take_primary_or_first_tag(&mut tagged_file) else {
        return Ok(None);
    };
    let Some((_, media_type, image_data)) = find_embedded_artwork_image(&tag) else {
        return Ok(None);
    };
    let loaded = load_artwork_picture(image_data, None, Some(media_type))?;
    Ok(Some(loaded))
}

/// Reuse the previously imported artwork if the embedded image is unchanged.
///
/// Decoding and scaling the image is expensive. If the digest of the image
/// data, the APIC type, and the media type all match the old artwork then
/// ingesting the image again would yield the same result.
fn reuse_unchanged_embedded_artwork(
    old_artwork: Option<&Artwork>,
    apic_type: ApicType,
    mime_type: &str,
    image_data: &[u8],
    media_digest: &mut MediaDigest,
) -> Option<Artwork> {
    let Some(Artwork::Embedded(EmbeddedArtwork { image: old_image })) = old_artwork else {
        return None;
    };
    if old_image.apic_type != apic_type || old_image.data_size != image_data.len() as u64 {
        return None;
    }
    // The media type of the old artwork is either parsed from the same hint
    // or guessed from the image data if parsing failed. Only reuse it in the
    // former case to avoid any deviation.
    if mime_type.parse::<mime::Mime>().ok()? != old_image.media_type {
        return None;
    }
    // Digests are not available if disabled.
    let digest = media_digest
        .digest_content_data(image_data)
        .finalize_reset()?;
    if old_image.digest != Some(digest) {
        return None;
    }
    old_artwork.cloned()
}

pub(crate) fn import_embedded_artwork(
    importer: &mut Importer,
    tag: &Tag,
    old_artwork: Option<&Artwork>,
    mut media_digest: MediaDigest,
) -> Artwork {
    if let Some((apic_type, mime_type, image_data)) = find_embedded_artwork_image(tag) {
        if let Some(artwork) = reuse_unchanged_embedded_artwork(
            old_artwork,
            apic_type,
            mime_type,
            image_data,
            &mut media_digest,
        ) {
            log::debug!("Reusing unchanged embedded artwork");
            return artwork;
        }
        let (artwork, _, issues) = try_ingest_embedded_artwork_image(
            apic_type,
            image_data,
            None,
            Some(mime_type),
            &mut media_digest,
        );
        for issue in issues {
            importer.add_issue(issue);
        }
        artwork
    } else {
        Artwork::Missing
    }
}

pub(crate) fn import_tagged_file_into_track(
    importer: &mut Importer,
    config: &ImportTrackConfig,
    mut tagged_file: TaggedFile,
    track: &mut Track,
) {
    let tag = take_primary_or_first_tag(&mut tagged_file);
    if let Some(tag) = tag {
        log::debug!(
            "Importing track metadata from {tag_type:?} tag in {file_type:?} file \
             \"{content_path}\": {tag_items:?}",
            tag_type = tag.tag_type(),
            file_type = tagged_file.file_type(),
            content_path = track.media_source.content.link.path,
            tag_items = tag.items().collect::<Vec<_>>(),
        );
        let file_properties = tagged_file.properties();
        import_file_tag_into_track(importer, config, file_properties, tag, track);
    } else {
        log::debug!(
            "Importing only audio properties from untagged {file_type:?} file \"{content_path}\"",
            file_type = tagged_file.file_type(),
            content_path = track.media_source.content.link.path,
        );
        import_audio_content_into_track(importer, tagged_file.properties(), None, track);
    }
}

// Compatibility hacks for mapping ItemKey::ContentGroup and ItemKey::Work
#[derive(Debug)]
struct Compatibility {
    primary_content_group: ItemKey,
    secondary_content_group: Option<ItemKey>,
    primary_work: ItemKey,
    secondary_work: Option<ItemKey>,
}

impl Compatibility {
    const fn import(tage_type: TagType, flags: ImportTrackFlags) -> Self {
        Self::new(
            tage_type,
            flags.contains(ImportTrackFlags::COMPATIBILITY_ID3V2_APPLE_GRP1),
        )
    }

    const fn export(tage_type: TagType, flags: ExportTrackFlags) -> Self {
        Self::new(
            tage_type,
            flags.contains(ExportTrackFlags::COMPATIBILITY_ID3V2_APPLE_GRP1),
        )
    }

    const fn new(tage_type: TagType, apple_grp1: bool) -> Self {
        let primary_content_group;
        let secondary_content_group;
        let primary_work;
        let secondary_work;
        if matches!(tage_type, TagType::Id3v2) {
            primary_content_group = ItemKey::AppleId3v2ContentGroup; // GRP1
            primary_work = ItemKey::Work; // TXXX:WORK
            if apple_grp1 {
                secondary_content_group = None;
                secondary_work = Some(ItemKey::ContentGroup); // TIT1
            } else {
                secondary_content_group = Some(ItemKey::ContentGroup); // TIT1
                secondary_work = None;
            }
        } else {
            primary_content_group = ItemKey::ContentGroup;
            secondary_content_group = None;
            primary_work = ItemKey::Work;
            secondary_work = None;
        }
        Self {
            primary_content_group,
            secondary_content_group,
            primary_work,
            secondary_work,
        }
    }

    #[must_use]
    fn primary_item_key(&self, item_key: ItemKey) -> ItemKey {
        let Compatibility {
            primary_content_group,
            secondary_content_group,
            primary_work,
            secondary_work,
        } = self;
        if let Some(secondary_content_group) = secondary_content_group
            && *secondary_content_group == item_key
        {
            return *primary_content_group;
        }
        if let Some(secondary_work) = secondary_work
            && *secondary_work == item_key
        {
            return *primary_work;
        }
        item_key
    }
}

fn try_parse_boolean_flag(input: &str) -> Option<bool> {
    let input = input.trim();
    input
        .parse::<u8>()
        .ok()
        .and_then(|value| match value {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        })
        .or_else(|| {
            // Fallback: Parse "true" or "false" as boolean
            input.to_ascii_lowercase().parse::<bool>().ok()
        })
}

fn tag_take_strings(tag: &mut Tag, key: ItemKey) -> impl Iterator<Item = String> + '_ {
    // Retain all items with a non-empty description.
    tag.take_filter(key, |item| item.description().is_empty())
        .filter_map(|item| item.into_value().into_string())
}

fn take_title(tag: &mut Tag, key: ItemKey, kind: TitleKind) -> Option<Title> {
    tag_take_strings(tag, key).find_map(|name| ingest_title_from(name, kind))
}

fn take_actors(tag: &mut Tag, mapping: &[(ItemKey, ActorKind, ActorRole)]) -> Vec<Actor> {
    let mut actors = Vec::with_capacity(8);
    for (key, kind, role) in mapping {
        for name in tag_take_strings(tag, *key) {
            push_next_actor(&mut actors, name, *kind, *role);
        }
    }
    actors
}

fn take_non_empty_string(tag: &mut Tag, key: ItemKey) -> Option<String> {
    tag_take_strings(tag, key)
        .find_map(trimmed_non_empty_from)
        .map(Cow::into_owned)
}

fn take_date(importer: &mut Importer, tag: &mut Tag, key: ItemKey) -> Option<DateOrDateTime> {
    tag_take_strings(tag, key).find_map(|input| importer.import_year_tag_from_field(key, &input))
}

/// Replace a value and log if an existing, non-default value changes.
fn replace_value<T>(what: &str, old: &mut T, new: T)
where
    T: Default + PartialEq + fmt::Debug,
{
    if *old != T::default() && *old != new {
        log::debug!("Replacing {what}: {old:?} -> {new:?}");
    }
    *old = new;
}

fn replace_tempo_bpm(metrics: &mut Metrics, new_tempo_bpm: TempoBpm, is_integer: bool) {
    if let Some(old_tempo_bpm) = metrics.tempo_bpm
        && old_tempo_bpm != new_tempo_bpm
    {
        log::debug!("Replacing tempo: {old_tempo_bpm} -> {new_tempo_bpm}");
    }
    metrics.tempo_bpm = Some(new_tempo_bpm);
    metrics
        .flags
        .set(MetricsFlags::TEMPO_BPM_INTEGER, is_integer);
}

/// Import the audio properties of the file and the related, optional tag items
fn import_audio_content_into_track(
    importer: &mut Importer,
    file_properties: &FileProperties,
    tag: Option<&Tag>,
    track: &mut Track,
) {
    if !track
        .media_source
        .content
        .metadata_flags
        .update(ContentMetadataFlags::UNRELIABLE)
    {
        return;
    }
    let mut audio_content = import_audio_content_from_file_properties(file_properties);
    if let Some(tag) = tag {
        // Import the remaining audio content properties
        debug_assert!(audio_content.encoder.is_none());
        let encoder_info: Vec<_> = [
            tag.get_string(ItemKey::EncodedBy),
            tag.get_string(ItemKey::EncoderSoftware),
            tag.get_string(ItemKey::EncoderSettings),
        ]
        .into_iter()
        .flatten()
        .collect();
        audio_content.encoder = encoder_info
            .is_empty()
            .not()
            .then(|| encoder_info.join(ENCODER_FIELD_SEPARATOR));
        debug_assert!(audio_content.loudness.is_none());
        audio_content.loudness = tag
            .get_string(ItemKey::ReplayGainTrackGain)
            .and_then(|input| importer.import_loudness_from_replay_gain(input));
    }
    let new_metadata = ContentMetadata::Audio(audio_content);
    let old_metadata = &mut track.media_source.content.metadata;
    if *old_metadata != new_metadata {
        log::debug!("Updating content metadata: {old_metadata:?} -> {new_metadata:?}");
    }
    *old_metadata = new_metadata;
}

#[expect(clippy::too_many_lines)] // TODO
pub(crate) fn import_file_tag_into_track(
    importer: &mut Importer,
    config: &ImportTrackConfig,
    file_properties: &FileProperties,
    mut tag: Tag,
    track: &mut Track,
) {
    import_audio_content_into_track(importer, file_properties, Some(&tag), track);

    if !config.flags.contains(ImportTrackFlags::METADATA) {
        log::debug!("Skipping import of metadata");
        return;
    }

    let compatibility = Compatibility::import(tag.tag_type(), config.flags);

    // Musical metrics: tempo (bpm)
    let mut tempo_bpm_strings = tag_take_strings(&mut tag, ItemKey::Bpm)
        .map(|input| (false, input))
        .collect::<Vec<_>>();
    tempo_bpm_strings
        .extend(tag_take_strings(&mut tag, ItemKey::IntegerBpm).map(|input| (true, input)));
    for (is_integer, imported_tempo_bpm) in
        tempo_bpm_strings
            .into_iter()
            .filter_map(|(is_integer, input)| {
                importer.import_tempo_bpm(&input).map(|bpm| {
                    // The file might still contain a fractional value even if the tag
                    // is supposed to contain only an integer value!
                    let is_integer = is_integer && bpm.is_integer();
                    (is_integer, bpm)
                })
            })
    {
        if is_integer
            && track.metrics.tempo_bpm.is_some()
            && !track
                .metrics
                .flags
                .contains(MetricsFlags::TEMPO_BPM_INTEGER)
        {
            // Preserve the existing fractional bpm and do not overwrite it with
            // the imprecise integer value. Instead continue and try to import
            // a more precise, fractional bpm from another tag field.
            continue;
        }
        replace_tempo_bpm(&mut track.metrics, imported_tempo_bpm.into(), is_integer);
        if !is_integer {
            // Abort after importing the first fractional bpm
            break;
        }
        // Continue and try to import a more precise, fractional bpm.
    }

    // Musical metrics: key signature
    let new_key_signature = tag_take_strings(&mut tag, ItemKey::InitialKey)
        .find_map(|input| importer.import_key_signature(&input));
    if let Some(old_key_signature) = track.metrics.key_signature {
        if let Some(new_key_signature) = new_key_signature {
            if old_key_signature != new_key_signature {
                log::debug!("Replacing key signature: {old_key_signature} -> {new_key_signature}");
            }
        } else {
            log::debug!("Removing key signature: {old_key_signature}");
        }
    }
    track.metrics.key_signature = new_key_signature;

    // Track titles
    let mut track_titles = Vec::with_capacity(4);
    for (key, kind) in [
        (ItemKey::TrackTitle, TitleKind::Main),
        (ItemKey::TrackTitleSortOrder, TitleKind::Sorting),
        (ItemKey::TrackSubtitle, TitleKind::Sub),
        (ItemKey::Movement, TitleKind::Movement),
    ] {
        track_titles.extend(take_title(&mut tag, key, kind));
    }
    track_titles.extend(
        take_title(&mut tag, compatibility.primary_work, TitleKind::Work).or_else(|| {
            compatibility
                .secondary_work
                .and_then(|secondary_work| take_title(&mut tag, secondary_work, TitleKind::Work))
        }),
    );
    replace_value(
        "track titles",
        &mut track.titles,
        importer.finish_import_of_titles(TrackScope::Track, track_titles),
    );

    // Track actors
    let track_actors = take_actors(&mut tag, &TRACK_ACTOR_MAPPING);
    replace_value(
        "track actors",
        &mut track.actors,
        importer.finish_import_of_actors(TrackScope::Track, track_actors),
    );

    let mut album = std::mem::take(&mut track.album).untie();

    // Album titles
    let mut album_titles = Vec::with_capacity(3);
    for (key, kind) in [
        (ItemKey::AlbumTitle, TitleKind::Main),
        (ItemKey::SetSubtitle, TitleKind::Sub),
        (ItemKey::AlbumTitleSortOrder, TitleKind::Sorting),
    ] {
        album_titles.extend(take_title(&mut tag, key, kind));
    }
    replace_value(
        "album titles",
        &mut album.titles,
        importer.finish_import_of_titles(TrackScope::Album, album_titles),
    );

    // Album actors
    let album_actors = take_actors(&mut tag, &ALBUM_ACTOR_MAPPING);
    replace_value(
        "album actors",
        &mut album.actors,
        importer.finish_import_of_actors(TrackScope::Album, album_actors),
    );

    if let Some(item) = tag.take(ItemKey::FlagCompilation).next() {
        if let Some(kind) =
            item.value()
                .text()
                .and_then(try_parse_boolean_flag)
                .map(|compilation| {
                    if compilation {
                        AlbumKind::Compilation
                    } else {
                        AlbumKind::NoCompilation
                    }
                })
        {
            album.kind = Some(kind);
        } else {
            importer.add_issue(format!("Unexpected compilation flag item: {item:?}"));
        }
    }

    track.album = Canonical::tie(album);

    replace_value(
        "copyright",
        &mut track.copyright,
        take_non_empty_string(&mut tag, ItemKey::CopyrightMessage),
    );
    replace_value(
        "publisher",
        &mut track.publisher,
        take_non_empty_string(&mut tag, ItemKey::Label)
            .or_else(|| take_non_empty_string(&mut tag, ItemKey::Publisher)),
    );

    // Index pairs
    // Import both values consistently if any of them is available!
    // TODO: Verify u32 -> u16 conversions
    replace_value(
        "track index",
        &mut track.indexes.track,
        Index {
            number: tag.track().and_then(|number| number.try_into().ok()),
            total: tag.track_total().and_then(|total| total.try_into().ok()),
        },
    );
    replace_value(
        "disc index",
        &mut track.indexes.disc,
        Index {
            number: tag.disk().and_then(|number| number.try_into().ok()),
            total: tag.disk_total().and_then(|total| total.try_into().ok()),
        },
    );
    replace_value(
        "movement index",
        &mut track.indexes.movement,
        Index {
            number: tag
                .get_strings(ItemKey::MovementNumber)
                .find_map(|number| number.parse().ok()),
            total: tag
                .get_strings(ItemKey::MovementTotal)
                .find_map(|total| total.parse().ok()),
        },
    );

    replace_value(
        "recorded at",
        &mut track.recorded_at,
        take_date(importer, &mut tag, ItemKey::RecordingDate)
            .or_else(|| take_date(importer, &mut tag, ItemKey::Year)),
    );
    replace_value(
        "released at",
        &mut track.released_at,
        take_date(importer, &mut tag, ItemKey::ReleaseDate),
    );
    replace_value(
        "original released at",
        &mut track.released_orig_at,
        take_date(importer, &mut tag, ItemKey::OriginalReleaseDate),
    );

    replace_value(
        "advisory rating",
        &mut track.advisory_rating,
        tag_take_strings(&mut tag, ItemKey::ParentalAdvisory)
            .find_map(|input| input.parse::<u8>().ok().and_then(AdvisoryRating::from_repr)),
    );

    let mut tags_map: TagsMap<'static> = Default::default();

    // Grouping tags
    debug_assert!(tags_map.find(FACET_ID_GROUPING).is_none());
    importer.import_faceted_tags_from_label_values(
        &mut tags_map,
        &config.faceted_tag_mapping,
        FACET_ID_GROUPING,
        tag_take_strings(&mut tag, compatibility.primary_content_group).map(Into::into),
    );
    if let Some(secondary_content_group) = compatibility.secondary_content_group
        && tags_map.find(FACET_ID_GROUPING).is_none()
    {
        importer.import_faceted_tags_from_label_values(
            &mut tags_map,
            &config.faceted_tag_mapping,
            FACET_ID_GROUPING,
            tag_take_strings(&mut tag, secondary_content_group).map(Into::into),
        );
    }

    // Import gig tags from raw grouping tags before any other tags.
    #[cfg(feature = "gigtag")]
    if config.flags.contains(ImportTrackFlags::GIGTAGS_CGRP) {
        crate::util::gigtag::decode_faceted_tags(&mut tags_map, FACET_ID_GROUPING);
    }

    // Comment tag
    importer.import_faceted_tags_from_label_values(
        &mut tags_map,
        &config.faceted_tag_mapping,
        FACET_ID_COMMENT,
        tag_take_strings(&mut tag, ItemKey::Comment).map(Into::into),
    );

    // Import additional gig tags from the raw comment tag.
    #[cfg(feature = "gigtag")]
    if config.flags.contains(ImportTrackFlags::GIGTAGS_COMM) {
        crate::util::gigtag::decode_faceted_tags(&mut tags_map, FACET_ID_COMMENT);
    }

    // Remaining tags
    for (facet_id, item_key) in DEFAULT_FILE_TAG_MAPPING {
        if *facet_id == *FACET_ID_GROUPING || *facet_id == *FACET_ID_COMMENT {
            // Already imported (see above).
            continue;
        }
        importer.import_faceted_tags_from_label_values(
            &mut tags_map,
            &config.faceted_tag_mapping,
            facet_id,
            tag_take_strings(&mut tag, item_key).map(Into::into),
        );
    }

    replace_value("tags", &mut track.tags, tags_map.canonicalize_into());

    // Artwork
    if config
        .flags
        .contains(ImportTrackFlags::METADATA_EMBEDDED_ARTWORK)
    {
        let new_artwork = import_embedded_artwork(
            importer,
            &tag,
            track.media_source.artwork.as_ref(),
            config.flags.new_artwork_digest(),
        );
        if let Some(old_artwork) = &track.media_source.artwork
            && *old_artwork != new_artwork
        {
            log::debug!("Replacing artwork: {old_artwork:?} -> {new_artwork:?}");
        }
        track.media_source.artwork = Some(new_artwork);
    } else {
        log::debug!("Skipping import of embedded artwork");
    }
}

#[cfg(feature = "serato-markers")]
pub(crate) fn import_serato_tags(track: &mut Track, serato_tags: &triseratops::tag::TagContainer) {
    replace_value(
        "cues from Serato tags",
        &mut track.cues,
        crate::util::serato::import_cues(serato_tags),
    );
    replace_value(
        "color from Serato tags",
        &mut track.color,
        crate::util::serato::import_track_color(serato_tags),
    );
}

/// Insert or replace the text of an item or remove it if no text is given.
fn export_text(tag: &mut Tag, item_key: ItemKey, text: Option<String>) {
    if let Some(text) = text {
        tag.insert_text(item_key, text);
    } else {
        tag.remove_key(item_key);
    }
}

/// Replace all items with one item per text.
fn export_texts(tag: &mut Tag, item_key: ItemKey, texts: impl IntoIterator<Item = String>) {
    tag.remove_key(item_key);
    for text in texts {
        let pushed = tag.push(TagItem::new(item_key, ItemValue::Text(text)));
        if !pushed {
            // Unsupported key
            break;
        }
    }
}

fn export_titles(tag: &mut Tag, item_key: ItemKey, titles: &[Title], kind: TitleKind) {
    export_texts(
        tag,
        item_key,
        Titles::filter_kind(titles, kind).map(|title| title.name.clone()),
    );
}

fn export_actors(tag: &mut Tag, mapping: &[(ItemKey, ActorKind, ActorRole)], actors: &[Actor]) {
    for (item_key, kind, role) in mapping {
        match FilteredActorNames::filter(actors.iter(), *role, *kind) {
            None => tag.remove_key(*item_key),
            Some(FilteredActorNames::Summary(name) | FilteredActorNames::Sorting(name)) => {
                tag.insert_text(*item_key, name.to_owned());
            }
            Some(FilteredActorNames::Individual(names)) => {
                export_texts(tag, *item_key, names.into_iter().map(ToOwned::to_owned));
            }
        }
    }
}

/// Restore the original order of tags.
///
/// Canonical tags are ordered by label. The order of tags with multiple
/// values that have been imported or edited is encoded by their descending
/// scores. Tags with equal scores remain in their current order.
fn sort_tags_by_descending_score(tags: &mut [PlainTag<'static>]) {
    tags.sort_by(|lhs, rhs| rhs.score.value().total_cmp(&lhs.score.value()));
}

fn export_faceted_tags(
    tag: &mut Tag,
    item_key: ItemKey,
    config: Option<&TagMappingConfig>,
    tags: impl IntoIterator<Item = PlainTag<'static>>,
) {
    if let Some(config) = config {
        let joined_labels = config.join_labels(
            tags.into_iter()
                .filter_map(|PlainTag { label, score: _ }| label.map(Into::into)),
        );
        if let Some(joined_labels) = joined_labels {
            let inserted = tag.insert_text(item_key, joined_labels.into_owned());
            debug_assert!(inserted);
        } else {
            tag.remove_key(item_key);
        }
    } else {
        export_texts(
            tag,
            item_key,
            tags.into_iter()
                .filter_map(|PlainTag { label, score: _ }| label)
                .map(|label| Cow::from(label).into_owned()),
        );
    }
}

fn split_export_merge_track_to_tag<T>(
    tag_repr: T,
    config: &ExportTrackConfig,
    track: &mut Track,
    edit_embedded_artwork_image: Option<EditEmbeddedArtworkImage>,
) -> <T::Remainder as MergeTag>::Merged
where
    T: SplitTag,
{
    // Split the generic tag contents from the underlying representation.
    // The remainder will remain untouched while modifying the generic tag.
    let (tag_remainder, mut tag) = tag_repr.split_tag();
    // Export the metadata of the given track into the generic tag, i.e.
    // add, modify, or delete items and pictures accordingly.
    export_track_to_tag(&mut tag, config, track, edit_embedded_artwork_image);
    #[cfg(feature = "serato-markers")]
    if config.flags.contains(ExportTrackFlags::SERATO_MARKERS) {
        log::warn!("TODO: Export Serato markers");
    }
    // Merge the generic tag contents back into the remainder of the underlying
    // representation.
    // Depending on `T` some post-processing might be required in the outer context
    // to update contents in `tag_repr` that are not (yet) supported by the generic
    // `lofty::Tag` representation.
    tag_remainder.merge_tag(tag)
}

#[expect(clippy::too_many_lines)] // TODO
pub(crate) fn export_track_to_tag(
    tag: &mut Tag,
    config: &ExportTrackConfig,
    track: &mut Track,
    edit_embedded_artwork_image: Option<EditEmbeddedArtworkImage>,
) {
    // Audio properties
    match &track.media_source.content.metadata {
        ContentMetadata::Audio(audio) => {
            export_text(
                tag,
                ItemKey::ReplayGainTrackGain,
                audio.loudness.and_then(format_valid_replay_gain),
            );
            // The encoder is a read-only property.
        }
    }

    let compatibility = Compatibility::export(tag.tag_type(), config.flags);
    // Prevent inconsistencies by removing ambiguous keys.
    if let Some(secondary_content_group) = compatibility.secondary_content_group {
        tag.remove_key(secondary_content_group);
    }
    if let Some(secondary_work) = compatibility.secondary_work {
        tag.remove_key(secondary_work);
    }

    // Music: Tempo/Bpm
    // Write both the non-fractional and the fractional Bpm value. Depending on the tag
    // format either one or both of them will be written.
    let integer_bpm =
        format_validated_tempo_bpm(&mut track.metrics.tempo_bpm, TempoBpmFormat::Integer);
    export_text(tag, ItemKey::IntegerBpm, integer_bpm.map(Into::into));
    let float_bpm = format_validated_tempo_bpm(&mut track.metrics.tempo_bpm, TempoBpmFormat::Float);
    if matches!(float_bpm, Some(FormattedTempoBpm::Fractional(_))) {
        // Reset non-fractional flag if the actual bpm is fractional.
        track.metrics.flags.remove(MetricsFlags::TEMPO_BPM_INTEGER);
    }
    export_text(tag, ItemKey::Bpm, float_bpm.map(Into::into));

    // Music: Key
    export_text(
        tag,
        ItemKey::InitialKey,
        track
            .metrics
            .key_signature
            .map(|key_signature| key_signature_as_str(key_signature).to_owned()),
    );

    // Track titles
    export_text(
        tag,
        ItemKey::TrackTitle,
        Titles::main_title(track.titles.iter()).map(|title| title.name.clone()),
    );
    export_text(
        tag,
        ItemKey::TrackTitleSortOrder,
        Titles::sort_title(track.titles.iter()).map(|title| title.name.clone()),
    );
    for (item_key, kind) in [
        (ItemKey::TrackSubtitle, TitleKind::Sub),
        (ItemKey::Movement, TitleKind::Movement),
        (compatibility.primary_work, TitleKind::Work),
    ] {
        export_titles(tag, item_key, &track.titles, kind);
    }

    // Track actors
    export_actors(tag, &TRACK_ACTOR_MAPPING, &track.actors);

    // Album
    export_text(
        tag,
        ItemKey::AlbumTitle,
        Titles::main_title(track.album.titles.iter()).map(|title| title.name.clone()),
    );
    export_text(
        tag,
        ItemKey::AlbumTitleSortOrder,
        Titles::sort_title(track.album.titles.iter()).map(|title| title.name.clone()),
    );
    export_titles(
        tag,
        ItemKey::SetSubtitle,
        &track.album.titles,
        TitleKind::Sub,
    );
    export_actors(tag, &ALBUM_ACTOR_MAPPING, &track.album.actors);
    let compilation = track.album.kind.map(|kind| match kind {
        AlbumKind::NoCompilation | AlbumKind::Album | AlbumKind::Single => "0",
        AlbumKind::Compilation => "1",
    });
    export_text(
        tag,
        ItemKey::FlagCompilation,
        compilation.map(ToOwned::to_owned),
    );

    if let Some(publisher) = &track.publisher {
        tag.insert_text(ItemKey::Label, publisher.clone());
    } else {
        tag.remove_key(ItemKey::Label);
        // Also used as a fallback during import.
        tag.remove_key(ItemKey::Publisher);
    }
    export_text(tag, ItemKey::CopyrightMessage, track.copyright.clone());

    // Index pairs
    for (item_key, index) in [
        (ItemKey::TrackNumber, track.indexes.track.number),
        (ItemKey::TrackTotal, track.indexes.track.total),
        (ItemKey::DiscNumber, track.indexes.disc.number),
        (ItemKey::DiscTotal, track.indexes.disc.total),
        (ItemKey::MovementNumber, track.indexes.movement.number),
        (ItemKey::MovementTotal, track.indexes.movement.total),
    ] {
        export_text(tag, item_key, index.map(|index| index.to_string()));
    }

    if let Some(recorded_at) = &track.recorded_at {
        // Modify ItemKey::Year before ItemKey::RecordingDate
        // because they may end up in the same tag field. The
        // year number should not overwrite the more specific
        // time stamp if available.
        let year = recorded_at.year();
        if year >= 0 {
            tag.insert_text(ItemKey::Year, year.to_string());
        } else {
            tag.remove_key(ItemKey::Year);
        }
        let recorded_at_text = recorded_at.to_string();
        tag.insert_text(ItemKey::RecordingDate, recorded_at_text);
    } else {
        tag.remove_key(ItemKey::Year);
        tag.remove_key(ItemKey::RecordingDate);
    }
    export_text(
        tag,
        ItemKey::ReleaseDate,
        track.released_at.as_ref().map(ToString::to_string),
    );
    export_text(
        tag,
        ItemKey::OriginalReleaseDate,
        track.released_orig_at.as_ref().map(ToString::to_string),
    );

    {
        let mut tags_map = TagsMap::from(track.tags.clone().untie());

        for (facet_id, item_key) in DEFAULT_FILE_TAG_MAPPING {
            #[cfg(feature = "gigtag")]
            if config.encode_gigtags.as_ref() == Some(facet_id) {
                // Defer until later (see below).
                continue;
            }
            let item_key = compatibility.primary_item_key(item_key);
            let mut tags = tags_map.remove(facet_id).map_or_default(|(_, tags)| tags);
            sort_tags_by_descending_score(&mut tags);
            export_faceted_tags(
                tag,
                item_key,
                config.faceted_tag_mapping.get(facet_id.as_str()),
                tags,
            );
        }

        #[cfg(feature = "gigtag")]
        if let Some(facet_id) = &config.encode_gigtags {
            if let Some((_, item_key)) = DEFAULT_FILE_TAG_MAPPING
                .iter()
                .find(|(file_tag_id, _)| *file_tag_id == facet_id)
            {
                let mut tags = tags_map.remove(facet_id).map_or_default(|(_, tags)| tags);
                sort_tags_by_descending_score(&mut tags);
                let remaining_tags = tags_map.canonicalize_into();
                if let Err(err) = crate::util::gigtag::export_and_encode_tags_into(
                    remaining_tags.as_canonical_ref(),
                    &mut tags,
                ) {
                    log::error!("Failed to export gig tags: {err}");
                }
                export_faceted_tags(
                    tag,
                    compatibility.primary_item_key(*item_key),
                    config.faceted_tag_mapping.get(facet_id.as_str()),
                    tags,
                );
            } else {
                log::error!("Cannot export gig tags through facet \"{facet_id}\": no file tag");
            }
        }
    }

    // Advisory rating
    export_text(
        tag,
        ItemKey::ParentalAdvisory,
        track
            .advisory_rating
            .map(|advisory_rating| (advisory_rating as u8).to_string()),
    );

    if let Some(edit_embedded_artwork_image) = edit_embedded_artwork_image {
        match edit_embedded_artwork_image {
            EditEmbeddedArtworkImage::Replace(replace_embedded_artwork_image) => {
                let ReplaceEmbeddedArtworkImage {
                    artwork_image,
                    image_data,
                    others,
                } = replace_embedded_artwork_image;
                let ArtworkImage {
                    apic_type,
                    media_type,
                    ..
                } = &artwork_image;
                let pic_type = picture_type_from_apic_type(*apic_type);
                let mime_type = match media_type.essence_str() {
                    "image/bmp" => MimeType::Bmp,
                    "image/gif" => MimeType::Gif,
                    "image/jpeg" => MimeType::Jpeg,
                    "image/png" => MimeType::Png,
                    "image/tiff" => MimeType::Tiff,
                    _ => MimeType::Unknown(media_type.to_string()),
                };
                track.media_source.artwork = Some(Artwork::Embedded(EmbeddedArtwork {
                    image: artwork_image,
                }));
                let picture = Picture::unchecked(image_data)
                    .pic_type(pic_type)
                    .mime_type(mime_type)
                    .build();
                match others {
                    EditOtherEmbeddedArtworkImages::Keep => {
                        tag.remove_picture_type(pic_type);
                    }
                    EditOtherEmbeddedArtworkImages::Remove => {
                        while !tag.pictures().is_empty() {
                            tag.remove_picture(tag.pictures().len() - 1);
                        }
                    }
                }
                tag.push_picture(picture);
            }
            EditEmbeddedArtworkImage::Remove(remove_embedded_artwork_image) => {
                let RemoveEmbeddedArtworkImage { apic_type, others } =
                    remove_embedded_artwork_image;
                let pic_type = picture_type_from_apic_type(apic_type);
                match others {
                    EditOtherEmbeddedArtworkImages::Keep => {
                        tag.remove_picture_type(pic_type);
                        if matches!(track.media_source.artwork, Some(Artwork::Embedded(EmbeddedArtwork { image: ArtworkImage { apic_type: old_apic_type, .. } })) if old_apic_type == apic_type)
                        {
                            track.media_source.artwork = None;
                        }
                    }
                    EditOtherEmbeddedArtworkImages::Remove => {
                        while !tag.pictures().is_empty() {
                            tag.remove_picture(tag.pictures().len() - 1);
                        }
                        if matches!(track.media_source.artwork, Some(Artwork::Embedded(_))) {
                            track.media_source.artwork = None;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

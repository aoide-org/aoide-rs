// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use lofty::id3::v2::Id3v2Tag;

use aoide_core::{media::artwork::EditEmbeddedArtworkImage, track::Track};

use crate::{
    io::{
        export::ExportTrackConfig,
        import::{ImportTrackConfig, ImportTrackFlags, ImportedTempoBpm, Importer},
    },
    util::format_validated_tempo_bpm,
};

const TXXX_BPM_DESCRIPTION: &str = "BPM";

#[derive(Debug, Default)]
pub(super) struct Import {
    float_bpm: Option<ImportedTempoBpm>,

    #[cfg(feature = "serato-markers")]
    serato_tags: Option<triseratops::tag::TagContainer>,
}

impl Import {
    /// Extract custom metadata that is not supported by the generic import.
    ///
    /// Returns `None` if there is nothing to import.
    pub(super) fn build(
        importer: &mut Importer,
        config: &ImportTrackConfig,
        tag: Option<&Id3v2Tag>,
    ) -> Option<Self> {
        if !config.flags.contains(ImportTrackFlags::METADATA) {
            return None;
        }
        let tag = tag?;

        let float_bpm = tag
            .get_user_text(TXXX_BPM_DESCRIPTION)
            .and_then(|content| importer.import_tempo_bpm(content));

        #[cfg(feature = "serato-markers")]
        let serato_tags = config
            .flags
            .contains(ImportTrackFlags::SERATO_MARKERS)
            .then(|| import_serato_markers(importer, tag))
            .flatten();

        Some(Self {
            float_bpm,
            #[cfg(feature = "serato-markers")]
            serato_tags,
        })
    }

    pub(super) fn finish(self, track: &mut Track) {
        let Self {
            float_bpm,
            #[cfg(feature = "serato-markers")]
            serato_tags,
        } = self;

        if let Some(float_bpm) = float_bpm {
            // Unconditionally assume that the value is fractional.
            super::replace_tempo_bpm(&mut track.metrics, float_bpm.into(), false);
        }

        #[cfg(feature = "serato-markers")]
        if let Some(serato_tags) = &serato_tags {
            super::import_serato_tags(track, serato_tags);
        }
    }
}

#[cfg(feature = "serato-markers")]
#[must_use]
fn import_serato_markers(
    importer: &mut Importer,
    tag: &Id3v2Tag,
) -> Option<triseratops::tag::TagContainer> {
    use triseratops::tag::{Markers, Markers2, TagContainer, TagFormat, format::id3::ID3Tag};

    let mut serato_tags = TagContainer::new();
    let markers_parsed = parse_serato_frame(
        importer,
        tag,
        <Markers as ID3Tag>::ID3_TAG,
        "Serato Markers",
        |data| serato_tags.parse_markers(data, TagFormat::ID3),
    );
    let markers2_parsed = parse_serato_frame(
        importer,
        tag,
        <Markers2 as ID3Tag>::ID3_TAG,
        "Serato Markers2",
        |data| serato_tags.parse_markers(data, TagFormat::ID3),
    );
    (markers_parsed || markers2_parsed).then_some(serato_tags)
}

/// Returns `true` if the frame is present and has been parsed.
#[cfg(feature = "serato-markers")]
fn parse_serato_frame<E: std::fmt::Display>(
    importer: &mut Importer,
    tag: &Id3v2Tag,
    frame_id: &'static str,
    name: &str,
    parse: impl FnOnce(&[u8]) -> Result<(), E>,
) -> bool {
    use lofty::id3::v2::{Frame, FrameId};

    let Some(frame) = tag.get(&FrameId::Valid(frame_id.into())) else {
        return false;
    };
    let Frame::Binary(frame) = frame else {
        importer.add_issue(format!("Unexpected {name} frame: {frame:?}"));
        return false;
    };
    parse(&frame.data)
        .inspect_err(|err| importer.add_issue(format!("Failed to parse {name}: {err}")))
        .is_ok()
}

pub(crate) fn export_track_to_tag(
    tag: &mut Id3v2Tag,
    config: &ExportTrackConfig,
    track: &mut Track,
    edit_embedded_artwork_image: Option<EditEmbeddedArtworkImage>,
) {
    *tag = super::split_export_merge_track_to_tag(
        std::mem::take(tag),
        config,
        track,
        edit_embedded_artwork_image,
    );

    // Post-processing: Export custom metadata

    // Write custom frame with fractional BPM value
    if let Some(formatted) = format_validated_tempo_bpm(
        &mut track.metrics.tempo_bpm,
        crate::util::TempoBpmFormat::Float,
    ) {
        tag.insert_user_text(TXXX_BPM_DESCRIPTION.into(), formatted.into());
    } else {
        tag.remove_user_text(TXXX_BPM_DESCRIPTION);
    }
}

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
    let mut parsed = false;
    for object in encapsulated_objects(tag) {
        let Some(name) = object.descriptor.as_deref() else {
            continue;
        };
        let result = match name {
            <Markers as ID3Tag>::ID3_TAG => serato_tags.parse_markers(&object.data, TagFormat::ID3),
            <Markers2 as ID3Tag>::ID3_TAG => {
                serato_tags.parse_markers2(&object.data, TagFormat::ID3)
            }
            _ => continue,
        };
        match result {
            Ok(()) => parsed = true,
            Err(err) => importer.add_issue(format!("Failed to parse {name}: {err}")),
        }
    }
    parsed.then_some(serato_tags)
}

/// Parse all GEOB frames, skipping those that are malformed.
#[cfg(feature = "serato-markers")]
fn encapsulated_objects(
    tag: &Id3v2Tag,
) -> impl Iterator<Item = lofty::id3::v2::GeneralEncapsulatedObject<'static>> + '_ {
    use lofty::{
        config::ParsingMode,
        id3::v2::{Frame, GeneralEncapsulatedObject},
    };

    tag.into_iter().filter_map(|frame| {
        // GEOB frames are not parsed by lofty.
        let Frame::Binary(binary) = frame else {
            return None;
        };
        if frame.id().as_str() != "GEOB" {
            return None;
        }
        GeneralEncapsulatedObject::parse(&binary.data, ParsingMode::default(), frame.flags())
            .inspect_err(|err| log::debug!("Skipping malformed GEOB frame: {err}"))
            .ok()
    })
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

#[cfg(all(test, feature = "serato-markers"))]
mod tests {
    use lofty::{
        TextEncoding,
        id3::v2::{BinaryFrame, Frame, FrameId, GeneralEncapsulatedObject},
    };
    use triseratops::tag::{Markers2, format::id3::ID3Tag as _};

    use super::*;

    fn insert_encapsulated_object(tag: &mut Id3v2Tag, descriptor: &str, data: Vec<u8>) {
        let object = GeneralEncapsulatedObject::new(
            TextEncoding::Latin1,
            Some("application/octet-stream".to_owned()),
            None,
            Some(descriptor.to_owned()),
            data,
        );
        drop(tag.insert(Frame::Binary(BinaryFrame::new(
            FrameId::Valid("GEOB".into()),
            object.as_bytes(Default::default()).unwrap(),
        ))));
    }

    #[test]
    fn import_serato_markers2_from_encapsulated_object() {
        // A single cue marker, Base64-encoded and padded with zeros.
        let mut data = b"\x01\x01AQFDVUUAAAAAEQACAAAE0gDMAAAAAERyb3AAAA".to_vec();
        data.resize(470, 0);
        let mut tag = Id3v2Tag::new();
        insert_encapsulated_object(&mut tag, "Unrelated", vec![1, 2, 3]);
        insert_encapsulated_object(&mut tag, Markers2::ID3_TAG, data);

        let mut importer = Importer::new();
        let serato_tags = import_serato_markers(&mut importer, &tag).unwrap();

        assert!(importer.finish().is_empty());
        let cues = crate::util::serato::import_cues(&serato_tags);
        assert_eq!(1, cues.len());
        assert_eq!(Some(2), cues[0].slot_index);
        assert_eq!(Some("Drop"), cues[0].label.as_deref());
    }
}

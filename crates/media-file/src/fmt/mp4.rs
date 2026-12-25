// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

#[cfg(feature = "serato-markers")]
use std::borrow::Cow;

#[cfg(feature = "serato-markers")]
use lofty::mp4::{AtomData, AtomIdent};
use lofty::mp4::{Ilst, Mp4File};

use aoide_core::{media::artwork::EditEmbeddedArtworkImage, track::Track};

#[cfg(feature = "serato-markers")]
use crate::io::import::ImportTrackFlags;
use crate::io::{
    export::ExportTrackConfig,
    import::{ImportTrackConfig, Importer},
};

#[cfg(feature = "serato-markers")]
const SERATO_MARKERS_IDENT: AtomIdent<'_> = AtomIdent::Freeform {
    mean: Cow::Borrowed(<triseratops::tag::Markers as triseratops::tag::format::mp4::MP4Tag>::MP4_ATOM_FREEFORM_MEAN),
    name: Cow::Borrowed(<triseratops::tag::Markers as triseratops::tag::format::mp4::MP4Tag>::MP4_ATOM_FREEFORM_NAME),
};

#[cfg(feature = "serato-markers")]
const SERATO_MARKERS2_IDENT: AtomIdent<'_> = AtomIdent::Freeform {
    mean: Cow::Borrowed(<triseratops::tag::Markers2 as triseratops::tag::format::mp4::MP4Tag>::MP4_ATOM_FREEFORM_MEAN),
    name: Cow::Borrowed(<triseratops::tag::Markers2 as triseratops::tag::format::mp4::MP4Tag>::MP4_ATOM_FREEFORM_NAME),
};

#[cfg(feature = "serato-markers")]
#[must_use]
fn import_serato_markers(
    importer: &mut Importer,
    ilst: &Ilst,
) -> Option<triseratops::tag::TagContainer> {
    use triseratops::tag::{TagContainer, TagFormat};

    let mut serato_tags = TagContainer::new();
    let markers_parsed = parse_serato_atom(
        importer,
        ilst,
        &SERATO_MARKERS_IDENT,
        "Serato Markers",
        |data| serato_tags.parse_markers(data, TagFormat::MP4),
    );
    let markers2_parsed = parse_serato_atom(
        importer,
        ilst,
        &SERATO_MARKERS2_IDENT,
        "Serato Markers2",
        |data| serato_tags.parse_markers2(data, TagFormat::MP4),
    );
    (markers_parsed || markers2_parsed).then_some(serato_tags)
}

/// Returns `true` if the atom is present and has been parsed.
#[cfg(feature = "serato-markers")]
fn parse_serato_atom<E: std::fmt::Display>(
    importer: &mut Importer,
    ilst: &Ilst,
    ident: &AtomIdent<'_>,
    name: &str,
    parse: impl FnOnce(&[u8]) -> Result<(), E>,
) -> bool {
    let Some(data) = ilst.get(ident).and_then(|atom| atom.data().next()) else {
        return false;
    };
    let AtomData::UTF8(input) = data else {
        importer.add_issue(format!("Unexpected data for {name}: {data:?}"));
        return false;
    };
    parse(input.as_bytes())
        .inspect_err(|err| importer.add_issue(format!("Failed to parse {name}: {err}")))
        .is_ok()
}

pub(crate) fn import_file_into_track(
    importer: &mut Importer,
    config: &ImportTrackConfig,
    mp4_file: Mp4File,
    track: &mut Track,
) {
    // Pre-processing
    #[cfg(feature = "serato-markers")]
    let serato_tags = config
        .flags
        .contains(ImportTrackFlags::METADATA | ImportTrackFlags::SERATO_MARKERS)
        .then(|| mp4_file.ilst())
        .flatten()
        .and_then(|ilst| import_serato_markers(importer, ilst));

    // Import generic metadata
    let tagged_file = mp4_file.into();
    super::import_tagged_file_into_track(importer, config, tagged_file, track);

    // Post-processing
    #[cfg(feature = "serato-markers")]
    if let Some(serato_tags) = &serato_tags {
        super::import_serato_tags(track, serato_tags);
    }
}

pub(crate) fn export_track_to_tag(
    ilst: &mut Ilst,
    config: &ExportTrackConfig,
    track: &mut Track,
    edit_embedded_artwork_image: Option<EditEmbeddedArtworkImage>,
) {
    *ilst = super::split_export_merge_track_to_tag(
        std::mem::take(ilst),
        config,
        track,
        edit_embedded_artwork_image,
    );
}

pub(crate) fn export_track_to_file_ilst(
    mp4_file: &mut Mp4File,
    config: &ExportTrackConfig,
    track: &mut Track,
    edit_embedded_artwork_image: Option<EditEmbeddedArtworkImage>,
) {
    let mut ilst = mp4_file.ilst_mut().map_or_default(std::mem::take);
    export_track_to_tag(&mut ilst, config, track, edit_embedded_artwork_image);
    mp4_file.set_ilst(ilst);
}

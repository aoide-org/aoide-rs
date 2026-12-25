// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::borrow::Cow;

use gigtag::{
    Facet as _, StringTyped,
    smol_str::{SmolStr, ToSmolStr as _},
};
use nonicle::Canonical;
use semval::prelude::*;

use aoide_core::tag::{FacetId, FacetKey, FacetedTags, PlainTag, Score, ScoreValue, Tags, TagsMap};

pub type Facet = SmolStr;

pub type Label = SmolStr;

pub type PropName = SmolStr;
pub type PropValue = SmolStr;
pub type Property = gigtag::Property<PropName, PropValue>;

pub type Tag = gigtag::Tag<Facet, Label, PropName, PropValue>;
pub type DecodedTags = gigtag::DecodedTags<Facet, Label, PropName, PropValue>;

pub(crate) const SCORE_PROP_NAME: &str = "s";

fn export_valid_label(label: &aoide_core::tag::Label<'_>) -> Option<Label> {
    if !label.is_valid() {
        return None;
    }
    let label = <Label as StringTyped>::from_str(label.as_str());
    // The validity of gig tag labels is more restrictive, e.g. no leading slash.
    gigtag::Label::is_valid(&label).then_some(label)
}

fn export_facet(facet_id: &FacetId) -> Facet {
    let facet = Facet::from_str(facet_id.as_str());
    debug_assert!(facet.is_valid());
    facet
}

#[must_use]
fn try_export_plain_tag(facet: Facet, plain_tag: &PlainTag<'_>) -> Option<Tag> {
    debug_assert!((facet.is_valid()));
    let label = if let Some(label) = plain_tag.label.as_ref() {
        export_valid_label(label)?
    } else {
        Default::default()
    };
    // A default score could only be omitted if the tag has a label or a date-like facet!
    let score = (plain_tag.score != Default::default()
        || (label.is_empty() && !facet.has_date_like_suffix()))
    .then(|| Property {
        name: PropName::from_str(SCORE_PROP_NAME),
        value: plain_tag.score.value().to_smolstr(),
    });
    let tag = Tag {
        facet,
        label,
        props: score.into_iter().collect(),
    };
    debug_assert!(tag.has_facet() || tag.has_label());
    debug_assert!(tag.props().len() <= 1);
    log::debug!(
        "Exported {encoded_tag} from {plain_tag:?}",
        encoded_tag = tag.encode()
    );
    tag.is_valid().then_some(tag)
}

fn export_plain_tags<'item>(
    facet: Facet,
    iter: impl Iterator<Item = &'item PlainTag<'item>> + 'item,
) -> impl Iterator<Item = Tag> + 'item {
    iter.filter_map(move |plain_tag| {
        try_export_plain_tag(facet.clone(), plain_tag).or_else(|| {
            log::warn!("Failed to export {facet:?} {plain_tag:?}");
            None
        })
    })
}

fn export_tags(tags: Canonical<&Tags<'_>>) -> Vec<Tag> {
    let mut exported_tags = Vec::with_capacity(tags.total_count());
    exported_tags.extend(export_plain_tags(Default::default(), tags.plain.iter()));
    tags.facets
        .iter()
        .fold(exported_tags, |mut exported_tags, faceted_tags| {
            let facet = export_facet(&faceted_tags.facet_id);
            exported_tags.extend(export_plain_tags(facet, faceted_tags.tags.iter()));
            exported_tags
        })
}

pub fn update_tags_in_encoded(
    tags: Canonical<&Tags<'_>>,
    encoded: &mut Cow<'_, str>,
) -> std::fmt::Result {
    let mut exported_tags = export_tags(tags);
    if exported_tags.is_empty() {
        return Ok(());
    }
    // Preserve all gig tags that could not be imported as aoide tags,
    // thereby essentially replacing the old aoide tags (that are simply
    // discarded after decoding) with the new exported aoide tags.
    let (mut decoded_tags, _num_imported) = decode_tags_eagerly_into(encoded, None);
    decoded_tags.tags.append(&mut exported_tags);
    decoded_tags.reorder_and_dedup();
    let encoded = encoded.to_mut();
    encoded.clear();
    decoded_tags.encode_into(encoded)
}

#[expect(clippy::missing_panics_doc)] // Never panics
pub fn export_and_encode_tags_into(
    tags: Canonical<&Tags<'_>>,
    encoded_tags: &mut Vec<PlainTag<'_>>,
) -> std::fmt::Result {
    // Extend the label of a single, existing tag or append a new one.
    let PlainTag { label, score } = if encoded_tags.len() == 1 {
        encoded_tags.pop().expect("exactly one item")
    } else {
        Default::default()
    };
    let mut encoded = label.unwrap_or_default().into();
    update_tags_in_encoded(tags, &mut encoded)?;
    encoded_tags.push(PlainTag {
        label: aoide_core::tag::Label::clamp_from(encoded),
        score,
    });
    Ok(())
}

/// Encode tags as a whitespace-separated string of gig tags.
///
/// Tags that could not be exported as gig tags are skipped.
/// The result is ordered canonically and could be decoded again
/// with [`decode_tags()`], e.g. for editing tags as text.
pub fn encode_tags(tags: Canonical<&Tags<'_>>) -> Result<String, std::fmt::Error> {
    let mut decoded_tags = DecodedTags {
        tags: export_tags(tags),
        undecoded_prefix: String::new(),
    };
    decoded_tags.reorder_and_dedup();
    decoded_tags.reencode()
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid gig tags: \"{invalid}\"")]
pub struct DecodeTagsError {
    /// All remaining input that could not be decoded as tags.
    pub invalid: String,
}

/// Decode a whitespace-separated string of gig tags strictly.
///
/// In contrast to decoding gig tags from file tags all input must be
/// valid. Fails if any token could not be decoded and imported as a tag,
/// e.g. when validating user input.
///
/// The inverse of [`encode_tags()`].
pub fn decode_tags(encoded: &str) -> Result<TagsMap<'static>, DecodeTagsError> {
    let mut tags_map = TagsMap::default();
    let (decoded_tags, _num_imported) =
        decode_tags_eagerly_into(encoded.trim(), Some(&mut tags_map));
    if decoded_tags.undecoded_prefix.is_empty() && decoded_tags.tags.is_empty() {
        return Ok(tags_map);
    }
    let invalid = decoded_tags
        .reencode()
        .unwrap_or_else(|_| encoded.to_owned());
    Err(DecodeTagsError { invalid })
}

fn try_import_tag(tag: &Tag) -> Option<(FacetKey, PlainTag<'_>)> {
    let score = match &tag.props() {
        [] => Default::default(),
        [prop] => {
            // Skip non-aoide tags with unknown property names
            if prop.name().as_str() != SCORE_PROP_NAME {
                return None;
            }
            // Skip non-aoide tag if property value fails to parse
            let score_value = prop.value().parse::<ScoreValue>().ok()?;
            let score = Score::clamp_from(score_value);
            // Skip non-aoide tag if property value fails is not a valid score value
            #[expect(clippy::float_cmp)]
            if score_value != score.value() {
                return None;
            }
            score
        }
        [_, ..] => {
            // Skip non-aoide tag with multiple properties
            return None;
        }
    };
    if !(tag.has_facet() || tag.has_label()) {
        return None;
    }
    let facet_key = if tag.has_facet() {
        let facet_id_clamped = FacetId::clamp_from(tag.facet().as_str());
        let facet_id_unclamped = Some(FacetId::new_unchecked(tag.facet().to_smolstr()));
        if facet_id_clamped != facet_id_unclamped {
            // Skip non-aoide tag
            return None;
        }
        facet_id_clamped.into()
    } else {
        FacetKey::unfaceted()
    };
    let label = if tag.has_label() {
        let label_str = tag.label().as_str();
        let label = aoide_core::tag::Label::clamp_from(label_str);
        if label.as_ref().map_or("", aoide_core::tag::Label::as_str) != label_str {
            // Skip non-aoide tag
            return None;
        }
        label
    } else {
        None
    };
    let plain_tag = PlainTag { label, score };
    if !plain_tag.is_valid() {
        return None;
    }
    (facet_key, plain_tag).into()
}

fn decode_tags_eagerly_into(
    encoded: &str,
    mut tags_map: Option<&mut TagsMap<'static>>,
) -> (DecodedTags, usize) {
    let mut num_imported = 0;
    let mut decoded_tags = DecodedTags::decode_str(encoded);
    decoded_tags.tags.retain(|tag| {
        if let Some((facet_key, plain_tag)) = try_import_tag(tag) {
            log::debug!("Imported {facet_key:?} {plain_tag:?} from {tag:?}");
            if let Some(tags_map) = tags_map.as_mut() {
                tags_map.insert_one(facet_key, plain_tag.into_owned());
            }
            num_imported += 1;
            // Discard the imported tag
            false
        } else {
            log::debug!("Skipped import of {tag:?}");
            // Preserve the unknown tag
            true
        }
    });
    (decoded_tags, num_imported)
}

fn import_and_extract_tags_from_label_eagerly_into(
    label: &mut aoide_core::tag::Label<'_>,
    tags_map: Option<&mut TagsMap<'static>>,
) -> (bool, usize) {
    let (decoded_tags, num_imported) = decode_tags_eagerly_into(label.as_str(), tags_map);
    if num_imported == 0 {
        // Preserve as is
        return (true, num_imported);
    }
    // Re-encode undecoded prefix and remaining tags
    let reencoded = match decoded_tags.reencode() {
        Ok(reencoded) => reencoded,
        Err(err) => {
            // This is unexpected and should never happen
            log::error!("Failed to re-encode undecoded prefix and remaining tags: {err}");
            // Preserve everything as is (even though some tags have already been imported)
            return (true, num_imported);
        }
    };
    if let Some(remaining_label) = aoide_core::tag::Label::clamp_from(reencoded) {
        *label = remaining_label;
    } else {
        // Nothing remaining that needs to be preserved
        return (false, num_imported);
    }
    (true, num_imported)
}

#[must_use]
fn import_from_faceted_tags(mut faceted_tags: FacetedTags<'static>) -> TagsMap<'static> {
    let mut tags_map = TagsMap::default();
    faceted_tags.tags.retain_mut(|plain_tag| {
        if let Some(label) = plain_tag.label.as_mut() {
            let (retain, num_imported) =
                import_and_extract_tags_from_label_eagerly_into(label, Some(&mut tags_map));
            if retain {
                log::debug!("Imported {num_imported} tag(s) retaining {plain_tag:?}");
            } else {
                log::debug!("Imported {num_imported} tag(s)");
            }
            retain
        } else {
            true
        }
    });
    if !faceted_tags.tags.is_empty() {
        let FacetedTags { facet_id, mut tags } = faceted_tags;
        let facet_key = FacetKey::from(facet_id);
        let ingested_tags = tags_map.remove(&facet_key).map(|(_, tags)| tags);
        if let Some(mut ingested_tags) = ingested_tags
            && !ingested_tags.is_empty()
        {
            log::warn!(
                "Joining {num_undecoded} undecoded with {num_ingested} ingested tag(s) for \
                     facet \"{facet_key}\"",
                num_undecoded = tags.len(),
                num_ingested = ingested_tags.len()
            );
            tags.append(&mut ingested_tags);
        }
        tags_map.replace(facet_key, tags);
    }
    tags_map
}

/// Decode gig tags from the labels of a facet and merge them.
///
/// Labels or parts of labels that could not be decoded are preserved.
pub fn decode_faceted_tags(tags_map: &mut TagsMap<'static>, facet_id: &FacetId) {
    if let Some(faceted_tags) = tags_map.remove_faceted_tags(facet_id) {
        tags_map.merge(import_from_faceted_tags(faceted_tags));
    }
}

#[cfg(test)]
mod tests;

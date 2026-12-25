// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{borrow::Cow, collections::HashMap, ops::Deref};

use aoide_core::tag::{FacetKey, Score as TagScore, ScoreValue};

#[derive(Debug, Clone, PartialEq)]
pub struct TagMappingConfig {
    pub label_separator: String,
    pub split_score_attenuation: ScoreValue,
}

impl TagMappingConfig {
    #[must_use]
    pub fn next_score_value(&self, score: ScoreValue) -> ScoreValue {
        debug_assert!(score > TagScore::MIN.value());
        debug_assert!(self.split_score_attenuation > TagScore::MIN.value());
        score * self.split_score_attenuation
    }

    pub fn join_labels<'label>(
        &self,
        labels: impl IntoIterator<Item = Cow<'label, str>>,
    ) -> Option<Cow<'label, str>> {
        debug_assert_ne!(self.label_separator, "");
        labels
            .into_iter()
            .filter(|label| !label.is_empty())
            .reduce(|joined_labels, next_label| {
                let mut joined_labels = joined_labels.into_owned();
                joined_labels.push_str(&self.label_separator);
                joined_labels.push_str(&next_label);
                joined_labels.into()
            })
    }
}

pub type FacetedTagMappingConfigInner = HashMap<FacetKey, TagMappingConfig>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FacetedTagMappingConfig(FacetedTagMappingConfigInner);

impl FacetedTagMappingConfig {
    #[must_use]
    pub(crate) const fn new(inner: FacetedTagMappingConfigInner) -> Self {
        Self(inner)
    }
}

impl From<FacetedTagMappingConfigInner> for FacetedTagMappingConfig {
    fn from(inner: FacetedTagMappingConfigInner) -> Self {
        Self::new(inner)
    }
}

impl Deref for FacetedTagMappingConfig {
    type Target = FacetedTagMappingConfigInner;

    fn deref(&self) -> &Self::Target {
        let Self(inner) = self;
        inner
    }
}

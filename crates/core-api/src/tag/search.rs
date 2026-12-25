// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::tag::FacetKey;

use crate::filter::{FilterModifier, NumericPredicate, StringPredicate};

/// Filter by facets.
///
/// Both an empty vector or a default element inside a non-empty
/// vector match all unfaceted tags, i.e. tags without a facet.
#[derive(Clone, Debug, PartialEq)]
pub enum FacetsFilter {
    Prefix(FacetKey),
    AnyOf(Vec<FacetKey>),
    /// Not [`AnyOf`](Self::AnyOf).
    NoneOf(Vec<FacetKey>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub modifier: Option<FilterModifier>,

    pub facets: Option<FacetsFilter>,

    pub label: Option<StringPredicate<'static>>,

    pub score: Option<NumericPredicate>,
}

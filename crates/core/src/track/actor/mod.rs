// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::cmp::Ordering;

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, Anchored, Input, StartKind};
use nonicle::{CanonicalOrd, Canonicalize, IsCanonical};
use regex::{Regex, RegexBuilder};
use semval::prelude::*;
use strum::{EnumCount, EnumIter, FromRepr, IntoEnumIterator as _};

use crate::util::string::is_trimmed_non_empty;

///////////////////////////////////////////////////////////////////////
// Role
///////////////////////////////////////////////////////////////////////

#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, FromRepr, EnumCount, EnumIter,
)]
#[repr(u8)]
pub enum Role {
    #[default]
    Artist = 0,
    Arranger = 1,
    Composer = 2,
    Conductor = 3,
    MixDj = 4,
    Engineer = 5,
    Lyricist = 6,
    MixEngineer = 7,
    Performer = 8,
    Producer = 9,
    Director = 10,
    Remixer = 11,
    Writer = 12,
}

///////////////////////////////////////////////////////////////////////
// Kind
///////////////////////////////////////////////////////////////////////

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, FromRepr)]
#[repr(u8)]
pub enum Kind {
    /// Unique summary actor (mandatory).
    #[default]
    Summary = 0,
    /// Single persons or group/band names.
    ///
    /// Useful for identifying all participants by their canonical names,
    /// e.g. for credited artists.
    Individual = 1,
    /// Unique sort actor (optional).
    Sorting = 2,
}

///////////////////////////////////////////////////////////////////////
// Actor
///////////////////////////////////////////////////////////////////////

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Actor {
    pub role: Role,

    pub kind: Kind,

    pub name: String,

    /// A textual annotation for the role, e.g. the role of or
    /// the instrument played by the performer.
    pub role_notes: Option<String>,
}

impl CanonicalOrd for Actor {
    fn canonical_cmp(&self, other: &Self) -> Ordering {
        let Self {
            role: lhs_role,
            kind: lhs_kind,
            name: lhs_name,
            role_notes: _,
        } = self;
        let Self {
            role: rhs_role,
            kind: rhs_kind,
            name: rhs_name,
            role_notes: _,
        } = other;
        lhs_role
            .cmp(rhs_role)
            .then(lhs_kind.cmp(rhs_kind))
            .then(lhs_name.cmp(rhs_name))
    }
}

impl IsCanonical for Actor {
    fn is_canonical(&self) -> bool {
        true
    }
}

impl Canonicalize for Actor {
    fn canonicalize(&mut self) {
        debug_assert!(self.is_canonical());
    }
}

pub fn is_valid_actor_name(name: impl AsRef<str>) -> bool {
    is_trimmed_non_empty(name.as_ref())
}

#[derive(Copy, Clone, Debug)]
pub enum ActorInvalidity {
    Name,
}

impl Validate for Actor {
    type Invalidity = ActorInvalidity;

    fn validate(&self) -> ValidationResult<Self::Invalidity> {
        ValidationContext::new()
            .invalidate_if(!is_valid_actor_name(&self.name), Self::Invalidity::Name)
            .into()
    }
}

#[derive(Debug)]
pub struct Actors;

#[derive(Copy, Clone, Debug)]
pub enum ActorsInvalidity {
    Actor(ActorInvalidity),
    SummaryActorMissing(Role),
    SummaryActorAmbiguous(Role),
    SortActorAmbiguous(Role),
}

pub const ANY_ROLE_FILTER: Option<Role> = None;
pub const ANY_RANK_FILTER: Option<Kind> = None;

/// Number of actors per role.
#[derive(Copy, Clone, Default)]
struct ActorCounts {
    total: usize,
    summary: usize,
    sorting: usize,
}

impl Actors {
    pub fn validate<'a, I>(actors: &I) -> ValidationResult<ActorsInvalidity>
    where
        I: Iterator<Item = &'a Actor> + Clone,
    {
        let mut context = actors
            .clone()
            .fold(ValidationContext::new(), |context, actor| {
                context.validate_with(actor, ActorsInvalidity::Actor)
            });
        if context.is_valid() {
            // Count all actors in a single pass. The discriminants of all
            // roles are contiguous and start at 0.
            let mut counts = [ActorCounts::default(); Role::COUNT];
            for actor in actors.clone() {
                let counts = &mut counts[actor.role as usize];
                counts.total += 1;
                match actor.kind {
                    Kind::Summary => counts.summary += 1,
                    Kind::Individual => (),
                    Kind::Sorting => counts.sorting += 1,
                }
            }
            for (role, counts) in Role::iter().zip(counts) {
                let ActorCounts {
                    total,
                    summary,
                    sorting,
                } = counts;
                context = context
                    // Exactly one summary entry exists for each role.
                    .invalidate_if(
                        total > 0 && summary == 0,
                        ActorsInvalidity::SummaryActorMissing(role),
                    )
                    .invalidate_if(summary > 1, ActorsInvalidity::SummaryActorAmbiguous(role))
                    // At most one sorting entry exists for each role.
                    .invalidate_if(sorting > 1, ActorsInvalidity::SortActorAmbiguous(role));
            }
        }
        context.into()
    }

    pub fn filter_kind_role<'a, I>(
        actors: I,
        kind: impl Into<Option<Kind>>,
        role: impl Into<Option<Role>>,
    ) -> impl Iterator<Item = &'a Actor>
    where
        I: IntoIterator<Item = &'a Actor>,
    {
        let kind = kind.into();
        let role = role.into();
        actors.into_iter().filter(move |actor| {
            (kind == ANY_RANK_FILTER || kind == Some(actor.kind))
                && (role == ANY_ROLE_FILTER || role == Some(actor.role))
        })
    }

    #[must_use]
    fn kind_actor<'a, I>(actors: I, kind: Kind, role: Role) -> Option<&'a Actor>
    where
        I: Iterator<Item = &'a Actor> + Clone,
    {
        let mut iter = Self::filter_kind_role(actors, kind, role);
        let first = iter.next();
        debug_assert!(first.is_none() || iter.next().is_none());
        first
    }

    #[must_use]
    pub fn sort_or_summary_actor<'a, I>(actors: I, role: Role) -> Option<&'a Actor>
    where
        I: Iterator<Item = &'a Actor> + Clone,
    {
        if let Some(sort_actor) = Self::sort_actor(actors.clone(), role) {
            return Some(sort_actor);
        }
        Self::summary_actor(actors, role)
    }

    #[must_use]
    pub fn summary_actor<'a, I>(actors: I, role: Role) -> Option<&'a Actor>
    where
        I: Iterator<Item = &'a Actor> + Clone,
    {
        Self::kind_actor(actors, Kind::Summary, role)
    }

    #[must_use]
    pub fn sort_actor<'a, I>(actors: I, role: Role) -> Option<&'a Actor>
    where
        I: Iterator<Item = &'a Actor> + Clone,
    {
        Self::kind_actor(actors, Kind::Sorting, role)
    }

    /// Set, replace, or remove the summary actor of the given role.
    ///
    /// Replacing the summary actor preserves all other actors with the
    /// same role, i.e. individual and sorting actors. Removing the summary
    /// actor also removes all other actors with the same role, because
    /// a summary actor is mandatory for each role.
    ///
    /// Returns `true` if `actors` has been modified. Modified actors
    /// need to be canonicalized again.
    pub fn set_summary_actor(actors: &mut Vec<Actor>, role: Role, name: Option<String>) -> bool {
        let Some(name) = name else {
            // Remove
            let len_before = actors.len();
            actors.retain(|actor| actor.role != role);
            return actors.len() != len_before;
        };
        if let Some(summary_actor) = actors
            .iter_mut()
            .find(|actor| actor.kind == Kind::Summary && actor.role == role)
        {
            // Replace
            if summary_actor.name == name {
                // Unmodified
                return false;
            }
            summary_actor.name = name;
        } else {
            // Add
            actors.push(Actor {
                role,
                kind: Kind::Summary,
                name,
                role_notes: None,
            });
        }
        // Modified (and probably no longer canonical)
        true
    }

    pub fn collect_all_unique_actor_names<'a, I>(actors: I) -> Vec<&'a str>
    where
        I: Iterator<Item = &'a Actor> + Clone,
    {
        let mut actor_names: Vec<_> = actors.map(|actor| actor.name.as_str()).collect();
        actor_names.sort_unstable();
        actor_names.dedup();
        actor_names
    }
}

#[derive(Debug)]
pub struct ActorNamesSummarySplitter {
    name_separator_regex: Regex,
    protected_names: AhoCorasick,
}

impl ActorNamesSummarySplitter {
    /// Creates a new actor name splitter.
    ///
    /// Both `separators` and `protected_names` are case-insensitive.
    ///
    /// Space characters in are replaced by whitespace matching regexes.
    #[expect(clippy::missing_panics_doc)] // never panics
    pub fn new<'a>(
        name_separators: impl IntoIterator<Item = &'a str>,
        protected_names: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let name_separator_pattern = [
            "(",
            &name_separators
                .into_iter()
                .map(|separator| regex::escape(separator).replace(' ', "\\s+"))
                .collect::<Vec<_>>()
                .join("|"),
            ")",
        ]
        .concat();
        let name_separator_regex = RegexBuilder::new(&name_separator_pattern)
            .case_insensitive(true)
            .build()
            .unwrap();
        let protected_names = AhoCorasickBuilder::new()
            .ascii_case_insensitive(true)
            .match_kind(aho_corasick::MatchKind::LeftmostFirst)
            // Only names at the start of the remaining input are protected.
            .start_kind(StartKind::Anchored)
            .build(protected_names)
            .unwrap();
        Self {
            name_separator_regex,
            protected_names,
        }
    }

    fn split_next<'a>(&self, mut name: &'a str) -> (&'a str, Option<&'a str>) {
        let mut skipped_leading_separator = false;
        let separator_match = loop {
            let name_trimmed = name.trim_start();
            if let Some(first_match) = self
                .protected_names
                .find(Input::new(name_trimmed).anchored(Anchored::Yes))
            {
                let (first_name, rest) = name_trimmed.split_at(first_match.end());
                let rest = rest.trim_end();
                return (first_name, (!rest.is_empty()).then_some(rest));
            }
            match self.name_separator_regex.find(name) {
                Some(separator_match)
                    if separator_match.start() == 0 && !skipped_leading_separator =>
                {
                    debug_assert!(separator_match.end() > 0);
                    // Skip leading separator and try to find another
                    // protected name after the separator
                    name = &name[separator_match.end()..];
                    skipped_leading_separator = true;
                }
                separator_match => break separator_match,
            }
        };
        if let Some(separator_match) = separator_match {
            let first_name = name[..separator_match.start()].trim();
            (first_name, Some(&name[separator_match.end()..]))
        } else {
            (name.trim(), None)
        }
    }

    pub fn split_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        let mut rest = Some(name);
        std::iter::from_fn(move || {
            loop {
                let (first_name, next_rest) = self.split_next(rest?);
                rest = next_rest;
                if first_name.is_empty() {
                    continue;
                }
                break Some(first_name);
            }
        })
    }
}

///////////////////////////////////////////////////////////////////////
// Tests
///////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests;

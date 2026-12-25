// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::{CollectionUid, media::content::resolver::vfs::RemappingVfsResolver};
use aoide_core_api::{
    filter::StringPredicate,
    media::source::purge_orphaned::{Outcome, Params, Summary},
};
use aoide_repo::{
    collection::EntityRepo as CollectionRepo,
    media::source::CollectionRepo as MediaSourceCollectionRepo,
};

use crate::{Result, collection::vfs::RepoContext};

/// Purge orphaned media sources that don't belong to any track
pub fn purge_orphaned<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    params: &Params,
) -> Result<Outcome>
where
    Repo: CollectionRepo + MediaSourceCollectionRepo,
{
    let Params { root_url } = params;
    let context = RepoContext::resolve(repo, collection_uid, root_url.as_ref())?;
    let content_path_prefix = context.content_path_prefix(root_url.as_ref());
    let purged = repo.purge_orphaned_media_sources_by_content_path_predicate(
        context.collection_id,
        StringPredicate::Prefix(content_path_prefix.into()),
    )?;
    let (root_url, root_path) = context
        .resolver
        .map(RemappingVfsResolver::dismantle)
        .unzip();
    Ok(Outcome {
        root_url,
        root_path,
        summary: Summary { purged },
    })
}

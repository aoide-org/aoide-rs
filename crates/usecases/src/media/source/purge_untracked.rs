// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::CollectionUid;
use aoide_core_api::{
    filter::StringPredicate,
    media::source::purge_untracked::{Outcome, Params, Summary},
};
use aoide_repo::{
    collection::EntityRepo as CollectionRepo,
    media::source::CollectionRepo as MediaSourceCollectionRepo,
};

use crate::{Result, collection::vfs::RepoContext};

pub fn purge_untracked<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    params: &Params,
) -> Result<Outcome>
where
    Repo: CollectionRepo + MediaSourceCollectionRepo,
{
    let Params { root_url } = params;
    let (collection_id, resolver) =
        RepoContext::resolve_vfs(repo, collection_uid, root_url.as_ref())?;
    // An empty prefix matches all media sources.
    let purged = repo.purge_untracked_media_sources_by_content_path_predicate(
        collection_id,
        StringPredicate::Prefix(resolver.root_path().as_str().into()),
    )?;
    let (root_url, root_path) = resolver.dismantle();
    Ok(Outcome {
        root_url,
        root_path,
        summary: Summary { purged },
    })
}

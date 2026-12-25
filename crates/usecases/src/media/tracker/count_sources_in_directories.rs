// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::{CollectionUid, media::content::ContentPath};
use aoide_core_api::media::tracker::count_sources_in_directories::Params;
use aoide_repo::{
    collection::EntityRepo as CollectionRepo, media::tracker::Repo as MediaTrackerRepo,
};

use crate::{Result, collection::vfs::RepoContext};

pub fn count_sources_in_directories<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    params: &Params,
) -> Result<Vec<(ContentPath<'static>, usize)>>
where
    Repo: CollectionRepo + MediaTrackerRepo,
{
    let Params {
        root_url,
        filter,
        order,
        pagination,
    } = params;
    let (collection_id, resolver) =
        RepoContext::resolve_vfs(repo, collection_uid, root_url.as_ref())?;
    repo.media_tracker_count_sources_in_directories(
        collection_id,
        resolver.root_path(),
        filter,
        *order,
        pagination,
    )
    .map_err(Into::into)
}

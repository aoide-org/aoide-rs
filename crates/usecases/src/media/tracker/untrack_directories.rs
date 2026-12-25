// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::CollectionUid;
use aoide_core_api::media::tracker::untrack_directories::{Outcome, Params, PathsParam, Summary};
use aoide_repo::{
    collection::EntityRepo as CollectionRepo, media::tracker::Repo as MediaTrackerRepo,
};

use crate::{Result, collection::vfs::RepoContext};

pub fn untrack_directories<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    params: &Params,
) -> Result<Outcome>
where
    Repo: CollectionRepo + MediaTrackerRepo,
{
    let Params {
        root_url,
        paths,
        status,
    } = params;
    let (collection_id, resolver) =
        RepoContext::resolve_vfs(repo, collection_uid, root_url.as_ref())?;
    let mut untracked = 0;
    match paths {
        PathsParam::RootDirectory => {
            untracked += repo.media_tracker_untrack_directories(
                collection_id,
                resolver.root_path(),
                *status,
            )?;
        }
        PathsParam::SubDirectories(paths) => {
            for path in paths {
                untracked +=
                    repo.media_tracker_untrack_directories(collection_id, path, *status)?;
            }
        }
    }
    let (root_url, root_path) = resolver.dismantle();
    let summary = Summary { untracked };
    Ok(Outcome {
        root_url,
        root_path,
        summary,
    })
}

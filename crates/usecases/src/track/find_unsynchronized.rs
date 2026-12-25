// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::{CollectionUid, media::content::resolver::ContentPathResolver as _};
use aoide_core_api::{
    Pagination,
    filter::StringPredicate,
    track::find_unsynchronized::{Params, UnsynchronizedTrack, UnsynchronizedTrackEntity},
};
use aoide_repo::{
    collection::EntityRepo as CollectionRepo,
    track::{CollectionRepo as TrackCollectionRepo, RecordTrail},
};

use crate::{Error, Result, collection::vfs::RepoContext};

pub fn find_unsynchronized<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    params: Params,
    pagination: &Pagination,
) -> Result<Vec<UnsynchronizedTrackEntity>>
where
    Repo: CollectionRepo + TrackCollectionRepo,
{
    let Params {
        root_url,
        resolve_url_from_content_path,
        content_path_predicate,
    } = params;
    let mut content_path_predicates = Vec::with_capacity(2);
    if let Some(root_url) = &root_url {
        let context = RepoContext::resolve(repo, collection_uid, Some(root_url))?;
        let content_path_prefix = context.content_path_prefix(Some(root_url)).to_owned();
        content_path_predicates.push(StringPredicate::Prefix(content_path_prefix.into()));
    }
    content_path_predicates.extend(content_path_predicate);
    let (collection_id, resolver) = RepoContext::resolve_content_url_resolver(
        repo,
        collection_uid,
        resolve_url_from_content_path.as_ref(),
    )?;
    repo.find_unsynchronized_tracks(collection_id, pagination, &content_path_predicates)?
        .into_iter()
        .map(|(entity_header, _record_id, record_trail)| {
            let RecordTrail {
                collection_id: _,
                media_source_id: _,
                mut content_link,
                last_synchronized_rev,
            } = record_trail;
            if let Some(resolver) = &resolver {
                let url = resolver
                    .resolve_url_from_path(&content_link.path)
                    .map_err(|err| Error::Other(err.into()))?;
                content_link.path = url.to_string().into();
            }
            let track = UnsynchronizedTrack {
                content_link,
                last_synchronized_rev,
            };
            Ok(UnsynchronizedTrackEntity::new(entity_header, track))
        })
        .collect()
}

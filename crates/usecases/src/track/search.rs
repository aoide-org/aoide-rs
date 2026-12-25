// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core::{CollectionUid, track::Entity};
use aoide_core_api::{Pagination, track::search::Params};
use aoide_repo::{
    ReservableRecordCollector,
    collection::EntityRepo as CollectionRepo,
    track::{CollectionRepo as TrackCollectionRepo, RecordHeader},
};

use crate::Result;

pub fn search<Repo>(
    repo: &mut Repo,
    collection_uid: &CollectionUid,
    params: &Params,
    pagination: &Pagination,
    collector: &mut impl ReservableRecordCollector<Header = RecordHeader, Record = Entity>,
) -> Result<usize>
where
    Repo: CollectionRepo + TrackCollectionRepo,
{
    let Params {
        resolve_url_from_content_path,
        filter,
        order,
    } = params;

    #[cfg(not(target_family = "wasm"))]
    let collection_id = {
        let (collection_id, resolver) =
            crate::collection::vfs::RepoContext::resolve_content_url_resolver(
                repo,
                collection_uid,
                resolve_url_from_content_path.as_ref(),
            )?;
        if let Some(resolver) = resolver {
            let mut collector = super::vfs::ResolveUrlFromVirtualFilePathCollector {
                resolver,
                collector,
            };
            return repo
                .search_tracks(
                    collection_id,
                    pagination,
                    filter.as_ref(),
                    order,
                    &mut collector,
                )
                .map_err(Into::into);
        }
        collection_id
    };

    #[cfg(target_family = "wasm")]
    let collection_id = {
        if resolve_url_from_content_path.is_some() {
            // TODO: Support relative paths for URLs?
            log::warn!("Ignoring unsupported parameter {resolve_url_from_content_path:?}");
        }
        repo.resolve_collection_id(collection_uid)?
    };

    repo.search_tracks(collection_id, pagination, filter.as_ref(), order, collector)
        .map_err(Into::into)
}

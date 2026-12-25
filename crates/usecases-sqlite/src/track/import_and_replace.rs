// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::sync::atomic::AtomicBool;

use aoide_core::{CollectionUid, Track, media::content::ContentPath};
use aoide_repo_sqlite::DbConnection;

use crate::{RepoConnection, Result};

mod uc {
    pub(super) use aoide_usecases::track::import_and_replace::{
        Outcome, Params, import_and_replace_many_by_local_file_path,
    };
}

pub fn import_and_replace_many_by_local_file_path<InterceptImportedTrackFn>(
    connection: &mut DbConnection,
    collection_uid: &CollectionUid,
    content_path_iter: impl IntoIterator<Item = ContentPath<'static>>,
    expected_content_path_count: Option<usize>,
    params: &uc::Params,
    intercept_imported_track_fn: &InterceptImportedTrackFn,
    abort_flag: &AtomicBool,
) -> Result<uc::Outcome>
where
    InterceptImportedTrackFn: Fn(Track) -> Track,
{
    let mut repo = RepoConnection::new(connection);
    uc::import_and_replace_many_by_local_file_path(
        &mut repo,
        collection_uid,
        params,
        content_path_iter,
        expected_content_path_count,
        intercept_imported_track_fn,
        abort_flag,
    )
    .map_err(Into::into)
}

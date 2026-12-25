// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core_api_json::{
    filter::StringPredicate, track::find_unsynchronized::UnsynchronizedTrackEntity,
};

use super::*;

mod uc {
    pub(super) use aoide_core_api::track::find_unsynchronized::Params;
    pub(super) use aoide_usecases_sqlite::track::find_unsynchronized::*;
}

pub type QueryParams = super::search::QueryParams;

pub type RequestBody = Option<StringPredicate>;

pub type ResponseBody = Vec<UnsynchronizedTrackEntity>;

pub fn handle_request(
    connection: &mut DbConnection,
    collection_uid: &CollectionUid,
    query_params: QueryParams,
    request_body: RequestBody,
) -> Result<ResponseBody> {
    let DecodedQueryParams {
        resolve_url_from_content_path,
        encode_gigtags: _,
        pagination,
    } = decode_query_params(query_params)?;
    let params = uc::Params {
        root_url: None,
        resolve_url_from_content_path,
        content_path_predicate: request_body.map(Into::into),
    };
    connection
        .transaction::<_, Error, _>(|connection| {
            uc::find_unsynchronized(connection, collection_uid, params, &pagination)
                .map_err(Into::into)
        })
        .map(|v| v.into_iter().map(Into::into).collect())
}

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use aoide_core_api_json::track::search::SearchParams;
use aoide_core_json::track::Entity;

use super::*;

mod uc {
    pub(super) use aoide_core_api::track::search::Params;
    pub(super) use aoide_usecases_sqlite::track::search::search;
}

pub type QueryParams = aoide_core_api_json::track::search::QueryParams;

pub type RequestBody = SearchParams;

pub type ResponseBody = Vec<Entity>;

#[tracing::instrument(
    name = "Searching tracks",
    skip(
        connection,
    ),
    fields(
        request_id = %new_request_id(),
    )
)]
pub fn handle_request(
    connection: &mut DbConnection,
    collection_uid: &CollectionUid,
    query_params: QueryParams,
    request_body: RequestBody,
) -> Result<ResponseBody> {
    let requested_limit = query_params.limit;
    let DecodedQueryParams {
        resolve_url_from_content_path,
        encode_gigtags,
        pagination,
    } = decode_query_params(query_params)?;
    let RequestBody { filter, order } = request_body;
    let params = uc::Params {
        resolve_url_from_content_path,
        filter: filter.map(Into::into),
        order: order.into_iter().map(Into::into).collect(),
    };
    let collector_config = EntityCollectorConfig {
        capacity: requested_limit.and_then(|limit| {
            if limit > 0 {
                limit.try_into().ok()
            } else {
                None
            }
        }),
        encode_gigtags,
    };
    let mut collector = EntityCollector::new(collector_config);
    connection.transaction::<_, Error, _>(|connection| {
        uc::search(
            connection,
            collection_uid,
            &params,
            &pagination,
            &mut collector,
        )
        .map_err(Into::into)
    })?;
    Ok(collector.into())
}

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use diesel::prelude::*;

use aoide_core::{media::content::ContentPath, util::clock::UtcDateTimeMs};
use aoide_core_api::{
    Pagination,
    media::tracker::{DirTrackingStatus, DirectoriesStatus, count_sources_in_directories},
};
use aoide_repo::{
    CollectionId, MediaSourceId, RepoError, RepoResult,
    media::{DigestBytes, tracker::*},
};

use crate::{
    Connection, RowId,
    db::{
        media_source::schema::*,
        media_tracker::{
            decode_dir_tracking_status, encode_dir_tracking_status, models::*, schema::*,
        },
    },
    repo_error,
    util::{apply_pagination, sql_column_substr_prefix_eq},
};

/// Maximum number of tracked sources that are inserted with a single statement.
///
/// Limits the number of bound SQL parameters.
const INSERT_SOURCES_CHUNK_SIZE: usize = 500;

impl Repo for Connection<'_> {
    fn media_tracker_update_directories_status(
        &mut self,
        updated_at: UtcDateTimeMs,
        collection_id: CollectionId,
        path_prefix: &ContentPath<'_>,
        old_status: Option<DirTrackingStatus>,
        new_status: DirTrackingStatus,
    ) -> RepoResult<usize> {
        let target = media_tracker_directory::table
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(sql_column_substr_prefix_eq(
                "content_path",
                path_prefix.as_str(),
            ));
        let mut query = diesel::update(target)
            .set((
                media_tracker_directory::row_updated_ms.eq(updated_at.unix_timestamp_millis()),
                media_tracker_directory::status.eq(encode_dir_tracking_status(new_status)),
            ))
            .into_boxed();
        if let Some(old_status) = old_status {
            query = query
                .filter(media_tracker_directory::status.eq(encode_dir_tracking_status(old_status)));
        }
        query.execute(self.as_mut()).map_err(repo_error)
    }

    fn media_tracker_untrack_directories(
        &mut self,
        collection_id: CollectionId,
        path_prefix: &ContentPath<'_>,
        status: Option<DirTrackingStatus>,
    ) -> RepoResult<usize> {
        let target = media_tracker_directory::table
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(sql_column_substr_prefix_eq(
                "content_path",
                path_prefix.as_str(),
            ));
        let subselect = target.clone().select(media_tracker_directory::row_id);
        if let Some(status) = status {
            // Filter by status
            let status_filter =
                media_tracker_directory::status.eq(encode_dir_tracking_status(status));
            diesel::delete(media_tracker_source::table.filter(
                media_tracker_source::directory_id.eq_any(subselect.filter(status_filter)),
            ))
            .execute(self.as_mut())
            .map_err(repo_error)?;
            diesel::delete(target.filter(status_filter))
                .execute(self.as_mut())
                .map_err(repo_error)
        } else {
            // Any status
            diesel::delete(
                media_tracker_source::table
                    .filter(media_tracker_source::directory_id.eq_any(subselect)),
            )
            .execute(self.as_mut())
            .map_err(repo_error)?;
            diesel::delete(target)
                .execute(self.as_mut())
                .map_err(repo_error)
        }
    }

    fn media_tracker_update_directory_digest(
        &mut self,
        updated_at: UtcDateTimeMs,
        collection_id: CollectionId,
        content_path: &ContentPath<'_>,
        digest: &DigestBytes,
    ) -> RepoResult<DirUpdateOutcome> {
        debug_assert!(content_path.is_directory());
        // Try to mark outdated entry as current if digest is unchanged (most likely)
        let target = media_tracker_directory::table
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(media_tracker_directory::content_path.eq(content_path.as_str()))
            .filter(media_tracker_directory::digest.eq(&digest[..]))
            // Filtering by DirTrackingStatus::Outdated allows to safely trigger a rescan even
            // if entries that have previously been marked as added or modified are still
            // pending for subsequent processing, e.g. (re-)importing their metadata.
            // Those entries will finally be skipped (see below).
            .filter(
                media_tracker_directory::status
                    .eq(encode_dir_tracking_status(DirTrackingStatus::Outdated))
                    .or(media_tracker_directory::status
                        .eq(encode_dir_tracking_status(DirTrackingStatus::Orphaned))),
            );
        let query = diesel::update(target).set((
            media_tracker_directory::row_updated_ms.eq(updated_at.unix_timestamp_millis()),
            media_tracker_directory::status
                .eq(encode_dir_tracking_status(DirTrackingStatus::Current)),
        ));
        let rows_affected = query.execute(self.as_mut()).map_err(repo_error)?;
        debug_assert!(rows_affected <= 1);
        if rows_affected > 0 {
            return Ok(DirUpdateOutcome::Current);
        }
        // Try to mark existing entry (with any status) as modified if digest has changed (less likely)
        let target = media_tracker_directory::table
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(media_tracker_directory::content_path.eq(content_path.as_str()))
            .filter(media_tracker_directory::digest.ne(&digest[..]));
        let query = diesel::update(target).set((
            media_tracker_directory::row_updated_ms.eq(updated_at.unix_timestamp_millis()),
            media_tracker_directory::status
                .eq(encode_dir_tracking_status(DirTrackingStatus::Modified)),
            media_tracker_directory::digest.eq(&digest[..]),
        ));
        let rows_affected = query.execute(self.as_mut()).map_err(repo_error)?;
        debug_assert!(rows_affected <= 1);
        if rows_affected > 0 {
            return Ok(DirUpdateOutcome::Updated);
        }
        // Try to add a new entry (least likely)
        let insertable = InsertableRecord::bind(
            updated_at,
            collection_id,
            content_path.as_str(),
            DirTrackingStatus::Added,
            digest,
        );
        let query =
            diesel::insert_or_ignore_into(media_tracker_directory::table).values(&insertable);
        let rows_affected = query.execute(self.as_mut()).map_err(repo_error)?;
        debug_assert!(rows_affected <= 1);
        if rows_affected > 0 {
            return Ok(DirUpdateOutcome::Inserted);
        }
        // Skip entries that have previously been marked as either added or
        // modified if their digest didn't change.
        Ok(DirUpdateOutcome::Skipped)
    }

    fn media_tracker_replace_directory_sources(
        &mut self,
        collection_id: CollectionId,
        directory_path: &ContentPath<'_>,
        media_source_ids: &[MediaSourceId],
    ) -> RepoResult<(usize, usize)> {
        let directory_id = media_tracker_directory::table
            .select(media_tracker_directory::row_id)
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(media_tracker_directory::content_path.eq(directory_path.as_str()))
            .get_result::<RowId>(self.as_mut())
            .map_err(repo_error)?;
        let target =
            media_tracker_source::table.filter(media_tracker_source::directory_id.eq(directory_id));
        let removed = diesel::delete(target)
            .execute(self.as_mut())
            .map_err(repo_error)?;
        let mut added = 0;
        for media_source_ids in media_source_ids.chunks(INSERT_SOURCES_CHUNK_SIZE) {
            let insertables = media_source_ids
                .iter()
                .map(|media_source_id| {
                    (
                        media_tracker_source::directory_id.eq(directory_id),
                        media_tracker_source::source_id.eq(RowId::from(*media_source_id)),
                    )
                })
                .collect::<Vec<_>>();
            added += diesel::insert_into(media_tracker_source::table)
                .values(insertables)
                .execute(self.as_mut())
                .map_err(repo_error)?;
        }
        debug_assert_eq!(media_source_ids.len(), added);
        Ok((removed, added))
    }

    fn media_tracker_confirm_directory(
        &mut self,
        updated_at: UtcDateTimeMs,
        collection_id: CollectionId,
        directory_path: &ContentPath<'_>,
        digest: &DigestBytes,
    ) -> RepoResult<bool> {
        debug_assert!(directory_path.is_directory());
        let target = media_tracker_directory::table
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(media_tracker_directory::content_path.eq(directory_path.as_str()))
            .filter(media_tracker_directory::digest.eq(&digest[..]));
        let query = diesel::update(target).set((
            media_tracker_directory::row_updated_ms.eq(updated_at.unix_timestamp_millis()),
            media_tracker_directory::status
                .eq(encode_dir_tracking_status(DirTrackingStatus::Current)),
        ));
        let rows_affected = query.execute(self.as_mut()).map_err(repo_error)?;
        debug_assert!(rows_affected <= 1);
        Ok(rows_affected > 0)
    }

    fn media_tracker_load_directory_tracking_status(
        &mut self,
        collection_id: CollectionId,
        content_path: &ContentPath<'_>,
    ) -> RepoResult<DirTrackingStatus> {
        debug_assert!(content_path.is_directory());
        media_tracker_directory::table
            .select(media_tracker_directory::status)
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(media_tracker_directory::content_path.eq(content_path.as_str()))
            .get_result::<i16>(self.as_mut())
            .map_err(repo_error)
            .and_then(decode_dir_tracking_status)
    }

    fn media_tracker_aggregate_directories_tracking_status(
        &mut self,
        collection_id: CollectionId,
        path_prefix: &ContentPath<'_>,
    ) -> RepoResult<DirectoriesStatus> {
        let query = media_tracker_directory::table
            .group_by(media_tracker_directory::status)
            .select((media_tracker_directory::status, diesel::dsl::count_star()))
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(sql_column_substr_prefix_eq(
                "content_path",
                path_prefix.as_str(),
            ));
        let rows = query
            .load_iter::<(i16, i64), _>(self.as_mut())
            .map_err(repo_error)?;
        let mut aggregate_status = DirectoriesStatus::default();
        for row in rows {
            let (status, count) = row.map_err(repo_error)?;
            debug_assert!(count >= 0);
            let count = (count as u64) as usize;
            match decode_dir_tracking_status(status)? {
                DirTrackingStatus::Current => {
                    debug_assert_eq!(aggregate_status.current, 0);
                    aggregate_status.current = count;
                }
                DirTrackingStatus::Outdated => {
                    debug_assert_eq!(aggregate_status.outdated, 0);
                    aggregate_status.outdated = count;
                }
                DirTrackingStatus::Added => {
                    debug_assert_eq!(aggregate_status.added, 0);
                    aggregate_status.added = count;
                }
                DirTrackingStatus::Modified => {
                    debug_assert_eq!(aggregate_status.modified, 0);
                    aggregate_status.modified = count;
                }
                DirTrackingStatus::Orphaned => {
                    debug_assert_eq!(aggregate_status.orphaned, 0);
                    aggregate_status.orphaned = count;
                }
            }
        }
        Ok(aggregate_status)
    }

    fn media_tracker_count_sources_in_directories(
        &mut self,
        collection_id: CollectionId,
        path_prefix: &ContentPath<'_>,
        filter: &count_sources_in_directories::Filter,
        order: Option<count_sources_in_directories::Order>,
        pagination: &Pagination,
    ) -> RepoResult<Vec<(ContentPath<'static>, usize)>> {
        let mut query = media_tracker_directory::table
            .inner_join(media_tracker_source::table)
            .group_by(media_tracker_directory::row_id)
            .select((
                media_tracker_directory::content_path,
                diesel::dsl::count_star(),
            ))
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(sql_column_substr_prefix_eq(
                "content_path",
                path_prefix.as_str(),
            ))
            .into_boxed();

        // Filtering
        let count_sources_in_directories::Filter {
            min_count,
            max_count,
        } = filter;
        if let Some(Ok(min_count)) = min_count.map(i64::try_from) {
            query = query.having(diesel::dsl::count_star().ge(min_count));
        }
        if let Some(Ok(max_count)) = max_count.map(i64::try_from) {
            query = query.having(diesel::dsl::count_star().le(max_count));
        }

        // Ordering
        if let Some(order) = order {
            query = match order {
                count_sources_in_directories::Order::CountAscending => {
                    query.order_by(diesel::dsl::count_star())
                }
                count_sources_in_directories::Order::CountDescending => {
                    query.order_by(diesel::dsl::count_star().desc())
                }
                count_sources_in_directories::Order::ContentPathAscending => {
                    query.order_by(media_tracker_directory::content_path)
                }
                count_sources_in_directories::Order::ContentPathDescending => {
                    query.order_by(media_tracker_directory::content_path.desc())
                }
            }
        }

        // Pagination
        query = apply_pagination(query, pagination);

        let rows = query
            .load_iter::<(String, i64), _>(self.as_mut())
            .map_err(repo_error)?;
        rows.map(|row| {
            row.map_err(repo_error).map(|(content_path, count)| {
                let content_path = content_path.into();
                let count = usize::try_from(count).unwrap_or(usize::MAX);
                (content_path, count)
            })
        })
        .collect::<RepoResult<_>>()
    }

    fn media_tracker_load_directories_requiring_confirmation(
        &mut self,
        collection_id: CollectionId,
        path_prefix: &ContentPath<'_>,
        pagination: &Pagination,
    ) -> RepoResult<Vec<TrackedDirectory>> {
        let mut query = media_tracker_directory::table
            .filter(media_tracker_directory::collection_id.eq(RowId::from(collection_id)))
            .filter(sql_column_substr_prefix_eq(
                "content_path",
                path_prefix.as_str(),
            ))
            // Status is pending
            .filter(
                media_tracker_directory::status
                    .eq(encode_dir_tracking_status(DirTrackingStatus::Added))
                    .or(media_tracker_directory::status
                        .eq(encode_dir_tracking_status(DirTrackingStatus::Modified))),
            )
            // Oldest first then order by content path for disambiguation
            .order_by((
                media_tracker_directory::row_updated_ms,
                media_tracker_directory::content_path,
            ))
            .into_boxed();

        // Pagination
        query = apply_pagination(query, pagination);

        let rows = query
            .load_iter::<QueryableRecord, _>(self.as_mut())
            .map_err(repo_error)?;
        rows.map(|row| {
            row.map_err(repo_error)
                .and_then(|ok| ok.try_into().map_err(RepoError::Other))
        })
        .collect::<RepoResult<_>>()
    }

    fn media_tracker_relink_source(
        &mut self,
        old_source_id: MediaSourceId,
        new_source_id: MediaSourceId,
    ) -> RepoResult<bool> {
        // Drop all references to old_source_id that are obsolete and
        // could cause conflicts during the following update
        let rows_deleted = diesel::delete(
            media_tracker_source::table
                .filter(media_tracker_source::source_id.eq(RowId::from(old_source_id))),
        )
        .execute(self.as_mut())
        .map_err(repo_error)?;
        debug_assert!(rows_deleted <= 1);
        // Replace all references of new_source_id with old_source_id
        let target = media_tracker_source::table
            .filter(media_tracker_source::source_id.eq(RowId::from(new_source_id)));
        let query = diesel::update(target)
            .set(media_tracker_source::source_id.eq(RowId::from(old_source_id)));
        let rows_affected = query.execute(self.as_mut()).map_err(repo_error)?;
        debug_assert!(rows_affected <= 1);
        Ok(rows_affected > 0)
    }

    fn media_tracker_find_untracked_sources(
        &mut self,
        collection_id: CollectionId,
        path_prefix: &ContentPath<'_>,
    ) -> RepoResult<Vec<MediaSourceId>> {
        let query = media_source::table
            .select(media_source::row_id)
            .filter(media_source::collection_id.eq(RowId::from(collection_id)))
            .filter(sql_column_substr_prefix_eq(
                "media_source.content_link_path",
                path_prefix.as_str(),
            ))
            .filter(
                media_source::row_id
                    .ne_all(media_tracker_source::table.select(media_tracker_source::source_id)),
            );
        let rows = query
            .load_iter::<RowId, _>(self.as_mut())
            .map_err(repo_error)?;
        rows.map(|row| row.map_err(repo_error).map(MediaSourceId::new))
            .collect::<RepoResult<_>>()
    }

    fn media_tracker_filter_untracked_content_paths(
        &mut self,
        collection_id: CollectionId,
        mut content_paths: Vec<ContentPath<'static>>,
    ) -> RepoResult<Vec<ContentPath<'static>>> {
        /// Limits the number of bound SQL parameters.
        const CHUNK_SIZE: usize = 500;
        let mut tracked = std::collections::HashSet::new();
        for chunk in content_paths.chunks(CHUNK_SIZE) {
            debug_assert!(
                chunk
                    .iter()
                    .all(|content_path| !content_path.is_directory())
            );
            // Joining the tracked sources instead of filtering by a subselect
            // prevents SQLite from probing all combinations of both IN lists,
            // i.e. all content paths times all tracked sources.
            let rows = media_source::table
                .inner_join(media_tracker_source::table)
                .select(media_source::content_link_path)
                .filter(media_source::collection_id.eq(RowId::from(collection_id)))
                .filter(
                    media_source::content_link_path.eq_any(chunk.iter().map(ContentPath::as_str)),
                )
                .load::<String>(self.as_mut())
                .map_err(repo_error)?;
            tracked.extend(rows);
        }
        content_paths.retain(|content_path| !tracked.contains(content_path.as_str()));
        Ok(content_paths)
    }
}

///////////////////////////////////////////////////////////////////////
// Tests
///////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests;

// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use diesel::prelude::*;

use aoide_core::{
    Collection, CollectionEntity, CollectionUid, EntityRevision,
    media::content::{ContentPath, ContentPathConfig, VirtualFilePathConfig},
    util::clock::*,
};
use aoide_core_api::{
    Pagination,
    collection::{
        EntityWithSummary, LoadScope, MediaSourceSummary, PlaylistSummary, Summary, TrackSummary,
    },
};
use aoide_repo::{
    CollectionId, RepoError, RepoResult, ReservableRecordCollector,
    collection::{EntityRepo, KindFilter, MediaSourceRootUrlFilter, RecordHeader},
};

use crate::{
    Connection, RowId,
    db::{
        collection::{models::*, schema::*},
        media_source::{
            schema::*,
            select_row_id_filtered_by_collection_id as select_media_source_id_filtered_by_collection_id,
        },
        playlist::schema::*,
        track::schema::*,
    },
    ensure_single_row_affected, repo_error,
    util::{
        apply_pagination,
        entity::{decode_entity_revision, decode_record_header, encode_entity_uid},
        sql_column_is_prefix_of, sql_column_substr_prefix_eq,
    },
};

fn load_vfs_excluded_content_paths(
    db: &mut Connection<'_>,
    id: CollectionId,
) -> RepoResult<Vec<ContentPath<'static>>> {
    let query = collection_vfs::table
        .select(collection_vfs::excluded_content_path)
        .filter(collection_vfs::collection_id.eq(RowId::from(id)));
    let rows = query
        .load_iter::<String, _>(db.as_mut())
        .map_err(repo_error)?;
    rows.map(|row| row.map_err(repo_error).map(Into::into))
        .collect::<RepoResult<_>>()
}

fn purge_vfs_excluded_content_paths<'a>(
    db: &mut Connection<'_>,
    id: CollectionId,
    keep: impl IntoIterator<Item = &'a ContentPath<'a>>,
) -> RepoResult<()> {
    let target = collection_vfs::table
        .filter(collection_vfs::collection_id.eq(RowId::from(id)))
        .filter(
            collection_vfs::excluded_content_path.ne_all(keep.into_iter().map(ContentPath::as_str)),
        );
    let query = diesel::delete(target);
    let rows_affected: usize = query.execute(db.as_mut()).map_err(repo_error)?;
    log::debug!("Purged {rows_affected} VFS record(s) of collection {id:?}");
    Ok(())
}

fn restore_vfs(
    db: &mut Connection<'_>,
    id: CollectionId,
    collection: &mut Collection,
) -> RepoResult<()> {
    let ContentPathConfig::VirtualFilePath(VirtualFilePathConfig { excluded_paths, .. }) =
        &mut collection.media_source_config.content_path
    else {
        return Ok(());
    };
    debug_assert_eq!(*excluded_paths, Vec::new());
    *excluded_paths = load_vfs_excluded_content_paths(db, id)?;
    Ok(())
}

fn store_vfs(db: &mut Connection<'_>, id: CollectionId, collection: &Collection) -> RepoResult<()> {
    let ContentPathConfig::VirtualFilePath(VirtualFilePathConfig { excluded_paths, .. }) =
        &collection.media_source_config.content_path
    else {
        return purge_vfs_excluded_content_paths(db, id, std::iter::empty());
    };
    purge_vfs_excluded_content_paths(db, id, excluded_paths)?;
    for excluded_path in excluded_paths {
        let record = InsertableVfsExcludedContentPathRecord {
            collection_id: RowId::from(id),
            excluded_content_path: excluded_path.as_str(),
        };
        let query = diesel::insert_or_ignore_into(collection_vfs::table).values(&record);
        let rows_affected = query.execute(db.as_mut()).map_err(repo_error)?;
        debug_assert!(rows_affected <= 1);
    }
    Ok(())
}

impl EntityRepo for Connection<'_> {
    fn resolve_collection_entity_revision(
        &mut self,
        uid: &CollectionUid,
    ) -> RepoResult<(RecordHeader, EntityRevision)> {
        collection::table
            .select((
                collection::row_id,
                collection::row_created_ms,
                collection::row_updated_ms,
                collection::entity_rev,
            ))
            .filter(collection::entity_uid.eq(encode_entity_uid(uid).as_str()))
            .get_result::<(RowId, TimestampMillis, TimestampMillis, i64)>(self.as_mut())
            .map_err(repo_error)
            .map(|(row_id, row_created_ms, row_updated_ms, entity_rev)| {
                let header = decode_record_header(row_id, row_created_ms, row_updated_ms);
                (header, decode_entity_revision(entity_rev))
            })
    }

    fn insert_collection_entity(
        &mut self,
        created_at: UtcDateTimeMs,
        created_entity: &CollectionEntity,
    ) -> RepoResult<CollectionId> {
        let insertable = InsertableRecord::bind(created_at, created_entity);
        let id = insertable
            .insert_into(collection::table)
            .returning(collection::row_id)
            .get_result::<RowId>(self.as_mut())
            .map_err(repo_error)?
            .into();
        store_vfs(self, id, &created_entity.body)?;
        Ok(id)
    }

    fn update_collection_entity(
        &mut self,
        id: CollectionId,
        updated_at: UtcDateTimeMs,
        updated_entity: &CollectionEntity,
    ) -> RepoResult<()> {
        let updatable =
            UpdatableRecord::bind(updated_at, updated_entity.hdr.rev, &updated_entity.body);
        let target = collection::table.filter(collection::row_id.eq(RowId::from(id)));
        let query = diesel::update(target).set(&updatable);
        let rows_affected: usize = query.execute(self.as_mut()).map_err(repo_error)?;
        ensure_single_row_affected(rows_affected)?;
        store_vfs(self, id, &updated_entity.body)
    }

    fn load_collection_entity(
        &mut self,
        id: CollectionId,
    ) -> RepoResult<(RecordHeader, CollectionEntity)> {
        let (record_header, mut entity) = collection::table
            .filter(collection::row_id.eq(RowId::from(id)))
            .get_result::<QueryableRecord>(self.as_mut())
            .map_err(repo_error)
            .and_then(|record| record.try_into().map_err(RepoError::Other))?;
        restore_vfs(self, id, &mut entity.body)?;
        Ok((record_header, entity))
    }

    fn load_collection_entities(
        &mut self,
        kind_filter: Option<KindFilter<'_>>,
        media_source_root_url: Option<&MediaSourceRootUrlFilter>,
        load_scope: LoadScope,
        pagination: Option<&Pagination>,
        collector: &mut dyn ReservableRecordCollector<Header = RecordHeader, Record = EntityWithSummary>,
    ) -> RepoResult<()> {
        let mut target = collection::table
            .order_by(collection::row_updated_ms.desc())
            .into_boxed();

        // Kind
        target = match kind_filter {
            None => target,
            // Note: collection::kind.eq(None) does not match NULL!
            // <https://github.com/diesel-rs/diesel/issues/1306>
            Some(KindFilter::IsNone) => target.filter(collection::kind.is_null()),
            Some(KindFilter::Equal(kind)) => target.filter(collection::kind.eq(kind)),
            Some(KindFilter::NotEqual(kind)) => target.filter(collection::kind.ne(kind)),
        };

        // Media source root URL
        target = match media_source_root_url {
            None => target,
            Some(MediaSourceRootUrlFilter::IsNone) => {
                target.filter(collection::media_source_root_url.is_null())
            }
            Some(MediaSourceRootUrlFilter::Equal(root_url)) => {
                target.filter(collection::media_source_root_url.eq(root_url.as_str()))
            }
            Some(MediaSourceRootUrlFilter::NotEqual(root_url)) => {
                target.filter(collection::media_source_root_url.ne(root_url.as_str()))
            }
            Some(MediaSourceRootUrlFilter::Prefix(prefix_url)) => {
                target.filter(sql_column_substr_prefix_eq(
                    "collection.media_source_root_url",
                    prefix_url.as_str(),
                ))
            }
            Some(MediaSourceRootUrlFilter::PrefixOf(prefix_of_url)) => target.filter(
                sql_column_is_prefix_of("collection.media_source_root_url", prefix_of_url.as_str()),
            ),
        };

        // Pagination
        if let Some(pagination) = pagination {
            target = apply_pagination(target, pagination);
        }

        let records = target
            .load::<QueryableRecord>(self.as_mut())
            .map_err(repo_error)?;
        collector.reserve(records.len());
        for record in records {
            let (record_header, mut entity): (RecordHeader, CollectionEntity) =
                record.try_into().map_err(RepoError::Other)?;
            restore_vfs(self, record_header.id, &mut entity.body)?;
            let summary = match load_scope {
                LoadScope::Entity => None,
                LoadScope::EntityWithSummary => {
                    Some(self.load_collection_summary(record_header.id)?)
                }
            };
            collector.collect(record_header, EntityWithSummary { entity, summary });
        }
        Ok(())
    }

    fn load_collection_summary(&mut self, id: CollectionId) -> RepoResult<Summary> {
        let media_source_count = media_source::table
            .filter(media_source::collection_id.eq(RowId::from(id)))
            .count()
            .get_result::<i64>(self.as_mut())
            .map_err(repo_error)?;
        debug_assert!(media_source_count >= 0);
        let media_source_summary = MediaSourceSummary {
            total_count: media_source_count.cast_unsigned(),
        };
        let media_source_id_subselect = select_media_source_id_filtered_by_collection_id(id);
        let track_count = track::table
            .filter(track::media_source_id.eq_any(media_source_id_subselect))
            .count()
            .get_result::<i64>(self.as_mut())
            .map_err(repo_error)?;
        debug_assert!(track_count >= 0);
        let track_summary = TrackSummary {
            total_count: track_count.cast_unsigned(),
        };
        let playlist_count = playlist::table
            .filter(playlist::collection_id.eq(RowId::from(id)))
            .count()
            .get_result::<i64>(self.as_mut())
            .map_err(repo_error)?;
        debug_assert!(playlist_count >= 0);
        let playlist_summary = PlaylistSummary {
            total_count: playlist_count as u64,
        };
        Ok(Summary {
            media_sources: media_source_summary,
            tracks: track_summary,
            playlists: playlist_summary,
        })
    }

    fn purge_collection_entity(&mut self, id: CollectionId) -> RepoResult<()> {
        let target = collection::table.filter(collection::row_id.eq(RowId::from(id)));
        let query = diesel::delete(target);
        let rows_affected: usize = query.execute(self.as_mut()).map_err(repo_error)?;
        ensure_single_row_affected(rows_affected)
    }

    fn load_all_kinds(&mut self) -> RepoResult<Vec<String>> {
        collection::table
            .select(collection::kind.assume_not_null())
            .filter(collection::kind.is_not_null())
            .distinct()
            .load::<String>(self.as_mut())
            .map_err(repo_error)
    }
}

///////////////////////////////////////////////////////////////////////
// Tests
///////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests;

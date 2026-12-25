// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use anyhow::anyhow;
use semval::prelude::*;

use aoide_core::{
    Collection, CollectionEntity, CollectionUid,
    collection::EntityHeader as CollectionEntityHeader, util::clock::UtcDateTimeMs,
};
use aoide_core_api::collection::{EntityWithSummary, LoadScope};
use aoide_repo::collection::{EntityRepo, RecordHeader};

use crate::{Error, Result};

#[cfg(not(target_family = "wasm"))]
pub mod vfs;

fn validate_input(collection: &Collection) -> Result<()> {
    collection
        .validate()
        .map_err(|err| Error::Input(anyhow!("invalid collection input: {err:?}")))
}

pub fn create(repo: &mut impl EntityRepo, new_collection: Collection) -> Result<CollectionEntity> {
    validate_input(&new_collection)?;
    let header = CollectionEntityHeader::initial_random();
    let created_entity = CollectionEntity::new(header, new_collection);
    let created_at = UtcDateTimeMs::now();
    repo.insert_collection_entity(created_at, &created_entity)?;
    Ok(created_entity)
}

pub fn update(
    repo: &mut impl EntityRepo,
    hdr: CollectionEntityHeader,
    modified_collection: Collection,
) -> Result<CollectionEntity> {
    validate_input(&modified_collection)?;
    let next_hdr = hdr
        .next_rev()
        .ok_or_else(|| Error::Other(anyhow!("no next revision")))?;
    let updated_entity = CollectionEntity::new(next_hdr, modified_collection);
    let updated_at = UtcDateTimeMs::now();
    repo.update_collection_entity_revision(updated_at, &updated_entity)?;
    Ok(updated_entity)
}

pub fn load_one(
    repo: &mut impl EntityRepo,
    collection_uid: &CollectionUid,
    scope: LoadScope,
) -> Result<(RecordHeader, EntityWithSummary)> {
    let id = repo.resolve_collection_id(collection_uid)?;
    let (record_hdr, entity) = repo.load_collection_entity(id)?;
    let summary = match scope {
        LoadScope::Entity => None,
        LoadScope::EntityWithSummary => Some(repo.load_collection_summary(record_hdr.id)?),
    };
    Ok((record_hdr, EntityWithSummary { entity, summary }))
}

pub fn purge(repo: &mut impl EntityRepo, collection_uid: &CollectionUid) -> Result<()> {
    let id = repo.resolve_collection_id(collection_uid)?;
    repo.purge_collection_entity(id).map_err(Into::into)
}

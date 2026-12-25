// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use test_log::test;

use aoide_core::{
    Collection, CollectionEntity, CollectionHeader,
    collection::MediaSourceConfig,
    media::content::{ContentPathConfig, VirtualFilePathConfig},
    util::{clock::UtcDateTimeMs, url::BaseUrl},
};
use aoide_core_api::collection::LoadScope;
use aoide_repo::{
    RepoError, RepoResult,
    collection::{EntityRepo, EntityWithSummaryCollector, MediaSourceRootUrlFilter},
};

use crate::{DbConnection, repo::tests::vfs_media_source_config, tests::*};

struct Fixture {
    db: DbConnection,
}

impl Fixture {
    pub(super) fn new() -> TestResult<Self> {
        let db = establish_connection()?;
        Ok(Self { db })
    }
}

fn create_collection(
    repo: &mut dyn EntityRepo,
    collection: Collection,
) -> RepoResult<CollectionEntity> {
    let entity = CollectionEntity::new(CollectionHeader::initial_random(), collection);
    repo.insert_collection_entity(UtcDateTimeMs::now(), &entity)
        .and(Ok(entity))
}

#[test]
fn insert_collection() -> TestResult<()> {
    let mut fixture = Fixture::new()?;
    let mut db = crate::Connection::new(&mut fixture.db);

    let entity = create_collection(
        &mut db,
        Collection {
            title: "Test Collection".into(),
            notes: Some("Some personal notes".into()),
            kind: None,
            color: None,
            media_source_config: vfs_media_source_config(),
        },
    )
    .unwrap();
    println!("Created entity: {entity:?}");
    Ok(())
}

#[test]
fn update_collection() -> TestResult<()> {
    let mut fixture = Fixture::new()?;
    let mut db = crate::Connection::new(&mut fixture.db);

    let mut entity = create_collection(
        &mut db,
        Collection {
            title: "Test Collection".into(),
            notes: Some("Description".into()),
            kind: None,
            color: None,
            media_source_config: vfs_media_source_config(),
        },
    )?;
    let id = db.resolve_collection_id(&entity.hdr.uid)?;

    // Bump revision number for testing
    let outdated_rev = entity.hdr.rev;
    entity.hdr.rev = outdated_rev.next().unwrap();
    db.update_collection_entity(id, UtcDateTimeMs::now(), &entity)?;
    assert_eq!(entity, db.load_collection_entity(id)?.1);

    // Prepare update
    let mut updated_entity = entity.clone();
    updated_entity.body.title = "Retitled Collection".into();
    assert_ne!(entity, updated_entity);

    // Revision not bumped -> Conflict
    assert!(matches!(
        db.update_collection_entity_revision(UtcDateTimeMs::now(), &updated_entity),
        Err(RepoError::Conflict),
    ));
    // Unchanged
    assert_eq!(entity, db.load_collection_entity(id)?.1);

    // Revision bumped twice -> Conflict
    updated_entity.raw.hdr = updated_entity
        .raw
        .hdr
        .next_rev()
        .unwrap()
        .next_rev()
        .unwrap();
    assert!(matches!(
        db.update_collection_entity_revision(UtcDateTimeMs::now(), &updated_entity),
        Err(RepoError::Conflict),
    ));
    // Unchanged
    assert_eq!(entity, db.load_collection_entity(id)?.1);

    // Revision bumped once -> SuccessUtcDateTimeMs::now()
    updated_entity.raw.hdr = updated_entity.raw.hdr.prev_rev().unwrap();
    db.update_collection_entity_revision(UtcDateTimeMs::now(), &updated_entity)?;
    // Updated
    assert_eq!(updated_entity, db.load_collection_entity(id)?.1);

    // Revert update
    db.update_collection_entity(id, UtcDateTimeMs::now(), &entity)?;
    assert_eq!(entity, db.load_collection_entity(id)?.1);

    Ok(())
}

#[test]
fn purge_collection() -> TestResult<()> {
    let mut fixture = Fixture::new()?;
    let mut db = crate::Connection::new(&mut fixture.db);

    let entity = create_collection(
        &mut db,
        Collection {
            title: "Test Collection".into(),
            notes: None,
            kind: None,
            color: None,
            media_source_config: vfs_media_source_config(),
        },
    )
    .unwrap();
    println!("Created entity: {entity:?}");
    let uid = &entity.hdr.uid;
    let id = db.resolve_collection_id(uid)?;
    db.purge_collection_entity(id)?;
    println!("Removed entity: {uid}");
    Ok(())
}

#[test]
fn load_collections_by_media_source_root_url_prefix_of() -> TestResult<()> {
    let mut fixture = Fixture::new()?;
    let mut db = crate::Connection::new(&mut fixture.db);

    // Including an unusual root URL that must be escaped in SQL.
    for (title, root_url) in [
        ("a", "file:///a/"),
        ("ab", "file:///a/b/"),
        ("c", "file:///c/"),
        ("quote", "file:///it's/"),
    ] {
        create_collection(
            &mut db,
            Collection {
                title: title.into(),
                notes: None,
                kind: None,
                color: None,
                media_source_config: MediaSourceConfig {
                    content_path: ContentPathConfig::VirtualFilePath(VirtualFilePathConfig {
                        root_url: BaseUrl::parse_strict(root_url)?,
                        excluded_paths: Vec::new(),
                    }),
                },
            },
        )?;
    }
    // Without a root URL
    create_collection(
        &mut db,
        Collection {
            title: "none".into(),
            notes: None,
            kind: None,
            color: None,
            media_source_config: MediaSourceConfig {
                content_path: ContentPathConfig::Uri,
            },
        },
    )?;

    let mut load_titles = |url: &str| -> TestResult<Vec<String>> {
        let filter = MediaSourceRootUrlFilter::PrefixOf(BaseUrl::parse_strict(url)?);
        let mut collector = EntityWithSummaryCollector::default();
        db.load_collection_entities(None, Some(&filter), LoadScope::Entity, None, &mut collector)?;
        let mut titles = collector
            .finish()
            .into_iter()
            .map(|collected| collected.entity.raw.body.title)
            .collect::<Vec<_>>();
        titles.sort();
        Ok(titles)
    };
    assert_eq!(vec!["a", "ab"], load_titles("file:///a/b/c/")?);
    assert_eq!(vec!["a"], load_titles("file:///a/")?);
    assert_eq!(vec!["quote"], load_titles("file:///it's/x/")?);
    assert_eq!(Vec::<String>::new(), load_titles("file:///")?);
    Ok(())
}

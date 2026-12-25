// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use mime::IMAGE_JPEG;
use test_log::test;

use aoide_core::{
    Collection, CollectionEntity, CollectionHeader,
    audio::{ChannelFlags, Channels, DurationMs},
    media::{
        self,
        artwork::{
            ApicType, Artwork, ArtworkImage, ImageSize, LinkedArtwork, THUMBNAIL_HEIGHT,
            THUMBNAIL_WIDTH,
        },
        content::{
            AudioContentMetadata, ContentLink, ContentMetadataFlags, ContentPath, ContentRevision,
        },
    },
    util::{clock::OffsetDateTimeMs, color::RgbColor},
};
use aoide_repo::{CollectionId, collection::EntityRepo as _};

use super::*;
use crate::{repo::tests::vfs_media_source_config, tests::*};

struct Fixture {
    collection_id: CollectionId,
}

impl Fixture {
    fn new(db: &mut crate::Connection<'_>) -> TestResult<Self> {
        let collection = Collection {
            title: "Collection".into(),
            notes: None,
            kind: None,
            color: None,
            media_source_config: vfs_media_source_config(),
        };
        let collection_entity =
            CollectionEntity::new(CollectionHeader::initial_random(), collection);
        let created_at = UtcDateTimeMs::now();
        let collection_id = db.insert_collection_entity(created_at, &collection_entity)?;
        Ok(Self { collection_id })
    }

    fn resolve_record_ids_by_content_path_predicate(
        &self,
        db: &mut crate::Connection<'_>,
        content_path_predicate: StringPredicate<'_>,
    ) -> RepoResult<Vec<MediaSourceId>> {
        db.resolve_media_source_ids_by_content_path_predicate(
            self.collection_id,
            content_path_predicate,
        )
    }
}

#[test]
fn insert_media_source() -> anyhow::Result<()> {
    let mut db = establish_connection()?;
    let mut db = crate::Connection::new(&mut db);
    let fixture = Fixture::new(&mut db)?;

    let created_source = media::Source {
        collected_at: OffsetDateTimeMs::now_local(),
        content: media::Content {
            link: ContentLink {
                path: ContentPath::from("file:///home/test/file.mp3"),
                rev: Some(ContentRevision::new(6)),
            },
            r#type: "audio/mpeg".parse().unwrap(),
            digest: None,
            metadata_flags: Default::default(),
            metadata: AudioContentMetadata {
                duration: Some(DurationMs::new(543.0)),
                ..Default::default()
            }
            .into(),
        },
        artwork: Some(Artwork::Linked(LinkedArtwork {
            uri: "file://folder.jpg".to_owned(),
            image: ArtworkImage {
                media_type: IMAGE_JPEG,
                apic_type: ApicType::CoverFront,
                data_size: 65535,
                image_size: Some(ImageSize {
                    width: 500,
                    height: 600,
                }),
                color: Some(RgbColor::rgb(0xf0, 0xf0, 0xf0)),
                digest: Some([128; 32]),
                thumbnail: Some([127; (THUMBNAIL_WIDTH * THUMBNAIL_HEIGHT * 3) as _]),
            },
        })),
    };

    let created_at = UtcDateTimeMs::now();
    let created_header =
        db.insert_media_source(fixture.collection_id, created_at, &created_source)?;
    assert_eq!(created_at, created_header.created_at);
    assert_eq!(created_at, created_header.updated_at);

    let (loaded_header, loaded_source) = db.load_media_source(created_header.id)?;
    assert_eq!(created_header, loaded_header);
    assert_eq!(created_source, loaded_source);

    Ok(())
}

#[test]
#[expect(clippy::too_many_lines, reason = "TODO")]
fn filter_by_content_path_predicate() -> anyhow::Result<()> {
    let mut db = establish_connection()?;
    let mut db = crate::Connection::new(&mut db);
    let fixture = Fixture::new(&mut db)?;

    let collection_id = fixture.collection_id;

    let file_lowercase = media::Source {
        collected_at: OffsetDateTimeMs::now_local(),
        content: media::Content {
            link: ContentLink {
                path: ContentPath::from("file:///home/file.mp3"),
                rev: None,
            },
            r#type: "audio/mpeg".parse().unwrap(),
            digest: None,
            metadata_flags: Default::default(),
            metadata: AudioContentMetadata {
                duration: Some(DurationMs::new(1.0)),
                ..Default::default()
            }
            .into(),
        },
        artwork: Default::default(),
    };
    let header_lowercase =
        db.insert_media_source(collection_id, UtcDateTimeMs::now(), &file_lowercase)?;

    let file_uppercase = media::Source {
        collected_at: OffsetDateTimeMs::now_local(),
        content: media::Content {
            link: ContentLink {
                path: ContentPath::from("file:///Home/File.mp3"),
                rev: None,
            },
            r#type: "audio/mpeg".parse().unwrap(),
            digest: None,
            metadata_flags: ContentMetadataFlags::RELIABLE,
            metadata: AudioContentMetadata {
                duration: Some(DurationMs::new(1.0)),
                ..Default::default()
            }
            .into(),
        },
        artwork: Default::default(),
    };
    let header_uppercase =
        db.insert_media_source(collection_id, UtcDateTimeMs::now(), &file_uppercase)?;

    // Equals is case-sensitive
    assert_eq!(
        vec![header_lowercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Equals(file_lowercase.content.link.path.to_borrowed().into())
        )?
    );
    assert_eq!(
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Equals(
                file_lowercase
                    .content
                    .link
                    .path
                    .as_str()
                    .to_uppercase()
                    .into()
            )
        )?,
        Vec::new()
    );

    assert_eq!(
        vec![header_uppercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Equals(file_uppercase.content.link.path.to_borrowed().into())
        )?
    );
    assert_eq!(
        vec![header_lowercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Equals(
                file_uppercase
                    .content
                    .link
                    .path
                    .as_str()
                    .to_lowercase()
                    .into()
            )
        )?
    );

    // Prefix is case-sensitive
    assert_eq!(
        vec![header_lowercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Prefix("file:///ho".into())
        )?
    );
    assert_eq!(
        vec![header_uppercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Prefix("file:///Ho".into())
        )?
    );
    assert_eq!(
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Prefix("file:///hO".into())
        )?,
        Vec::new()
    );
    assert_eq!(
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Prefix("file:///HO".into())
        )?,
        Vec::new()
    );

    // StartsWith is case-insensitive
    assert_eq!(
        vec![header_lowercase.id, header_uppercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::StartsWith(file_lowercase.content.link.path.to_borrowed().into())
        )?
    );
    assert_eq!(
        vec![header_lowercase.id, header_uppercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::StartsWith(file_uppercase.content.link.path.to_borrowed().into())
        )?
    );
    assert_eq!(
        vec![header_lowercase.id, header_uppercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::StartsWith("file:///home".into())
        )?
    );
    assert_eq!(
        vec![header_lowercase.id, header_uppercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::StartsWith("file:///Home".into())
        )?
    );
    assert_eq!(
        vec![header_lowercase.id, header_uppercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::StartsWith("file:///".into())
        )?
    );
    assert_eq!(
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::StartsWith(
                "file:///%home".into() // LIKE wildcard in predicate string
            )
        )?,
        Vec::new()
    );
    assert_eq!(
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::StartsWith(
                "file:/\\/home".into() // backslash in predicate string
            )
        )?,
        Vec::new()
    );

    Ok(())
}

#[test]
fn filter_by_content_path_predicate_with_like_special_characters() -> anyhow::Result<()> {
    let mut db = establish_connection()?;
    let mut db = crate::Connection::new(&mut db);
    let fixture = Fixture::new(&mut db)?;

    let collection_id = fixture.collection_id;

    let new_source = |path: &str| media::Source {
        collected_at: OffsetDateTimeMs::now_local(),
        content: media::Content {
            link: ContentLink {
                path: ContentPath::from(path.to_owned()),
                rev: None,
            },
            r#type: "audio/mpeg".parse().unwrap(),
            digest: None,
            metadata_flags: Default::default(),
            metadata: AudioContentMetadata::default().into(),
        },
        artwork: Default::default(),
    };

    // Contains the LIKE wildcard, placeholder, and escape characters.
    let header_special = db.insert_media_source(
        collection_id,
        UtcDateTimeMs::now(),
        &new_source("file:///music/100%_hits/a\\b.mp3"),
    )?;
    // Would be matched if the special characters were not escaped.
    let header_plain = db.insert_media_source(
        collection_id,
        UtcDateTimeMs::now(),
        &new_source("file:///music/1000-hits/aXb.mp3"),
    )?;

    for (predicate, expected) in [
        (
            StringPredicate::StartsWith("file:///music/100%".into()),
            vec![header_special.id],
        ),
        (
            StringPredicate::StartsNotWith("file:///music/100%".into()),
            vec![header_plain.id],
        ),
        (
            StringPredicate::EndsWith("a\\b.mp3".into()),
            vec![header_special.id],
        ),
        (
            StringPredicate::EndsNotWith("a\\b.mp3".into()),
            vec![header_plain.id],
        ),
        (StringPredicate::EndsWith("a_b.mp3".into()), vec![]),
        (
            StringPredicate::Contains("%_hits".into()),
            vec![header_special.id],
        ),
        (
            StringPredicate::ContainsNot("%_hits".into()),
            vec![header_plain.id],
        ),
        (
            StringPredicate::Matches("FILE:///MUSIC/100%_HITS/A\\B.MP3".into()),
            vec![header_special.id],
        ),
        (
            StringPredicate::MatchesNot("FILE:///MUSIC/100%_HITS/A\\B.MP3".into()),
            vec![header_plain.id],
        ),
    ] {
        let debug_predicate = format!("{predicate:?}");
        assert_eq!(
            expected,
            fixture.resolve_record_ids_by_content_path_predicate(&mut db, predicate)?,
            "{debug_predicate}"
        );
    }

    Ok(())
}

#[test]
fn relocate_by_content_path() -> anyhow::Result<()> {
    let mut db = establish_connection()?;
    let mut db = crate::Connection::new(&mut db);
    let fixture = Fixture::new(&mut db)?;

    let collection_id = fixture.collection_id;

    let file_lowercase = media::Source {
        collected_at: OffsetDateTimeMs::now_local(),
        content: media::Content {
            link: ContentLink {
                path: ContentPath::from("file:///ho''me/file.mp3"),
                rev: None,
            },
            r#type: "audio/mpeg".parse().unwrap(),
            digest: None,
            metadata_flags: Default::default(),
            metadata: AudioContentMetadata {
                duration: Some(DurationMs::new(1.0)),
                ..Default::default()
            }
            .into(),
        },
        artwork: Default::default(),
    };
    let header_lowercase =
        db.insert_media_source(collection_id, UtcDateTimeMs::now(), &file_lowercase)?;

    let file_uppercase = media::Source {
        collected_at: OffsetDateTimeMs::now_local(),
        content: media::Content {
            link: ContentLink {
                path: ContentPath::from("file:///Ho''me/File.mp3"),
                rev: None,
            },
            r#type: "audio/mpeg".parse().unwrap(),
            digest: None,
            metadata_flags: ContentMetadataFlags::RELIABLE,
            metadata: AudioContentMetadata {
                duration: Some(DurationMs::new(1.0)),
                ..Default::default()
            }
            .into(),
        },
        artwork: Default::default(),
    };
    let header_uppercase =
        db.insert_media_source(collection_id, UtcDateTimeMs::now(), &file_uppercase)?;

    let updated_at = UtcDateTimeMs::now();
    let old_path_prefix = ContentPath::from("file:///ho''");
    let new_path_prefix = ContentPath::from("file:///h'o''");

    assert_eq!(
        1,
        db.relocate_media_sources_by_content_path_prefix(
            collection_id,
            updated_at,
            &old_path_prefix,
            &new_path_prefix
        )?
    );

    assert_eq!(
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Prefix(old_path_prefix.to_borrowed().into())
        )?,
        Vec::new()
    );
    assert_eq!(
        vec![header_lowercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Prefix(new_path_prefix.to_borrowed().into())
        )?
    );
    assert_eq!(
        updated_at,
        db.load_media_source(header_lowercase.id)?.0.updated_at
    );
    assert_eq!(
        vec![header_uppercase.id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Prefix("file:///Ho''".into())
        )?
    );

    Ok(())
}

fn new_media_source(path: &str, channels: Option<Channels>) -> media::Source {
    media::Source {
        collected_at: OffsetDateTimeMs::now_local(),
        content: media::Content {
            link: ContentLink {
                path: ContentPath::from(path.to_owned()),
                rev: None,
            },
            r#type: "audio/mpeg".parse().unwrap(),
            digest: None,
            metadata_flags: Default::default(),
            metadata: AudioContentMetadata {
                channels,
                ..Default::default()
            }
            .into(),
        },
        artwork: Default::default(),
    }
}

#[test]
fn insert_and_update_media_source_with_channel_flags() -> anyhow::Result<()> {
    let mut db = establish_connection()?;
    let mut db = crate::Connection::new(&mut db);
    let fixture = Fixture::new(&mut db)?;

    let stereo = Channels::Flags(ChannelFlags::FRONT_LEFT | ChannelFlags::FRONT_RIGHT);
    let source = new_media_source("file.mp3", Some(stereo));
    let id = db
        .insert_media_source(fixture.collection_id, UtcDateTimeMs::now(), &source)?
        .id;
    assert_eq!(source, db.load_media_source(id)?.1);

    let mono = Channels::Flags(ChannelFlags::FRONT_CENTER);
    let source = new_media_source("file.mp3", Some(mono));
    db.update_media_source(id, UtcDateTimeMs::now(), &source)?;
    assert_eq!(source, db.load_media_source(id)?.1);
    Ok(())
}

#[test]
fn filter_and_relocate_by_non_ascii_content_path_prefix() -> anyhow::Result<()> {
    let mut db = establish_connection()?;
    let mut db = crate::Connection::new(&mut db);
    let fixture = Fixture::new(&mut db)?;
    let collection_id = fixture.collection_id;

    let mut insert = |path| {
        db.insert_media_source(
            collection_id,
            UtcDateTimeMs::now(),
            &new_media_source(path, None),
        )
        .map(|header| header.id)
    };
    let id = insert("Müsli/Ä/file.mp3")?;
    // Must not be matched
    for path in ["Musli/A/file.mp3", "Müsli/Ä", "Müsli/Å/file.mp3"] {
        insert(path)?;
    }

    let old_path_prefix = ContentPath::from("Müsli/Ä/");
    let new_path_prefix = ContentPath::from("日本/");
    assert_eq!(
        vec![id],
        fixture.resolve_record_ids_by_content_path_predicate(
            &mut db,
            StringPredicate::Prefix(old_path_prefix.to_borrowed().into())
        )?
    );
    assert_eq!(
        1,
        db.relocate_media_sources_by_content_path_prefix(
            collection_id,
            UtcDateTimeMs::now(),
            &old_path_prefix,
            &new_path_prefix
        )?
    );
    assert_eq!(
        "日本/file.mp3",
        db.load_media_source(id)?.1.content.link.path.as_str()
    );
    Ok(())
}

#[derive(QueryableByName)]
struct QueryPlan {
    #[diesel(sql_type = diesel::sql_types::Text)]
    detail: String,
}

#[test]
fn filter_by_content_path_prefix_uses_index() -> anyhow::Result<()> {
    let mut db = establish_connection()?;
    let query = select_row_id_filtered_by_content_path_predicate(
        CollectionId::new(1),
        &StringPredicate::Prefix("it's/".into()),
    );
    let sql = format!(
        "EXPLAIN QUERY PLAN {}",
        diesel::debug_query::<crate::DbBackend, _>(&query)
    );
    let query_plan = diesel::sql_query(sql)
        .bind::<diesel::sql_types::BigInt, _>(1)
        .load::<QueryPlan>(&mut db)?;
    assert_eq!(1, query_plan.len());
    let detail = &query_plan[0].detail;
    assert!(
        detail.contains("(collection_id=? AND content_link_path>? AND content_link_path<?)"),
        "{detail}"
    );
    Ok(())
}

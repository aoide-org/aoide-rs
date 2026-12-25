// SPDX-FileCopyrightText: Copyright (C) 2018-2026 Uwe Klotz <uwedotklotzatgmaildotcom> et al.
// SPDX-License-Identifier: AGPL-3.0-or-later

use url::Url;

use aoide_core::{
    Track,
    media::{
        self,
        content::{AudioContentMetadata, ContentLink},
    },
    track::EntityBody,
    util::clock::OffsetDateTimeMs,
};

use super::*;

fn new_entity(i: usize) -> Entity {
    let collected_at = OffsetDateTimeMs::now_local();
    let media_source = media::Source {
        collected_at,
        content: media::Content {
            link: ContentLink {
                path: format!("file{i}.mp3").into(),
                rev: None,
            },
            r#type: "audio/mpeg".parse().unwrap(),
            metadata_flags: Default::default(),
            metadata: AudioContentMetadata::default().into(),
            digest: None,
        },
        artwork: Default::default(),
    };
    let body = EntityBody {
        track: Track::new_from_media_source(media_source),
        updated_at: collected_at.to_utc(),
        last_synchronized_rev: None,
        content_url: Some(Url::parse(&format!("file:///music/file{i}.mp3")).unwrap()),
    };
    Entity::new(EntityHeader::initial_random(), body)
}

fn new_ready_state(entities: Vec<Entity>) -> State {
    let fetch_cursor = FetchCursor {
        offset: entities.len(),
        is_outdated: false,
    };
    let mut last_memo = FetchedEntitiesMemo::empty();
    let fetched_entities = entities
        .into_iter()
        .map(|entity| {
            last_memo = last_memo.next(&entity.hdr);
            FetchedEntity {
                offset_hash: last_memo.offset_hash,
                entity,
            }
        })
        .collect();
    State {
        fetch: FetchState::Ready {
            fetched_entities,
            can_fetch_more: true,
        },
        fetch_cursor,
        ..Default::default()
    }
}

fn next_rev(entity: &Entity) -> Entity {
    let mut entity = entity.clone();
    entity.raw.hdr = entity.raw.hdr.next_rev().unwrap();
    entity.raw.body.content_url = None;
    entity.raw.body.track.set_track_title("Modified".to_owned());
    entity
}

#[test]
fn replace_fetched_entity_in_place_without_changing_memo() {
    let entities: Vec<_> = (0..3).map(new_entity).collect();
    let mut state = new_ready_state(entities.clone());
    let mut memo = state.clone_memo();

    let modified_entity = next_rev(&entities[1]);
    assert!(matches!(
        state.replace_fetched_entity(modified_entity.clone()),
        ActionEffect::Changed
    ));

    let fetched_entities = state.fetched_entities().unwrap();
    assert_eq!(3, fetched_entities.len());
    let replaced_entity = &fetched_entities[1].entity;
    assert_eq!(modified_entity.hdr, replaced_entity.hdr);
    assert_eq!(Some("Modified"), replaced_entity.body.track.track_title());
    // The unresolved content URL is preserved.
    assert_eq!(
        entities[1].body.content_url,
        replaced_entity.body.content_url
    );
    // Other entities are not affected.
    assert_eq!(entities[0].hdr, fetched_entities[0].entity.hdr);
    assert_eq!(entities[2].hdr, fetched_entities[2].entity.hdr);
    // The memo is unchanged, i.e. consumers don't need to replace all fetched entities.
    assert_eq!(MemoDiff::Unchanged, state.update_memo(&mut memo));
}

#[test]
fn replace_fetched_entity_should_ignore_outdated_or_unknown_entities() {
    let entities: Vec<_> = (0..2).map(new_entity).collect();
    let mut state = new_ready_state(entities.clone());

    // Same revision
    assert!(matches!(
        state.replace_fetched_entity(entities[0].clone()),
        ActionEffect::Unchanged
    ));
    // Not fetched
    assert!(matches!(
        state.replace_fetched_entity(next_rev(&new_entity(2))),
        ActionEffect::Unchanged
    ));
    // Nothing fetched
    assert!(matches!(
        State::default().replace_fetched_entity(next_rev(&entities[0])),
        ActionEffect::Unchanged
    ));

    let modified_entity = next_rev(&entities[0]);
    assert!(matches!(
        state.replace_fetched_entity(modified_entity.clone()),
        ActionEffect::Changed
    ));
    // Outdated revision
    assert!(matches!(
        state.replace_fetched_entity(entities[0].clone()),
        ActionEffect::Unchanged
    ));
    assert_eq!(
        modified_entity.hdr,
        state.fetched_entities().unwrap()[0].entity.hdr
    );
}

#[tokio::test]
async fn outdated_fetch_result_should_be_ignored_while_another_task_is_pending() {
    let running_task = tokio::spawn(std::future::pending::<()>());
    let mut state = State {
        fetch: FetchState::Pending {
            fetched_entities_before: None,
            since: Instant::now(),
            task: running_task.abort_handle(),
        },
        ..Default::default()
    };
    let outdated = FetchMoreTaskContinuation {
        // A previous task that has been replaced by the running task.
        pending_since: Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .unwrap(),
        default_params: state.default_params.clone(),
        context: state.context.clone(),
        fetched_entities_before: None,
        range: FetchCursor::default().next_range(None),
    };

    let effect = state.continue_after_fetching_more_task_joined(JoinedTask::Cancelled, outdated);

    assert!(matches!(effect, ActionEffect::Unchanged));
    assert!(matches!(state.fetch, FetchState::Pending { .. }));
    running_task.abort();
}

const FETCH_LIMIT: NonZeroUsize = NonZeroUsize::new(2).unwrap();

/// Fetch more entities from the given search results.
///
/// The callback is invoked while the task is pending.
async fn fetch_more(
    state: &mut State,
    search_results: &[Entity],
    while_pending: impl FnOnce(&mut State),
) {
    let FetchState::Ready {
        fetched_entities, ..
    } = std::mem::take(&mut state.fetch)
    else {
        unreachable!();
    };
    let range = state.fetch_cursor.next_range(Some(FETCH_LIMIT));
    state.fetch_cursor.is_outdated = false;
    let finished_task = tokio::spawn(async {});
    let task = finished_task.abort_handle();
    finished_task.await.unwrap();
    let pending_since = Instant::now();
    let continuation = FetchMoreTaskContinuation {
        pending_since,
        default_params: state.default_params.clone(),
        context: state.context.clone(),
        fetched_entities_before: Some(FetchedEntitiesMemo::from_slice(&fetched_entities)),
        range,
    };
    state.fetch = FetchState::Pending {
        fetched_entities_before: Some(fetched_entities),
        since: pending_since,
        task,
    };
    let page = search_results
        .iter()
        .skip(range.offset)
        .take(range.limit.unwrap().get())
        .cloned()
        .collect();
    while_pending(state);
    let _ = state
        .continue_after_fetching_more_task_joined(JoinedTask::Completed(Ok(page)), continuation);
}

fn fetched_uids(state: &State) -> Vec<TrackUid> {
    state
        .fetched_entities()
        .unwrap()
        .iter()
        .map(|fetched| fetched.entity.hdr.uid.clone())
        .collect()
}

fn uids<'a>(entities: impl IntoIterator<Item = &'a Entity>) -> Vec<TrackUid> {
    entities
        .into_iter()
        .map(|entity| entity.hdr.uid.clone())
        .collect()
}

fn can_fetch_more(state: &State) -> bool {
    state.fetch.can_fetch_more().unwrap()
}

#[tokio::test]
async fn fetching_more_continues_at_the_offset() {
    let entities: Vec<_> = (0..5).map(new_entity).collect();
    let mut state = new_ready_state(entities[..2].to_vec());

    fetch_more(&mut state, &entities, |_| ()).await;
    assert_eq!(uids(&entities[..4]), fetched_uids(&state));
    assert!(can_fetch_more(&state));

    fetch_more(&mut state, &entities, |_| ()).await;
    assert_eq!(uids(&entities), fetched_uids(&state));
    assert!(!can_fetch_more(&state));
}

#[tokio::test]
async fn fetching_more_does_not_skip_entities_after_others_do_not_match_anymore() {
    let entities: Vec<_> = (0..5).map(new_entity).collect();
    let mut state = new_ready_state(entities[..2].to_vec());
    let _ = state.replace_fetched_entity(next_rev(&entities[0]));

    // The modified entity remains in the list.
    fetch_more(&mut state, &entities[1..], |_| ()).await;
    assert_eq!(uids(&entities), fetched_uids(&state));

    // Continues after all results that have been covered.
    fetch_more(&mut state, &entities[1..], |_| ()).await;
    assert_eq!(uids(&entities), fetched_uids(&state));
    assert!(!can_fetch_more(&state));
}

#[tokio::test]
async fn fetching_more_does_not_repeat_entities_after_others_moved_to_the_front() {
    let entities: Vec<_> = (0..4).map(new_entity).collect();
    let mut state = new_ready_state(entities[..2].to_vec());
    // Has not been fetched yet.
    let _ = state.replace_fetched_entity(next_rev(&entities[3]));

    let search_results = [&entities[3], &entities[0], &entities[1], &entities[2]].map(Clone::clone);
    fetch_more(&mut state, &search_results, |_| ()).await;
    assert_eq!(
        uids([&entities[0], &entities[1], &entities[3], &entities[2]]),
        fetched_uids(&state)
    );
}

#[tokio::test]
async fn modifications_while_fetching_more_are_considered_when_fetching_again() {
    let entities: Vec<_> = (0..4).map(new_entity).collect();
    let mut state = new_ready_state(entities[..2].to_vec());

    // The first entity does not match anymore when the search is executed.
    fetch_more(&mut state, &entities[1..], |state| {
        let _ = state.replace_fetched_entity(next_rev(&entities[0]));
    })
    .await;
    assert_eq!(
        uids([&entities[0], &entities[1], &entities[3]]),
        fetched_uids(&state)
    );
    assert!(can_fetch_more(&state));

    fetch_more(&mut state, &entities[1..], |_| ()).await;
    assert_eq!(
        uids([&entities[0], &entities[1], &entities[3], &entities[2]]),
        fetched_uids(&state)
    );
    assert!(!can_fetch_more(&state));
}

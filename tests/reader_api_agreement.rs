//! The unread count, the unread stream and mark-all-as-read must pick the same entries for every
//! scope, since NetNewsWire's badge, its list and its "mark all read" each read one of them.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use app::models::{Entry, User};
use app::seeders;
use laravel::db;
use laravel::testing::prelude::*;
use support::{READ, READING_LIST, ReaderRequest, STARRED, item_refs, set_state, sign_in};

#[derive(db::FromRow)]
struct StoredState {
    entry_id: i64,
    is_read: bool,
    is_starred: bool,
}

async fn stored_states(user: &User) -> Vec<StoredState> {
    db::query!("SELECT entry_id, is_read, is_starred FROM entry_states WHERE user_id = {user.id}")
        .select_as()
        .await
        .unwrap()
}

async fn restore(user: &User, states: &[StoredState]) {
    db::query!("DELETE FROM entry_states WHERE user_id = {user.id}")
        .delete()
        .await
        .unwrap();
    let now = laravel::now().timestamp();
    for state in states {
        db::query!(
            "INSERT INTO entry_states (user_id, entry_id, is_read, is_starred, updated_at)
             VALUES ({user.id}, {state.entry_id}, {state.is_read}, {state.is_starred}, {now})"
        )
        .insert()
        .await
        .unwrap();
    }
}

async fn unread_counts(app: &Application, auth: &str) -> BTreeMap<String, i64> {
    app.get("/reader/api/0/unread-count").reader(auth).await.json()["unreadcounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_str().unwrap().to_owned(), row["count"].as_i64().unwrap()))
        .collect()
}

async fn unread_ids(app: &Application, auth: &str, scope: &str) -> BTreeSet<i64> {
    item_refs(
        &app.get(format!("/reader/api/0/stream/items/ids?n=10000&s={scope}&xt={READ}"))
            .reader(auth)
            .await,
    )
    .iter()
    .map(|id| id.parse().unwrap())
    .collect()
}

fn read_ids(states: &[StoredState]) -> BTreeSet<i64> {
    states
        .iter()
        .filter(|state| state.is_read)
        .map(|state| state.entry_id)
        .collect()
}

#[laravel::test]
async fn every_scope_counts_lists_and_marks_the_same_unread_entries(app: Application) -> laravel::Result<()> {
    app.seed(seeders::demo).await;
    let alice = User::first_where(User::email.eq("alice@example.org")).await?.unwrap();
    let bob = User::first_where(User::email.eq("bob@example.org")).await?.unwrap();
    let entries = Entry::query().order_by(Entry::id).get().await?;
    set_state(&alice, &entries[3], Some(true), Some(true)).await;
    set_state(&alice, &entries[4], None, Some(true)).await;
    set_state(&alice, &entries[7], Some(true), None).await;
    set_state(&bob, &entries[1], Some(true), None).await;
    set_state(&bob, &entries[2], Some(true), None).await;

    for user in [&alice, &bob] {
        let auth = sign_in(&app, user).await;
        let get = async |path: &str| app.get(path).reader(&auth).await.json();
        let counts = unread_counts(&app, &auth).await;
        let feeds = get("/reader/api/0/subscription/list").await["subscriptions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|subscription| subscription["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let folders = get("/reader/api/0/tag/list").await["tags"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|tag| tag["type"] == "folder")
            .map(|tag| tag["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let mut scopes: Vec<(String, Option<i64>)> = feeds
            .into_iter()
            .chain(folders)
            .chain([READING_LIST.to_owned()])
            .map(|scope| {
                let count = counts.get(&scope).copied();
                (scope, count)
            })
            .collect();
        for (scope, count) in &scopes {
            assert!(count.is_some(), "{scope} has no unread count for {}", user.email);
        }
        scopes.push((STARRED.to_owned(), None));
        assert_eq!(scopes.len(), if user.id == alice.id { 6 } else { 4 });

        for (scope, counted) in scopes {
            let unread = unread_ids(&app, &auth, &scope).await;
            if let Some(count) = counted {
                assert_eq!(count, unread.len() as i64, "{scope} for {}", user.email);
            }

            let before = stored_states(user).await;
            app.post("/reader/api/0/mark-all-as-read")
                .reader(&auth)
                .form_body(format!("s={scope}"))
                .await
                .assert_ok();
            let marked: BTreeSet<i64> = read_ids(&stored_states(user).await)
                .difference(&read_ids(&before))
                .copied()
                .collect();
            assert_eq!(marked, unread, "{scope} for {}", user.email);
            if counted.is_some() {
                let after = unread_counts(&app, &auth).await;
                assert_eq!(
                    after.get(&scope).copied().unwrap_or_default(),
                    0,
                    "{scope} for {}",
                    user.email
                );
            }
            assert!(
                unread_ids(&app, &auth, &scope).await.is_empty(),
                "{scope} for {}",
                user.email
            );

            restore(user, &before).await;
        }
    }

    Ok(())
}

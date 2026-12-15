mod support;

use app::models::{Entry, Feed, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use support::{READ, ReaderRequest, action_token, long_id, sign_in};

struct Batch {
    user: User,
    auth: String,
    own: Vec<i64>,
    foreign: Vec<i64>,
}

async fn batch(app: &Application) -> Batch {
    let user = User::factory().create().await.unwrap();
    let feed = Feed::factory().create().await.unwrap();
    let unsubscribed = Feed::factory().create().await.unwrap();
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await
    .unwrap();
    Entry::factory()
        .for_(Entry::feed, &feed)
        .count(1_000)
        .insert()
        .await
        .unwrap();
    Entry::factory()
        .for_(Entry::feed, &unsubscribed)
        .count(10)
        .insert()
        .await
        .unwrap();

    let ids_of = async |feed: &Feed| {
        Entry::query()
            .filter(Entry::feed_id.eq(feed.id))
            .order_by(Entry::id)
            .pluck(Entry::id)
            .await
            .unwrap()
    };

    Batch {
        auth: sign_in(app, &user).await,
        own: ids_of(&feed).await,
        foreign: ids_of(&unsubscribed).await,
        user,
    }
}

fn long_ids(ids: &[i64]) -> String {
    ids.iter()
        .map(|id| format!("i={}", long_id(*id)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn read_count(user: &User, ids: &[i64]) -> i64 {
    db::query!("SELECT COUNT(*) FROM entry_states WHERE user_id = {user.id} AND is_read AND entry_id IN ({...ids})")
        .scalar::<i64>()
        .await
        .unwrap()
        .unwrap()
}

#[laravel::test]
async fn one_edit_tag_marks_all_thousand_subscribed_items(app: Application) -> laravel::Result<()> {
    let batch = batch(&app).await;
    let t = action_token(&app, &batch.auth).await;
    assert_eq!(batch.own.len(), 1_000);

    let response = app
        .post("/reader/api/0/edit-tag")
        .reader(&batch.auth)
        .form_body(format!("T={t}&{}&a={READ}", long_ids(&batch.own)))
        .await;

    response.assert_ok();
    assert_eq!(response.text(), "OK");
    assert_eq!(read_count(&batch.user, &batch.own).await, 1_000);

    Ok(())
}

#[laravel::test]
async fn one_edit_tag_skips_unsubscribed_items_among_a_thousand(app: Application) -> laravel::Result<()> {
    let batch = batch(&app).await;
    let t = action_token(&app, &batch.auth).await;
    let ids: Vec<i64> = batch.own[..990].iter().chain(&batch.foreign).copied().collect();
    let body = format!("T={t}&{}&a={READ}", long_ids(&ids));
    assert!(body.len() > 50_000);

    let response = app
        .post("/reader/api/0/edit-tag")
        .reader(&batch.auth)
        .form_body(body)
        .await;

    response.assert_ok();
    assert_eq!(response.text(), "OK");
    assert_eq!(read_count(&batch.user, &batch.own).await, 990);
    assert_eq!(read_count(&batch.user, &batch.foreign).await, 0);
    app.assert_database_count("entry_states", 990).await;

    Ok(())
}

#[laravel::test]
async fn one_contents_request_returns_a_thousand_items(app: Application) -> laravel::Result<()> {
    let batch = batch(&app).await;

    let response = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&batch.auth)
        .form_body(format!("output=json&{}", long_ids(&batch.own)))
        .await;

    response.assert_ok();
    let items = response.json()["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 1_000);
    let newest = long_id(batch.own[999]);
    assert_eq!(items[0]["id"], newest);

    let mixed = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&batch.auth)
        .form_body(long_ids(&[&batch.own[..990], &batch.foreign[..]].concat()))
        .await;
    assert_eq!(mixed.json()["items"].as_array().unwrap().len(), 990);

    Ok(())
}

#[laravel::test]
async fn more_than_a_thousand_ids_is_rejected_with_the_item_limit(app: Application) -> laravel::Result<()> {
    let batch = batch(&app).await;
    let t = action_token(&app, &batch.auth).await;
    let too_many: Vec<i64> = batch.own.iter().chain(&batch.foreign[..1]).copied().collect();
    assert_eq!(too_many.len(), 1_001);

    let edit = app
        .post("/reader/api/0/edit-tag")
        .reader(&batch.auth)
        .form_body(format!("T={t}&{}&a={READ}", long_ids(&too_many)))
        .await;
    edit.assert_bad_request();
    app.assert_database_empty("entry_states").await;

    Ok(())
}

#[laravel::test]
async fn item_ids_pages_a_thousand_ids_at_once(app: Application) -> laravel::Result<()> {
    let batch = batch(&app).await;

    let first = app
        .get("/reader/api/0/stream/items/ids?n=1000&output=json&s=user/-/state/com.google/reading-list")
        .reader(&batch.auth)
        .await;

    assert_eq!(support::item_refs(&first).len(), 1_000);
    first.assert_json_missing_path("continuation");

    Ok(())
}

/// The framework counts the fields of a form body alone, so these go in a body of another type.
#[laravel::test]
async fn fields_past_the_form_limit_are_not_read(app: Application) -> laravel::Result<()> {
    let batch = batch(&app).await;
    let wanted = format!("i={}", long_id(batch.own[0]));
    let found = async |query: &str, body: String| {
        let response = app
            .post(format!("/reader/api/0/stream/items/contents?{query}"))
            .reader(&batch.auth)
            .header("content-type", "text/plain")
            .body(body)
            .await;

        response.json()["items"].as_array().unwrap().len()
    };

    assert_eq!(found("", "x=&".repeat(1_999) + &wanted).await, 1);
    assert_eq!(found("", "x=&".repeat(2_000) + &wanted).await, 0);
    assert_eq!(found(&wanted, "x=&".repeat(2_000)).await, 0);

    Ok(())
}

#[laravel::test]
async fn n_above_the_cap_is_clamped_to_the_cap(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let feed = Feed::factory().create().await?;
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await?;
    Entry::factory().for_(Entry::feed, &feed).count(1_001).insert().await?;
    let auth = sign_in(&app, &user).await;

    let contents = app
        .get(format!("/reader/api/0/stream/contents/feed%2F{}?n=5000", feed.id))
        .reader(&auth)
        .await;
    assert_eq!(contents.json()["items"].as_array().unwrap().len(), 1_000);

    Ok(())
}

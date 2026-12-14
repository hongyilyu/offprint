mod support;

use app::models::{Entry, Feed, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use support::{
    READ, ReaderRequest, STARRED, action_token, assert_ok_body, entries, library, long_id, set_state, sign_in,
};

#[derive(Debug, PartialEq, Eq, db::FromRow)]
struct State {
    is_read: bool,
    is_starred: bool,
}

async fn state(user: &User, entry: &Entry) -> Option<State> {
    db::query!("SELECT is_read, is_starred FROM entry_states WHERE user_id = {user.id} AND entry_id = {entry.id}")
        .select_one_as()
        .await
        .unwrap()
}

async fn starred_at(user: &User, entry: &Entry) -> Option<Timestamp> {
    db::query!("SELECT starred_at FROM entry_states WHERE user_id = {user.id} AND entry_id = {entry.id}")
        .scalar::<Option<Timestamp>>()
        .await
        .unwrap()
        .flatten()
}

const fn stored_state(is_read: bool, is_starred: bool) -> Option<State> {
    Some(State { is_read, is_starred })
}

#[laravel::test]
async fn edit_tag_marks_read_unread_starred_and_unstarred(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let t = action_token(&app, &auth).await;
    let [one, two, three, four, five] = &lib.items[..] else {
        unreachable!()
    };
    let edit = async |body: String| app.post("/reader/api/0/edit-tag").reader(&auth).form_body(body).await;

    assert_ok_body(&edit(format!("T={t}&i={}&r={READ}", long_id(three.id))).await);
    assert_ok_body(&edit(format!("T={t}&i={}&i={}&a={READ}", long_id(one.id), long_id(two.id))).await);
    assert_ok_body(&edit(format!("T={t}&i={}&a={STARRED}", long_id(four.id))).await);
    assert_ok_body(&edit(format!("T={t}&i={}&r={STARRED}", long_id(five.id))).await);

    assert_eq!(state(&lib.alice, one).await, stored_state(true, false));
    assert_eq!(state(&lib.alice, two).await, stored_state(true, false));
    assert_eq!(state(&lib.alice, three).await, stored_state(false, false));
    assert_eq!(state(&lib.alice, four).await, stored_state(false, true));
    assert_eq!(state(&lib.alice, five).await, stored_state(false, false));

    Ok(())
}

#[laravel::test]
async fn marking_read_keeps_a_star_and_starring_records_when(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let t = action_token(&app, &auth).await;
    let item = &lib.items[0];
    let edit = async |body: String| app.post("/reader/api/0/edit-tag").reader(&auth).form_body(body).await;

    edit(format!("T={t}&i={}&a={STARRED}", long_id(item.id)))
        .await
        .assert_ok();
    let first_starred = starred_at(&lib.alice, item).await.unwrap();
    edit(format!("T={t}&i={}&a={READ}", long_id(item.id))).await.assert_ok();
    app.travel(5.minutes());
    edit(format!("T={t}&i={}&a={STARRED}", long_id(item.id)))
        .await
        .assert_ok();

    assert_eq!(state(&lib.alice, item).await, stored_state(true, true));
    assert_eq!(starred_at(&lib.alice, item).await, Some(first_starred));

    edit(format!("T={t}&i={}&r={STARRED}", long_id(item.id)))
        .await
        .assert_ok();
    assert_eq!(state(&lib.alice, item).await, stored_state(true, false));
    assert_eq!(starred_at(&lib.alice, item).await, None);

    Ok(())
}

#[laravel::test]
async fn newsboat_bodies_with_kept_unread_tags_and_a_trailing_newline_work(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let t = app.get("/reader/api/0/token").reader(&auth).await.text();
    let item = long_id(lib.items[3].id);
    let edit = async |body: String| app.post("/reader/api/0/edit-tag").reader(&auth).form_body(body).await;

    assert_ok_body(
        &edit(format!(
            "i={item}&a=user/-/state/com.google/read&r=user/-/state/com.google/kept-unread&ac=edit&T={t}"
        ))
        .await,
    );
    assert_eq!(state(&lib.alice, &lib.items[3]).await, stored_state(true, false));

    assert_ok_body(
        &edit(format!(
            "i={item}&r=user/-/state/com.google/read&a=user/-/state/com.google/kept-unread&a=user/-/state/com.google/tracking-kept-unread&ac=edit&T={t}"
        ))
        .await,
    );
    assert_eq!(state(&lib.alice, &lib.items[3]).await, stored_state(false, false));

    assert_ok_body(&edit(format!("i={item}&a={STARRED}&ac=edit&T={t}")).await);
    assert_eq!(state(&lib.alice, &lib.items[3]).await, stored_state(false, true));

    Ok(())
}

#[laravel::test]
async fn edit_tag_applies_additions_before_removals(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let t = action_token(&app, &auth).await;
    let item = &lib.items[0];

    app.post("/reader/api/0/edit-tag")
        .reader(&auth)
        .form_body(format!("T={t}&r={READ}&i={}&a={READ}&a={STARRED}", long_id(item.id)))
        .await
        .assert_ok();

    assert_eq!(state(&lib.alice, item).await, stored_state(false, true));

    Ok(())
}

#[laravel::test]
async fn writes_accept_an_empty_or_x_write_token_as_freshrss_does(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let item = long_id(lib.items[0].id);

    for token in ["T=&", "T=x&", "T=%20x%0A&", ""] {
        set_state(&lib.alice, &lib.items[0], Some(false), None).await;

        let edit = app
            .post("/reader/api/0/edit-tag")
            .reader(&auth)
            .form_body(format!("{token}i={item}&a={READ}"))
            .await;
        assert_ok_body(&edit);
        assert_eq!(
            state(&lib.alice, &lib.items[0]).await,
            stored_state(true, false),
            "{token}"
        );

        let mark = app
            .post("/reader/api/0/mark-all-as-read")
            .reader(&auth)
            .form_body(format!("{token}s=feed/{}", lib.blog.id))
            .await;
        assert_ok_body(&mark);
    }

    Ok(())
}

#[laravel::test]
async fn edit_tag_ignores_unknown_tags_and_ids_and_never_touches_another_account(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let t = action_token(&app, &auth).await;
    let bobs = &lib.bob_items[1];
    let edit = async |body: String| app.post("/reader/api/0/edit-tag").reader(&auth).form_body(body).await;

    assert_ok_body(&edit(format!("T={t}&i={}&i=1000000000&i=junk&a={READ}", long_id(bobs.id))).await);
    assert_ok_body(&edit(format!("T={t}&a={READ}")).await);
    assert_ok_body(
        &edit(format!(
            "T={t}&i={}&a=user/-/label/Tech&a=user/-/state/com.google/like",
            long_id(lib.items[0].id)
        ))
        .await,
    );
    assert_ok_body(
        &edit(format!(
            "T={t}&i={}&a=user/{}/state/com.google/read",
            long_id(lib.items[0].id),
            lib.bob.id
        ))
        .await,
    );
    assert_ok_body(&edit(format!("T={t}&i={}&a=", long_id(lib.items[0].id))).await);

    assert_eq!(state(&lib.bob, bobs).await, None);
    assert_eq!(state(&lib.alice, bobs).await, None);
    assert_eq!(state(&lib.alice, &lib.items[0]).await, None);

    Ok(())
}

#[laravel::test]
async fn marking_a_feed_read_covers_every_entry_so_far_for_this_account_only(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let carol = User::factory().create().await?;
    create!(Subscription {
        user: &carol,
        feed: &lib.blog
    })
    .await?;
    set_state(&carol, &lib.items[0], None, Some(true)).await;
    let auth = sign_in(&app, &lib.alice).await;
    let t = app.get("/reader/api/0/token").reader(&auth).await.text();

    let response = app
        .post("/reader/api/0/mark-all-as-read")
        .reader(&auth)
        .form_body(format!("s=feed/{}&T={t}", lib.blog.id))
        .await;

    assert_ok_body(&response);
    for (index, item) in lib.items.iter().enumerate() {
        assert_eq!(state(&lib.alice, item).await, stored_state(true, index == 4));
    }
    assert_eq!(state(&carol, &lib.items[0]).await, stored_state(false, true));
    assert_eq!(state(&carol, &lib.items[1]).await, None);

    let contents = app
        .get(format!("/reader/api/0/stream/contents/feed%2F{}?n=20", lib.blog.id))
        .reader(&auth)
        .await
        .json();
    for item in contents["items"].as_array().unwrap() {
        assert!(item["categories"].as_array().unwrap().contains(&json!(READ)));
    }

    Ok(())
}

#[laravel::test]
async fn marking_folder_starred_and_reading_list_streams_read(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let other = Feed::factory().create().await?;
    create!(Subscription {
        user: &lib.alice,
        feed: &other
    })
    .await?;
    let loose = entries(&other, 1).await.remove(0);
    let auth = sign_in(&app, &lib.alice).await;
    let t = action_token(&app, &auth).await;
    let mark = async |stream: &str| {
        app.post("/reader/api/0/mark-all-as-read")
            .reader(&auth)
            .form_body(format!("s={stream}&T={t}"))
            .await
    };

    assert_ok_body(&mark(STARRED).await);
    assert_eq!(state(&lib.alice, &lib.items[4]).await, stored_state(true, true));
    assert_eq!(state(&lib.alice, &lib.items[0]).await, None);

    assert_ok_body(&mark("user/-/label/Nope").await);
    assert_ok_body(&mark(&format!("feed/{}", lib.bob_feed.id)).await);
    assert_eq!(state(&lib.alice, &lib.items[0]).await, None);
    assert_eq!(state(&lib.bob, &lib.bob_items[0]).await, None);

    assert_ok_body(&mark("user/-/label/Tech").await);
    assert_eq!(state(&lib.alice, &lib.items[0]).await, stored_state(true, false));
    assert_eq!(state(&lib.alice, &loose).await, None);

    assert_ok_body(&mark("user/-/state/com.google/reading-list").await);
    assert_eq!(state(&lib.alice, &loose).await, stored_state(true, false));
    assert_eq!(state(&lib.bob, &lib.bob_items[0]).await, None);

    for junk in [
        "nread%20%3D%20%22yes%22",
        "",
        "user/-/state/com.google/kept-unread",
        "user/-/state/org.freshrss/important",
        "feed/0",
    ] {
        let response = mark(junk).await;
        response.assert_bad_request();
        assert_eq!(response.text(), "Bad Request!");
    }
    app.post("/reader/api/0/mark-all-as-read")
        .reader(&auth)
        .form_body(format!("T={t}"))
        .await
        .assert_bad_request();

    Ok(())
}

#[laravel::test]
async fn a_nul_byte_in_text_bound_for_the_database_is_a_bad_request_not_a_server_error(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;

    app.post("/accounts/ClientLogin")
        .form_body("Email=alice%00%40example.org&Passwd=x")
        .await
        .assert_unauthorized();
    app.post("/reader/api/0/mark-all-as-read")
        .reader(&auth)
        .form_body("s=user/-/label/Tech%00")
        .await
        .assert_bad_request();
    app.get("/reader/api/0/stream/contents/user/-/label/%00")
        .reader(&auth)
        .await
        .assert_bad_request();

    Ok(())
}

#[laravel::test]
async fn a_nul_byte_fails_the_typed_field_it_is_in_rather_than_erasing_it(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;

    app.get(format!("/reader/api/0/stream/contents/feed%2F{}%00", lib.blog.id))
        .reader(&auth)
        .await
        .assert_bad_request();

    assert_ok_body(
        &app.post("/reader/api/0/edit-tag")
            .reader(&auth)
            .form_body(format!("i={}&a=user/-/label/%00&a={READ}", long_id(lib.items[0].id)))
            .await,
    );
    assert_eq!(state(&lib.alice, &lib.items[0]).await, stored_state(true, false));

    Ok(())
}

#[laravel::test]
async fn an_item_id_holding_a_nul_byte_still_counts_toward_the_item_limit(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let ids: Vec<String> = (1..=1_000).map(|id| format!("i={id}")).collect();
    let body = format!("{}&i=%00", ids.join("&"));

    app.post("/reader/api/0/edit-tag")
        .reader(&auth)
        .form_body(format!("{body}&a={READ}"))
        .await
        .assert_bad_request();
    app.post("/reader/api/0/stream/items/contents")
        .reader(&auth)
        .form_body(body)
        .await
        .assert_bad_request();

    Ok(())
}

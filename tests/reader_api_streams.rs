mod support;

use app::models::{Enclosure, Entry, Feed, Folder, Subscription, User};
use laravel::db::Json;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;
use support::{READING_LIST, ReaderRequest, entries, ids, item_ids, item_refs, library, long_id, set_state, sign_in};

#[laravel::test]
async fn item_ids_page_by_id_across_equal_crawl_times_newest_first(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let [one, two, three, four, five] = ids(&lib.items).try_into().unwrap();
    let path = format!("/reader/api/0/stream/items/ids?n=2&output=json&s={READING_LIST}");

    let first = app.get(&path).reader(&auth).await;
    first.assert_ok().assert_json(json!({ "continuation": four }));
    assert_eq!(item_refs(&first), [five.clone(), four.clone()]);

    let second = app.get(format!("{path}&c={four}")).reader(&auth).await;
    second.assert_json(json!({ "continuation": two }));
    assert_eq!(item_refs(&second), [three, two.clone()]);

    let last = app.get(format!("{path}&c={two}")).reader(&auth).await;
    last.assert_json_missing_path("continuation");
    assert_eq!(item_refs(&last), [one]);

    Ok(())
}

#[laravel::test]
async fn item_ids_page_oldest_first_and_omit_the_continuation_on_a_full_last_page(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let [one, two, three, four, five] = ids(&lib.items).try_into().unwrap();
    let path = format!("/reader/api/0/stream/items/ids?n=2&r=o&s=feed/{}", lib.blog.id);

    let first = app.get(&path).reader(&auth).await;
    assert_eq!(item_refs(&first), [one, two.clone()]);
    first.assert_json(json!({ "continuation": two }));

    let second = app.get(format!("{path}&c={two}")).reader(&auth).await;
    assert_eq!(item_refs(&second), [three, four.clone()]);

    let last = app.get(format!("{path}&c={four}")).reader(&auth).await;
    assert_eq!(item_refs(&last), [five]);
    last.assert_json_missing_path("continuation");

    let exact = app
        .get(format!("/reader/api/0/stream/items/ids?n=5&s=feed/{}", lib.blog.id))
        .reader(&auth)
        .await;
    assert_eq!(item_refs(&exact).len(), 5);
    exact.assert_json_missing_path("continuation");

    Ok(())
}

#[laravel::test]
async fn any_all_digit_continuation_is_a_bound(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let [one, two, three, four, five] = ids(&lib.items).try_into().unwrap();
    let refs = async |query: String| {
        item_refs(
            &app.get(format!("/reader/api/0/stream/items/ids?s=feed/{}&{query}", lib.blog.id))
                .reader(&auth)
                .await,
        )
    };
    let huge = "99999999999999999999";

    let all = vec![five, four.clone(), three, two, one];
    let oldest_first: Vec<String> = all.iter().rev().cloned().collect();

    assert_eq!(refs(format!("c=000{four}")).await, all[2..]);
    assert_eq!(refs("c=0".to_owned()).await, Vec::<String>::new());
    assert_eq!(refs("c=0&r=o".to_owned()).await, oldest_first);
    assert_eq!(refs(format!("c={huge}")).await, all);
    assert_eq!(refs(format!("c={huge}&r=o")).await, Vec::<String>::new());
    assert_eq!(refs("c=-1".to_owned()).await.len(), 5);

    Ok(())
}

#[laravel::test]
async fn a_read_between_pages_neither_skips_nor_repeats_unread_items(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let [one, two, _, four, five] = ids(&lib.items).try_into().unwrap();
    let path = format!("/reader/api/0/stream/items/ids?n=2&s={READING_LIST}&xt=user/-/state/com.google/read");

    let first = app.get(&path).reader(&auth).await;
    assert_eq!(item_refs(&first), [five, four.clone()]);

    set_state(&lib.alice, &lib.items[4], Some(true), None).await;
    set_state(&lib.alice, &lib.items[3], Some(true), None).await;

    let second = app.get(format!("{path}&c={four}")).reader(&auth).await;
    assert_eq!(item_refs(&second), [two, one]);
    second.assert_json_missing_path("continuation");

    Ok(())
}

#[laravel::test]
async fn state_filters_and_state_streams_combine(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let [one, two, three, four, five] = ids(&lib.items).try_into().unwrap();
    set_state(&lib.alice, &lib.items[2], None, Some(true)).await;
    let refs = async |query: &str| {
        item_refs(
            &app.get(format!("/reader/api/0/stream/items/ids?n=100&{query}"))
                .reader(&auth)
                .await,
        )
    };

    let read = "user/-/state/com.google/read";
    let starred = "user/-/state/com.google/starred";
    let unread = "user/-/state/com.google/unread";
    assert_eq!(
        refs(&format!("s={READING_LIST}&xt={read}")).await,
        [five.clone(), four.clone(), two.clone(), one.clone()]
    );
    assert_eq!(refs(&format!("s={starred}")).await, [five.clone(), three.clone()]);
    assert_eq!(refs(&format!("s={read}")).await, vec![three.clone()]);
    assert_eq!(
        refs(&format!("s={unread}")).await,
        [five.clone(), four.clone(), two.clone(), one.clone()]
    );
    assert_eq!(
        refs(&format!("s={READING_LIST}&it={starred}&xt={read}")).await,
        vec![five.clone()]
    );
    assert_eq!(
        refs(&format!("s={READING_LIST}&it={unread}&xt={starred}")).await,
        [four.clone(), two.clone(), one.clone()]
    );
    assert_eq!(
        refs(&format!("s={READING_LIST}&it={read}&xt={read}")).await,
        Vec::<String>::new()
    );
    assert_eq!(refs(&format!("s={starred}&xt={starred}")).await, Vec::<String>::new());
    assert_eq!(
        refs(&format!("s={READING_LIST}&xt=user/-/state/com.google/fresh&it=bogus")).await,
        [five.clone(), four, three, two, one]
    );
    assert_eq!(
        refs(&format!("s=user/{}/state/com.google/starred", lib.alice.id)).await,
        [five, ids(&lib.items)[2].clone()]
    );

    Ok(())
}

#[laravel::test]
async fn ot_and_nt_bound_crawl_time_inclusively_at_the_second_they_name(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let feed = Feed::factory().create().await?;
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await?;
    let second = 1_765_600_010;
    let at = |micros: i64| Timestamp::from_microsecond(second * 1_000_000 + micros).unwrap();
    let before = create!(Entry::factory() { feed: &feed, first_seen_at: at(-1) }).await?;
    let exactly = create!(Entry::factory() { feed: &feed, first_seen_at: at(0) }).await?;
    let after = create!(Entry::factory() { feed: &feed, first_seen_at: at(1) }).await?;
    let auth = sign_in(&app, &user).await;
    let refs = async |query: String| {
        item_refs(
            &app.get(format!("/reader/api/0/stream/items/ids?s=feed/{}&{query}", feed.id))
                .reader(&auth)
                .await,
        )
    };

    assert_eq!(refs(format!("ot={second}")).await, ids([&after, &exactly]));
    assert_eq!(refs(format!("nt={second}")).await, ids([&exactly, &before]));
    assert_eq!(refs(format!("ot={second}&nt={second}")).await, ids([&exactly]));
    assert_eq!(refs(format!("ot={}", second + 1)).await, Vec::<String>::new());
    assert_eq!(refs(format!("nt={}", second - 1)).await, Vec::<String>::new());
    assert_eq!(refs("ot=yesterday".to_owned()).await, ids([&after, &exactly, &before]));

    Ok(())
}

#[laravel::test]
async fn n_defaults_to_twenty_and_zero_means_the_cap(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let feed = Feed::factory().create().await?;
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await?;
    entries(&feed, 25).await;
    let auth = sign_in(&app, &user).await;
    let path = format!("/reader/api/0/stream/items/ids?s=feed/{}", feed.id);

    let default = app.get(&path).reader(&auth).await;
    assert_eq!(item_refs(&default).len(), 20);
    default.assert_json_path_where("continuation", |continuation: Value| continuation.is_string());

    assert_eq!(
        item_refs(&app.get(format!("{path}&n=abc")).reader(&auth).await).len(),
        20
    );
    assert_eq!(item_refs(&app.get(format!("{path}&n=0")).reader(&auth).await).len(), 25);
    assert_eq!(
        item_refs(&app.get(format!("{path}&n=-5")).reader(&auth).await).len(),
        25
    );
    assert_eq!(item_refs(&app.get(format!("{path}&n=3")).reader(&auth).await).len(), 3);

    Ok(())
}

#[laravel::test]
async fn single_valued_fields_ignore_surrounding_blanks(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let [_, _, three, four, five] = ids(&lib.items).try_into().unwrap();

    let page = app
        .get(format!(
            "/reader/api/0/stream/items/ids?s=%20feed/{}%0A&n=%202%0A&c=%20{five}%20",
            lib.blog.id
        ))
        .reader(&auth)
        .await;

    assert_eq!(item_refs(&page), [four, three.clone()]);
    page.assert_json(json!({ "continuation": three }));

    Ok(())
}

#[laravel::test]
async fn unreadable_streams_are_bad_requests_and_foreign_feeds_are_empty(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let bob = lib.bob.id;

    for query in [
        String::new(),
        "s=".to_owned(),
        "s=bogus".to_owned(),
        "s=feed/abc".to_owned(),
        "s=user/-/state/com.google/fresh".to_owned(),
        "s=user/-/state/com.google/kept-unread".to_owned(),
        "s=user/-/state/org.freshrss/important".to_owned(),
        format!("s=user/{bob}/state/com.google/starred"),
        "s=user/bob/label/Tech".to_owned(),
    ] {
        let response = app
            .get(format!("/reader/api/0/stream/items/ids?{query}"))
            .reader(&auth)
            .await;
        response.assert_bad_request();
        assert_eq!(response.text(), "Bad Request!");
    }

    for query in [
        format!("s=feed/{}", lib.bob_feed.id),
        "s=feed/999999999".to_owned(),
        "s=user/-/label/Nope".to_owned(),
        "s=user/-/label/Empty".to_owned(),
    ] {
        app.get(format!("/reader/api/0/stream/items/ids?{query}"))
            .reader(&auth)
            .await
            .assert_ok()
            .assert_exact_json(json!({ "itemRefs": [] }));
    }

    app.get(format!("/reader/api/0/stream/items/ids?s={READING_LIST}"))
        .await
        .assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn stream_contents_reads_a_feed_by_encoded_or_raw_path_with_read_items_included(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;

    let encoded = app
        .get(format!("/reader/api/0/stream/contents/feed%2F{}?n=20", lib.blog.id))
        .reader(&auth)
        .await;
    encoded
        .assert_ok()
        .assert_header_contains("content-type", "application/json");
    let raw = app
        .get(format!("/reader/api/0/stream/contents/feed/{}?n=20", lib.blog.id))
        .reader(&auth)
        .await;

    let body = encoded.json();
    assert_eq!(body["id"], READING_LIST);
    assert!(body["updated"].is_i64());
    assert!(body.get("continuation").is_none());
    let items = body["items"].as_array().unwrap();
    let expected: Vec<String> = lib.items.iter().rev().map(|item| long_id(item.id)).collect();
    assert_eq!(item_ids(&body["items"]), expected);
    assert_eq!(
        items[2]["categories"],
        json!([READING_LIST, "user/-/label/Tech", "user/-/state/com.google/read"])
    );
    assert_eq!(
        items[0]["categories"],
        json!([READING_LIST, "user/-/label/Tech", "user/-/state/com.google/starred"])
    );
    assert_eq!(items, raw.json()["items"].as_array().unwrap());

    Ok(())
}

#[laravel::test]
async fn items_have_the_strict_types_both_clients_decode(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let item = &lib.items[0];

    let response = app
        .get(format!("/reader/api/0/stream/contents/feed%2F{}?n=20&r=o", lib.blog.id))
        .reader(&auth)
        .await;
    let first = response.json()["items"][0].clone();

    let crawled = item.first_seen_at.as_microsecond();
    assert_eq!(
        first,
        json!({
            "id": long_id(item.id),
            "crawlTimeMsec": (crawled / 1_000).to_string(),
            "timestampUsec": crawled.to_string(),
            "published": item.published_at.unwrap().as_second(),
            "title": "Item 1",
            "canonical": [{ "href": "https://example.org/posts/1" }],
            "alternate": [{ "href": "https://example.org/posts/1" }],
            "categories": [READING_LIST, "user/-/label/Tech"],
            "origin": {
                "streamId": format!("feed/{}", lib.blog.id),
                "htmlUrl": "https://example.org/",
                "title": "Example Blog",
            },
            "summary": { "content": item.content_html },
        })
    );
    let keys: Vec<&str> = first.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "id",
            "crawlTimeMsec",
            "timestampUsec",
            "published",
            "title",
            "canonical",
            "alternate",
            "categories",
            "origin",
            "summary"
        ]
    );

    Ok(())
}

#[laravel::test]
async fn items_carry_their_enclosures_last_and_omit_the_key_without_any(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let feed = Feed::factory().create().await?;
    create!(Subscription {
        user: &user,
        feed: &feed
    })
    .await?;
    let enclosures = Json(vec![
        Enclosure {
            href: "https://cast.example.org/1.mp3".to_owned(),
            media_type: "audio/mpeg".to_owned(),
            length: 61_742_869,
        },
        Enclosure {
            href: "https://cast.example.org/1.jpg".to_owned(),
            media_type: String::new(),
            length: 0,
        },
    ]);
    let episode = create!(Entry::factory() { feed: &feed, author: "Host", enclosures }).await?;
    let post = create!(Entry::factory() { feed: &feed }).await?;
    let auth = sign_in(&app, &user).await;

    let by_id = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&auth)
        .form_body(format!("i={}&i={}", episode.id, post.id))
        .await;
    let in_stream = app
        .get(format!("/reader/api/0/stream/contents/feed%2F{}?r=o", feed.id))
        .reader(&auth)
        .await;

    for response in [by_id, in_stream] {
        let items = response.json()["items"].clone();
        let item = |id: i64| {
            items
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == long_id(id))
                .unwrap()
                .clone()
        };
        assert_eq!(
            item(episode.id)["enclosure"],
            json!([
                { "href": "https://cast.example.org/1.mp3", "type": "audio/mpeg", "length": 61_742_869 },
                { "href": "https://cast.example.org/1.jpg", "type": "", "length": 0 },
            ])
        );
        let keys: Vec<String> = item(episode.id).as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys[keys.len() - 2..], ["author", "enclosure"]);
        assert!(item(post.id).get("enclosure").is_none(), "{}", item(post.id));
    }

    Ok(())
}

#[laravel::test]
async fn items_fall_back_to_crawl_time_and_carry_the_subscribers_own_title(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let feed = create!(Feed::factory() { title: "Feed Title", site_url: None::<String> }).await?;
    create!(Subscription {
        user: &user,
        feed: &feed,
        title: "My Title"
    })
    .await?;
    let entry = create!(Entry::factory() {
        feed: &feed,
        url: None::<String>,
        author: "Alice",
        published_at: None::<Timestamp>,
        content_html: "€".repeat(200_000),
    })
    .await?;
    let auth = sign_in(&app, &user).await;

    let response = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&auth)
        .form_body(format!("i={}", entry.id))
        .await;
    let item = response.json()["items"][0].clone();

    assert_eq!(item["published"], entry.first_seen_at.as_second());
    assert_eq!(
        item["origin"],
        json!({ "streamId": format!("feed/{}", feed.id), "htmlUrl": "", "title": "My Title" })
    );
    assert_eq!(item["author"], "Alice");
    assert!(item.get("canonical").is_none() && item.get("alternate").is_none());
    let content = item["summary"]["content"].as_str().unwrap();
    assert_eq!(content.len(), 499_998);
    assert!(content.chars().all(|c| c == '€'));

    Ok(())
}

#[laravel::test]
async fn stream_contents_reads_the_starred_and_label_streams_and_defaults_to_the_reading_list(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let daily = create!(Folder {
        user: &lib.alice,
        name: "Daily News"
    })
    .await?;
    let news = Feed::factory().create().await?;
    create!(Subscription {
        user: &lib.alice,
        feed: &news,
        folder: &daily
    })
    .await?;
    let headline = entries(&news, 1).await.remove(0);
    let auth = sign_in(&app, &lib.alice).await;
    let ids_of = async |path: &str| item_ids(&app.get(path).reader(&auth).await.json()["items"]);

    assert_eq!(
        ids_of("/reader/api/0/stream/contents/user/-/state/com.google/starred?n=20").await,
        [long_id(lib.items[4].id)]
    );
    assert_eq!(
        ids_of("/reader/api/0/stream/contents/user/-/label/Daily%20News").await,
        [long_id(headline.id)]
    );
    assert_eq!(
        ids_of("/reader/api/0/stream/contents?s=user/-/label/Daily%20News").await,
        [long_id(headline.id)]
    );
    assert_eq!(ids_of("/reader/api/0/stream/contents").await.len(), 6);
    assert_eq!(ids_of("/reader/api/0/stream/contents?n=2").await.len(), 2);
    assert_eq!(
        ids_of(&format!("/reader/api/0/stream/contents/feed%2F{}", lib.bob_feed.id)).await,
        Vec::<String>::new()
    );

    app.get("/reader/api/0/stream/contents/user/-/state/com.google/fresh")
        .reader(&auth)
        .await
        .assert_bad_request();
    app.get("/reader/api/0/stream/contents/user/-/state/com.google/starred")
        .await
        .assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn item_contents_accepts_every_id_form_and_drops_ids_the_account_cannot_see(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let [one, two, three, ..] = &lib.items[..] else {
        unreachable!()
    };
    let body = format!(
        "T=ignored&output=json&i={}&i={}&i={:016x}&i=1000000000&i={}&i=not-an-id&i=0",
        long_id(three.id),
        one.id,
        two.id,
        long_id(lib.bob_items[0].id),
    );

    let response = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&auth)
        .form_body(&body)
        .await;
    response.assert_ok();
    let json = response.json();
    assert_eq!(json["id"], READING_LIST);
    assert!(json["updated"].is_i64());
    assert_eq!(
        item_ids(&json["items"]),
        [long_id(three.id), long_id(two.id), long_id(one.id)]
    );

    let ascending = app
        .post("/reader/api/0/stream/items/contents?r=o")
        .reader(&auth)
        .form_body(&body)
        .await;
    assert_eq!(ascending.json()["items"][0]["id"], long_id(one.id));

    let in_query = app
        .get(format!("/reader/api/0/stream/items/contents?i={}", one.id))
        .reader(&auth)
        .await;
    assert_eq!(in_query.json()["items"][0]["id"], long_id(one.id));

    let foreign_only = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&auth)
        .form_body(format!("i={}", long_id(lib.bob_items[0].id)))
        .await;
    foreign_only.assert_ok().assert_json(json!({ "items": [] }));

    app.post("/reader/api/0/stream/items/contents")
        .reader(&auth)
        .form_body("T=x&output=json")
        .await
        .assert_bad_request();
    app.post("/reader/api/0/stream/items/contents")
        .form_body(format!("i={}", one.id))
        .await
        .assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn a_second_subscriber_sees_the_same_entries_with_its_own_state(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let carol = User::factory().create().await?;
    create!(Subscription {
        user: &carol,
        feed: &lib.blog,
        title: "Carol's Blog"
    })
    .await?;
    let auth = sign_in(&app, &carol).await;

    let response = app
        .get(format!("/reader/api/0/stream/contents/feed%2F{}", lib.blog.id))
        .reader(&auth)
        .await;

    let items = response.json()["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 5);
    for item in &items {
        assert_eq!(item["categories"], json!([READING_LIST]));
        assert_eq!(item["origin"]["title"], "Carol's Blog");
    }

    Ok(())
}

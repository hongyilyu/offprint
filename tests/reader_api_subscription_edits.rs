mod support;

use app::models::{Feed, Folder, Subscription, User};
use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{READ, ReaderRequest, STARRED, action_token, library, long_id, set_state, sign_in};

struct Client<'a> {
    app: &'a Application,
    auth: String,
    t: String,
}

impl<'a> Client<'a> {
    async fn new(app: &'a Application, user: &User) -> Self {
        let auth = sign_in(app, user).await;
        let t = action_token(app, &auth).await;

        Self { app, auth, t }
    }

    async fn post(&self, path: &str, body: impl AsRef<str>) -> TestResponse {
        self.app
            .post(format!("/reader/api/0/{path}"))
            .reader(&self.auth)
            .form_body(format!("T={}&{}", self.t, body.as_ref()))
            .await
    }

    async fn quickadd(&self, encoded_url: &str) -> Value {
        let response = self
            .post("subscription/quickadd", format!("quickadd={encoded_url}"))
            .await;
        response
            .assert_ok()
            .assert_header("content-type", "application/json; charset=UTF-8");

        response.json()
    }

    async fn subscriptions(&self) -> Value {
        let response = self
            .app
            .get("/reader/api/0/subscription/list?output=json")
            .reader(&self.auth)
            .await;
        response.assert_ok();

        response.json()["subscriptions"].clone()
    }

    async fn folders(&self) -> Vec<String> {
        let response = self
            .app
            .get("/reader/api/0/tag/list?output=json")
            .reader(&self.auth)
            .await;

        response.json()["tags"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|tag| tag["type"] == "folder")
            .map(|tag| tag["id"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn subscription(&self, stream: &str) -> Option<Value> {
        self.subscriptions()
            .await
            .as_array()
            .unwrap()
            .iter()
            .find(|subscription| subscription["id"] == stream)
            .cloned()
    }
}

fn assert_ok_body(response: &TestResponse) {
    response
        .assert_ok()
        .assert_header("content-type", "text/plain; charset=UTF-8");
    assert_eq!(response.text().as_bytes(), b"OK");
}

fn assert_bad_request(response: &TestResponse, request: &str) {
    assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{request}");
    assert_eq!(response.text(), "Bad Request!", "{request}");
}

fn keys(object: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = object.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

fn categories(subscription: &Value) -> Vec<String> {
    subscription["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|category| category["label"].as_str().unwrap().to_owned())
        .collect()
}

async fn feed_count(url: &str) -> i64 {
    db::query!("SELECT COUNT(*) FROM feeds WHERE url = {url}")
        .scalar::<i64>()
        .await
        .unwrap()
        .unwrap()
}

#[laravel::test]
async fn quickadd_subscribes_at_once_and_answers_the_stream_the_list_shows(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let client = Client::new(&app, &alice).await;
    app.freeze_second();

    let added = client
        .quickadd("https:%2F%2Ffeeds.example.org%2Fnew.xml%3Fformat%3Drss")
        .await;

    assert_eq!(keys(&added), ["numResults", "query", "streamId", "streamName"]);
    assert_eq!(added["numResults"], json!(1));
    assert_eq!(added["query"], "https://feeds.example.org/new.xml?format=rss");
    let stream = added["streamId"].as_str().unwrap().to_owned();
    assert!(stream.strip_prefix("feed/").unwrap().parse::<i64>().unwrap() > 0);
    assert_eq!(added["streamName"], "https://feeds.example.org/new.xml?format=rss");

    let listed = client.subscription(&stream).await.unwrap();
    assert_eq!(listed["url"], "https://feeds.example.org/new.xml?format=rss");
    assert_eq!(listed["categories"], json!([]));

    let feed = Feed::first_where(Feed::url.eq("https://feeds.example.org/new.xml?format=rss"))
        .await?
        .unwrap();
    assert_eq!(feed.next_fetch_at, laravel::now().timestamp());
    assert_eq!(feed.last_fetched_at, None);

    let again = client
        .quickadd("https%3A%2F%2Ffeeds.example.org%2Fnew.xml%3Fformat%3Drss")
        .await;
    assert_eq!(again["numResults"], json!(1));
    assert_eq!(again["streamId"], stream.as_str());
    let prefixed = client
        .quickadd("feed/https:%2F%2Ffeeds.example.org%2Fnew.xml%3Fformat%3Drss")
        .await;
    assert_eq!(prefixed["streamId"], stream.as_str());
    assert_eq!(client.subscriptions().await.as_array().unwrap().len(), 1);

    let other_query = client
        .quickadd("https:%2F%2Ffeeds.example.org%2Fnew.xml%3Fformat%3Datom")
        .await;
    assert_ne!(other_query["streamId"], stream.as_str());

    Ok(())
}

#[laravel::test]
async fn two_accounts_quickadding_one_url_share_one_feed(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let alice = Client::new(&app, &lib.alice).await;
    let bob = Client::new(&app, &lib.bob).await;

    let by_alice = alice.quickadd("https:%2F%2Fshared.example.org%2Ffeed").await;
    let by_bob = bob.quickadd("https:%2F%2Fshared.example.org%2Ffeed").await;

    assert_eq!(by_alice["streamId"], by_bob["streamId"]);
    assert_eq!(feed_count("https://shared.example.org/feed").await, 1);
    let feed_id: i64 = by_bob["streamId"].as_str().unwrap()[5..].parse().unwrap();
    let subscribers = Subscription::query()
        .filter(Subscription::feed_id.eq(feed_id))
        .pluck(Subscription::user_id)
        .await?;
    assert_eq!(subscribers.len(), 2);
    assert!(subscribers.contains(&lib.alice.id) && subscribers.contains(&lib.bob.id));

    let existing = bob.quickadd("https:%2F%2Fexample.org%2Ffeed.xml").await;
    assert_eq!(existing["streamId"], format!("feed/{}", lib.blog.id));
    assert_eq!(existing["streamName"], "Example Blog");

    Ok(())
}

#[laravel::test]
async fn a_new_subscriber_brings_a_failing_shared_feed_forward_but_not_a_healthy_one(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let now = laravel::now().timestamp();
    let later = now + 2.hours();
    let failing = create!(Feed::factory() {
        url: "https://failing.example.org/feed.xml",
        next_fetch_at: later,
        last_fetched_at: now - 1.hour(),
        failure_count: 3,
    })
    .await?;
    let healthy = create!(Feed::factory() {
        url: "https://healthy.example.org/feed.xml",
        next_fetch_at: later,
        last_fetched_at: now - 1.hour(),
    })
    .await?;
    let bob = User::factory().create().await?;
    for feed in [&failing, &healthy] {
        create!(Subscription { user: &bob, feed: feed }).await?;
    }
    let alice = Client::new(&app, &User::factory().create().await?).await;
    let bob = Client::new(&app, &bob).await;
    let next_fetch = async |feed: &Feed| Feed::find(feed.id).await.unwrap().unwrap().next_fetch_at;

    alice.quickadd("https:%2F%2Ffailing.example.org%2Ffeed.xml").await;
    alice.quickadd("https:%2F%2Fhealthy.example.org%2Ffeed.xml").await;
    assert_eq!(
        next_fetch(&failing).await,
        now,
        "the new subscriber's feed is due at once"
    );
    assert_eq!(next_fetch(&healthy).await, later);

    db::query!("UPDATE feeds SET next_fetch_at = {later} WHERE id = {failing.id}")
        .update()
        .await?;
    bob.quickadd("https:%2F%2Ffailing.example.org%2Ffeed.xml").await;
    assert_eq!(next_fetch(&failing).await, later, "subscribing again changes nothing");

    Ok(())
}

#[laravel::test]
async fn quickadd_refuses_urls_that_are_not_public_web_feeds(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let client = Client::new(&app, &alice).await;
    let long = format!("https:%2F%2Fexample.org%2F{}", "a".repeat(2_048));

    for url in [
        "https:%2F%2Fnot-a-feed.invalid%2F",
        "ftp:%2F%2Fexample.org%2Ffeed.xml",
        "file:%2F%2F%2Fetc%2Fpasswd",
        "http:%2F%2F127.0.0.1:8000%2Ffeed",
        "http:%2F%2Flocalhost%2Ffeed",
        "http:%2F%2F169.254.169.254%2Flatest%2Fmeta-data%2F",
        "http:%2F%2F%5Bfd00::1%5D%2Ffeed",
        "http:%2F%2F10.0.0.7%2Ffeed",
        "not a url",
        "https:%2F%2Fexample.org%2Ffeed%00.xml",
        long.as_str(),
    ] {
        let answer = client.quickadd(url).await;

        assert_eq!(answer["numResults"], json!(0), "{url}");
        assert!(answer["error"].is_string(), "{url}");
        assert_eq!(keys(&answer), ["error", "numResults", "query"], "{url}");
    }
    app.assert_database_empty("feeds").await;
    app.assert_database_empty("subscriptions").await;

    let missing = client.post("subscription/quickadd", "").await;
    assert_bad_request(&missing, "quickadd without a URL");

    Ok(())
}

#[laravel::test]
async fn netnewswire_files_a_new_subscription_right_after_quickadd(app: Application) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    let client = Client::new(&app, &alice).await;
    let stream = client.quickadd("https:%2F%2Ffeeds.example.org%2Fnew.xml").await["streamId"]
        .as_str()
        .unwrap()
        .to_owned();

    assert_ok_body(
        &client
            .post("subscription/edit", format!("s={stream}&ac=edit&a=user/-/label/News"))
            .await,
    );
    assert_eq!(client.folders().await, ["user/-/label/News"]);
    let listed = client.subscription(&stream).await.unwrap();
    assert_eq!(
        listed["categories"],
        json!([{ "id": "user/-/label/News", "label": "News" }])
    );

    assert_ok_body(
        &client
            .post("subscription/edit", format!("s={stream}&ac=edit&t=My%20Feed"))
            .await,
    );
    assert_eq!(client.subscription(&stream).await.unwrap()["title"], "My Feed");

    Ok(())
}

#[laravel::test]
async fn subscription_edit_moves_files_unfiles_and_renames(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let client = Client::new(&app, &lib.alice).await;
    let blog = format!("feed/{}", lib.blog.id);
    let edit = async |body: &str| {
        client
            .post("subscription/edit", format!("s={blog}&ac=edit&{body}"))
            .await
    };

    assert_ok_body(&edit("r=user/-/label/Tech&a=user/-/label/News").await);
    assert_eq!(categories(&client.subscription(&blog).await.unwrap()), ["News"]);

    assert_ok_body(&edit("a=user/-/label/Daily%20Reads").await);
    assert_eq!(categories(&client.subscription(&blog).await.unwrap()), ["Daily Reads"]);

    assert_ok_body(&edit("r=user/-/label/Tech").await);
    assert_eq!(categories(&client.subscription(&blog).await.unwrap()), ["Daily Reads"]);

    assert_ok_body(&edit("r=user/-/label/Daily%20Reads").await);
    assert_eq!(client.subscription(&blog).await.unwrap()["categories"], json!([]));

    assert_ok_body(&edit("a=user/-/state/com.google/starred&t=%20Renamed%20").await);
    let renamed = client.subscription(&blog).await.unwrap();
    assert_eq!(renamed["title"], "Renamed");
    assert_eq!(renamed["categories"], json!([]));

    assert_ok_body(&edit("t=").await);
    assert_eq!(client.subscription(&blog).await.unwrap()["title"], "Renamed");
    assert_eq!(
        client.folders().await,
        [
            "user/-/label/Daily Reads",
            "user/-/label/Empty",
            "user/-/label/News",
            "user/-/label/Tech"
        ]
    );

    Ok(())
}

#[laravel::test]
async fn subscription_edit_rejects_bad_requests_and_other_accounts_feeds(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let alice = Client::new(&app, &lib.alice).await;
    let blog = format!("feed/{}", lib.blog.id);
    let bobs = format!("feed/{}", lib.bob_feed.id);

    for body in [
        format!("s={bobs}&ac=edit&t=Stolen"),
        format!("s={bobs}&ac=edit&a=user/-/label/Tech"),
        "s=feed/999999999&ac=edit&t=Nope".to_owned(),
        format!("s={blog}&ac=rename"),
        format!("s={blog}"),
        "ac=edit&t=x".to_owned(),
        "s=user/-/label/Tech&ac=edit&t=x".to_owned(),
        format!("s={blog}&ac=edit&t=Bad%00Title"),
        format!("s={blog}&ac=edit&a=user/-/label/Te%00ch"),
        format!("s={blog}&ac=edit&r=user/-/label/Te%00ch"),
        format!("s={blog}&ac=edit&a=user/-/label/"),
        "ac=subscribe&s=feed/https://feeds.example.org/a.xml&t=First".to_owned(),
    ] {
        assert_bad_request(&alice.post("subscription/edit", &body).await, &body);
    }

    let bob = Client::new(&app, &lib.bob).await;
    let bobs_listing = bob.subscription(&bobs).await.unwrap();
    assert_ne!(bobs_listing["title"], "Stolen");
    assert_eq!(bobs_listing["categories"], json!([]));
    assert_eq!(categories(&alice.subscription(&blog).await.unwrap()), ["Tech"]);
    assert_ne!(alice.subscription(&blog).await.unwrap()["title"], "Bad");
    assert_eq!(feed_count("https://feeds.example.org/a.xml").await, 0);

    Ok(())
}

#[laravel::test]
async fn an_edit_naming_one_feed_the_account_lacks_changes_none_of_them(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let own = Feed::factory().create().await?;
    create!(Subscription {
        user: &lib.alice,
        feed: &own
    })
    .await?;
    let alice = Client::new(&app, &lib.alice).await;
    let blog = format!("feed/{}", lib.blog.id);
    let bobs = format!("feed/{}", lib.bob_feed.id);

    for body in [
        format!("s={blog}&s={bobs}&ac=edit&t=Mine&t=Stolen&a=user/-/label/Moved"),
        format!(
            "s={blog}&s=feed/{}&s=feed/999999999&ac=edit&r=user/-/label/Tech",
            own.id
        ),
    ] {
        assert_bad_request(&alice.post("subscription/edit", &body).await, &body);
    }

    let listed = alice.subscription(&blog).await.unwrap();
    assert_eq!(
        (listed["title"].as_str(), categories(&listed)),
        (Some("Example Blog"), vec!["Tech".to_owned()])
    );
    assert_eq!(alice.folders().await, ["user/-/label/Empty", "user/-/label/Tech"]);

    let both = format!("s={blog}&s=feed/{}&ac=edit&t=One&t=Two&a=user/-/label/Both", own.id);
    assert_ok_body(&alice.post("subscription/edit", &both).await);
    for (stream, title) in [(blog.clone(), "One"), (format!("feed/{}", own.id), "Two")] {
        let listed = alice.subscription(&stream).await.unwrap();
        assert_eq!(
            (listed["title"].as_str(), categories(&listed)),
            (Some(title), vec!["Both".to_owned()])
        );
    }

    Ok(())
}

#[laravel::test]
async fn folder_names_are_capped_at_255_characters_in_every_write(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let alice = Client::new(&app, &lib.alice).await;
    let blog = format!("feed/{}", lib.blog.id);
    let longest = "é".repeat(255);
    let too_long = "é".repeat(256);
    let huge = laravel::str::random(3_000);

    for body in [
        format!("s={blog}&ac=edit&a=user/-/label/{too_long}"),
        format!("s={blog}&ac=edit&a=user/-/label/{huge}"),
        format!("s={blog}&ac=edit&r=user/-/label/{too_long}"),
    ] {
        assert_bad_request(&alice.post("subscription/edit", &body).await, "subscription/edit");
    }
    for body in [
        format!("s=user/-/label/Tech&dest=user/-/label/{too_long}"),
        format!("s=user/-/label/Tech&dest=user/-/label/{huge}"),
        format!("s=user/-/label/{too_long}&dest=user/-/label/Other"),
    ] {
        assert_bad_request(&alice.post("rename-tag", &body).await, "rename-tag");
    }
    assert_bad_request(
        &alice.post("disable-tag", format!("s=user/-/label/{too_long}")).await,
        "disable-tag",
    );
    assert_eq!(categories(&alice.subscription(&blog).await.unwrap()), ["Tech"]);
    assert_eq!(alice.folders().await, ["user/-/label/Empty", "user/-/label/Tech"]);

    assert_ok_body(
        &alice
            .post(
                "subscription/edit",
                format!("s={blog}&ac=edit&a=user/-/label/{longest}"),
            )
            .await,
    );
    assert_eq!(
        categories(&alice.subscription(&blog).await.unwrap()),
        [longest.as_str()]
    );
    assert_ok_body(
        &alice
            .post("rename-tag", format!("s=user/-/label/{longest}&dest=user/-/label/Long"))
            .await,
    );
    assert_eq!(categories(&alice.subscription(&blog).await.unwrap()), ["Long"]);

    Ok(())
}

#[laravel::test]
async fn unsubscribing_one_account_leaves_the_other_syncing_and_keeps_its_own_state(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    create!(Subscription {
        user: &lib.bob,
        feed: &lib.blog
    })
    .await?;
    let alice = Client::new(&app, &lib.alice).await;
    let bob = Client::new(&app, &lib.bob).await;
    let blog = format!("feed/{}", lib.blog.id);
    set_state(&lib.alice, &lib.items[0], Some(true), Some(true)).await;

    assert_ok_body(
        &alice
            .post("subscription/edit", format!("s={blog}&ac=unsubscribe"))
            .await,
    );
    assert_ok_body(
        &alice
            .post("subscription/edit", format!("s={blog}&ac=unsubscribe"))
            .await,
    );
    assert_ok_body(
        &alice
            .post(
                "subscription/edit",
                format!("s=feed/{}&ac=unsubscribe", lib.bob_feed.id),
            )
            .await,
    );

    assert!(alice.subscription(&blog).await.is_none());
    assert!(bob.subscription(&format!("feed/{}", lib.bob_feed.id)).await.is_some());
    let bobs_stream = app
        .get(format!("/reader/api/0/stream/contents/feed%2F{}?n=20", lib.blog.id))
        .reader(&bob.auth)
        .await;
    assert_eq!(bobs_stream.json()["items"].as_array().unwrap().len(), 5);
    let alices_item = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&alice.auth)
        .form_body(format!("i={}", long_id(lib.items[0].id)))
        .await;
    assert_eq!(alices_item.json()["items"], json!([]));

    alice.quickadd("https:%2F%2Fexample.org%2Ffeed.xml").await;
    let restored = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&alice.auth)
        .form_body(format!("i={}", long_id(lib.items[0].id)))
        .await;
    let categories = restored.json()["items"][0]["categories"].clone();
    assert!(categories.as_array().unwrap().contains(&json!(READ)));
    assert!(categories.as_array().unwrap().contains(&json!(STARRED)));

    Ok(())
}

#[laravel::test]
async fn rename_tag_renames_only_the_accounts_own_folder(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let alice = Client::new(&app, &lib.alice).await;
    let bob = Client::new(&app, &lib.bob).await;
    let blog = format!("feed/{}", lib.blog.id);

    assert_ok_body(
        &alice
            .post("rename-tag", "s=user/-/label/Tech&dest=user/-/label/Daily%20News")
            .await,
    );
    assert_eq!(alice.folders().await, ["user/-/label/Daily News", "user/-/label/Empty"]);
    assert_eq!(categories(&alice.subscription(&blog).await.unwrap()), ["Daily News"]);

    assert_ok_body(
        &alice
            .post("rename-tag", "s=user/-/label/Empty&dest=user/-/label/Empty")
            .await,
    );
    for body in [
        "s=user/-/label/Empty&dest=user/-/label/Daily%20News",
        "s=user/-/label/Nope&dest=user/-/label/Other",
        "s=user/-/label/Nope&dest=user/-/label/Nope",
        "s=user/-/label/Empty&dest=user/-/state/com.google/starred",
        "s=feed/1&dest=user/-/label/Other",
        "s=user/-/label/Empty",
        "s=user/-/label/Empty&dest=user/-/label/Bad%00Name",
    ] {
        assert_bad_request(&alice.post("rename-tag", body).await, body);
    }
    assert_bad_request(
        &bob.post("rename-tag", "s=user/-/label/Empty&dest=user/-/label/Mine")
            .await,
        "Bob renames Alice's folder",
    );
    assert_eq!(alice.folders().await, ["user/-/label/Daily News", "user/-/label/Empty"]);

    Ok(())
}

#[laravel::test]
async fn disable_tag_deletes_folders_and_leaves_their_feeds_unfiled(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let alice = Client::new(&app, &lib.alice).await;
    let bob = Client::new(&app, &lib.bob).await;
    let blog = format!("feed/{}", lib.blog.id);
    alice
        .post("rename-tag", "s=user/-/label/Tech&dest=user/-/label/Daily%20News")
        .await
        .assert_ok();

    assert_ok_body(&bob.post("disable-tag", "s=user/-/label/Daily News").await);
    assert_eq!(alice.folders().await, ["user/-/label/Daily News", "user/-/label/Empty"]);

    assert_ok_body(&alice.post("disable-tag", "s=user/-/label/Daily News").await);
    assert_eq!(alice.folders().await, ["user/-/label/Empty"]);
    assert_eq!(alice.subscription(&blog).await.unwrap()["categories"], json!([]));

    assert_ok_body(
        &alice
            .post("disable-tag", "s=user/-/label/Nope&s=user/-/label/Empty")
            .await,
    );
    assert_eq!(alice.folders().await, Vec::<String>::new());
    assert!(alice.subscription(&blog).await.is_some());

    for body in [
        "",
        "s=feed/1",
        "s=user/-/state/com.google/starred",
        "s=user/-/label/Empty&s=feed/1",
        "s=user/-/label/Bad%00Name",
    ] {
        assert_bad_request(&alice.post("disable-tag", body).await, body);
    }

    Ok(())
}

#[laravel::test]
async fn disable_tag_deletes_the_folder_netnewswire_names_unencoded_and_never_its_prefix(
    app: Application,
) -> laravel::Result<()> {
    let alice = User::factory().create().await?;
    for name in ["News", "News & Politics", "C", "C++", "Café", "Caf%C3%A9", "100%"] {
        create!(Folder {
            user: &alice,
            name: name
        })
        .await?;
    }
    let client = Client::new(&app, &alice).await;
    let folders = async || -> Vec<String> {
        let mut names: Vec<String> = client
            .folders()
            .await
            .iter()
            .map(|id| id.strip_prefix("user/-/label/").unwrap().to_owned())
            .collect();
        names.sort();
        names
    };

    for (raw, left) in [
        ("News & Politics", vec!["100%", "C", "C++", "Caf%C3%A9", "Café", "News"]),
        ("C++", vec!["100%", "C", "Caf%C3%A9", "Café", "News"]),
        ("Caf%C3%A9", vec!["100%", "C", "Café", "News"]),
        ("100%", vec!["C", "Café", "News"]),
        ("News & Politics", vec!["C", "Café", "News"]),
        ("C++", vec!["C", "Café", "News"]),
    ] {
        assert_ok_body(&client.post("disable-tag", format!("s=user/-/label/{raw}")).await);
        assert_eq!(folders().await, left, "after deleting {raw:?} as NetNewsWire sends it");
    }

    assert_ok_body(&client.post("disable-tag", "s=user%2F-%2Flabel%2FCaf%C3%A9").await);
    assert_eq!(folders().await, ["C", "News"]);

    Ok(())
}

#[laravel::test]
async fn subscription_writes_need_the_accounts_write_token(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let blog = format!("feed/{}", lib.blog.id);

    for (path, body) in [
        (
            "subscription/quickadd",
            "quickadd=https:%2F%2Ffeeds.example.org%2Fx.xml".to_owned(),
        ),
        ("subscription/edit", format!("s={blog}&ac=edit&t=x")),
        ("subscription/edit", format!("s={blog}&ac=unsubscribe")),
        ("rename-tag", "s=user/-/label/Tech&dest=user/-/label/x".to_owned()),
        ("disable-tag", "s=user/-/label/Tech".to_owned()),
    ] {
        let path = format!("/reader/api/0/{path}");
        let wrong = app.post(&path).reader(&auth).form_body(format!("{body}&T=wrong")).await;
        wrong.assert_unauthorized();
        assert_eq!(wrong.text(), "Unauthorized!", "{path}");

        app.post(&path).form_body(body.clone()).await.assert_unauthorized();
    }

    let client = Client::new(&app, &lib.alice).await;
    assert_eq!(client.folders().await, ["user/-/label/Empty", "user/-/label/Tech"]);
    assert_eq!(categories(&client.subscription(&blog).await.unwrap()), ["Tech"]);
    app.assert_database_count("feeds", 2).await;

    let untokened = app
        .post("/reader/api/0/disable-tag")
        .reader(&auth)
        .form_body("s=user/-/label/Empty&T=")
        .await;
    assert_ok_body(&untokened);

    Ok(())
}

//! The NetNewsWire and Newsboat request sequences of CONTRACT.md section 9, replayed against one
//! account, then a second account on the same feed.

mod support;

use app::actions::app_passwords;
use app::models::Subscription;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::Value;
use support::{FORM, ReaderRequest, item_refs, library, long_id, sign_in};

const READING_LIST: &str = "user/-/state/com.google/reading-list";
const READ: &str = "user/-/state/com.google/read";
const STARRED: &str = "user/-/state/com.google/starred";

async fn client_login(app: &Application, body: String) -> String {
    let response = app
        .post("/accounts/ClientLogin")
        .header("content-type", FORM)
        .body(body)
        .await;
    response.assert_ok();
    let text = response.text();
    let auth = text
        .strip_prefix("SID=")
        .unwrap()
        .split('\n')
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(text, format!("SID={auth}\nLSID=null\nAuth={auth}\n"));

    auth
}

fn item_ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

fn categories_of<'a>(items: &'a Value, id: &str) -> Vec<&'a str> {
    let item = items.as_array().unwrap().iter().find(|item| item["id"] == id).unwrap();

    item["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|category| category.as_str().unwrap())
        .collect()
}

#[laravel::test]
async fn netnewswire_and_newsboat_see_the_same_articles_and_each_others_changes(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let (_, nnw_secret) = app_passwords::issue(&lib.alice, "netnewswire").await?;
    let (_, newsboat_secret) = app_passwords::issue(&lib.alice, "newsboat").await?;
    let [one, two, three, four, five] = &lib.items[..] else {
        unreachable!()
    };
    let feed = format!("feed/{}", lib.blog.id);

    // NetNewsWire signs in, lists the library and reconciles unread and starred ids page by page.
    let nnw = client_login(&app, format!("Email=alice%40example.org&Passwd={nnw_secret}")).await;
    let nnw_t = app.get("/reader/api/0/token").reader(&nnw).await.text();
    let nnw_t = nnw_t.strip_suffix('\n').unwrap();

    let subscriptions = app
        .get("/reader/api/0/subscription/list?output=json")
        .reader(&nnw)
        .await
        .json();
    assert_eq!(subscriptions["subscriptions"][0]["id"], feed);
    assert_eq!(
        subscriptions["subscriptions"][0]["categories"],
        json!([{ "id": "user/-/label/Tech", "label": "Tech" }])
    );
    let tags = app.get("/reader/api/0/tag/list?output=json").reader(&nnw).await.json();
    assert!(
        tags["tags"]
            .as_array()
            .unwrap()
            .contains(&json!({ "id": "user/-/label/Tech", "type": "folder" }))
    );

    let unread_path = format!("/reader/api/0/stream/items/ids?n=2&output=json&s={READING_LIST}&xt={READ}");
    let mut unread = Vec::new();
    let mut continuation: Option<String> = None;
    loop {
        let path = match &continuation {
            Some(c) => format!("{unread_path}&c={c}"),
            None => unread_path.clone(),
        };
        let page = app.get(path).reader(&nnw).await;
        page.assert_ok();
        unread.extend(item_refs(&page));
        let next = page.json()["continuation"].as_str().map(str::to_owned);
        assert_ne!(next.as_deref(), Some(""));
        assert_ne!(next, continuation);
        match next {
            Some(next) => continuation = Some(next),
            None => break,
        }
    }
    assert_eq!(
        unread,
        support::ids(&[five.clone(), four.clone(), two.clone(), one.clone()])
    );
    let starred = app
        .get(format!("/reader/api/0/stream/items/ids?n=1000&output=json&s={STARRED}"))
        .reader(&nnw)
        .await;
    assert_eq!(item_refs(&starred), [five.id.to_string()]);

    let body = lib
        .items
        .iter()
        .rev()
        .map(|item| format!("i={}", long_id(item)))
        .collect::<Vec<_>>()
        .join("&");
    let contents = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&nnw)
        .form_body(format!("T={nnw_t}&output=json&{body}"))
        .await
        .json();
    assert!(contents["updated"].is_i64());
    let nnw_items = contents["items"].clone();
    assert_eq!(item_ids(&nnw_items).len(), 5);
    assert!(categories_of(&nnw_items, &long_id(three)).contains(&READ));

    // Newsboat signs in separately and opens the feed stream directly, without `output`.
    let newsboat = client_login(
        &app,
        format!("Email=alice%40example.org&Passwd={newsboat_secret}&source=Newsboat%2F2.41"),
    )
    .await;
    let newsboat_subscriptions = app
        .get("/reader/api/0/subscription/list?output=json")
        .reader(&newsboat)
        .await
        .json();
    assert_eq!(newsboat_subscriptions["subscriptions"][0]["title"], "Example Blog");
    assert_eq!(
        newsboat_subscriptions["subscriptions"][0]["categories"][0]["label"],
        "Tech"
    );
    let stream_path = format!("/reader/api/0/stream/contents/feed%2F{}?n=20", lib.blog.id);
    let newsboat_items = app.get(&stream_path).reader(&newsboat).await.json()["items"].clone();
    assert_eq!(item_ids(&newsboat_items), item_ids(&nnw_items));
    assert_eq!(newsboat_items[2]["title"], nnw_items[2]["title"]);
    assert_eq!(newsboat_items[2]["summary"], nnw_items[2]["summary"]);

    // NetNewsWire marks item 1 read and stars item 2; Newsboat sees both after its next sync.
    for body in [
        format!("T={nnw_t}&i={}&a={READ}", long_id(one)),
        format!("T={nnw_t}&i={}&a={STARRED}", long_id(two)),
    ] {
        let response = app.post("/reader/api/0/edit-tag").reader(&nnw).form_body(body).await;
        assert_eq!(response.text(), "OK");
    }
    let newsboat_items = app.get(&stream_path).reader(&newsboat).await.json()["items"].clone();
    assert!(categories_of(&newsboat_items, &long_id(one)).contains(&READ));
    let newsboat_starred = app
        .get("/reader/api/0/stream/contents/user/-/state/com.google/starred?n=20")
        .reader(&newsboat)
        .await
        .json();
    assert_eq!(item_ids(&newsboat_starred["items"]), [long_id(five), long_id(two)]);

    // Newsboat marks item 4 read and stars item 3, echoing its ids and a token ending in "\n".
    let newsboat_t = app.get("/reader/api/0/token").reader(&newsboat).await.text();
    for body in [
        format!(
            "i={}&a={READ}&r=user/-/state/com.google/kept-unread&ac=edit&T={newsboat_t}",
            long_id(four)
        ),
        format!("i={}&a={STARRED}&ac=edit&T={newsboat_t}", long_id(three)),
    ] {
        let response = app
            .post("/reader/api/0/edit-tag")
            .reader(&newsboat)
            .form_body(body)
            .await;
        assert_eq!(response.text().as_bytes(), b"OK");
    }

    let unread = app
        .get(format!(
            "/reader/api/0/stream/items/ids?n=1000&output=json&s={READING_LIST}&xt={READ}"
        ))
        .reader(&nnw)
        .await;
    assert_eq!(item_refs(&unread), support::ids(&[five.clone(), two.clone()]));
    let starred = app
        .get(format!("/reader/api/0/stream/items/ids?n=1000&output=json&s={STARRED}"))
        .reader(&nnw)
        .await;
    assert_eq!(
        item_refs(&starred),
        support::ids(&[five.clone(), three.clone(), two.clone()])
    );

    Ok(())
}

#[laravel::test]
async fn a_second_account_on_the_same_feed_keeps_its_own_unread_count_and_stars(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    create!(Subscription {
        user: &lib.bob,
        feed: &lib.blog
    })
    .await?;
    let alice = sign_in(&app, &lib.alice).await;
    let bob = sign_in(&app, &lib.bob).await;
    let alice_t = support::action_token(&app, &alice).await;
    let unread = async |auth: &str| {
        app.get("/reader/api/0/unread-count").reader(auth).await.json()["unreadcounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == format!("feed/{}", lib.blog.id))
            .unwrap()["count"]
            .as_i64()
            .unwrap()
    };
    let starred = async |auth: &str| {
        item_refs(
            &app.get(format!("/reader/api/0/stream/items/ids?s={STARRED}"))
                .reader(auth)
                .await,
        )
    };

    assert_eq!((unread(&alice).await, unread(&bob).await), (4, 5));
    assert_eq!(starred(&bob).await, Vec::<String>::new());

    app.post("/reader/api/0/mark-all-as-read")
        .reader(&alice)
        .form_body(format!("s=feed/{}&T={alice_t}", lib.blog.id))
        .await
        .assert_ok();
    app.post("/reader/api/0/edit-tag")
        .reader(&alice)
        .form_body(format!("T={alice_t}&i={}&a={STARRED}", lib.items[0].id))
        .await
        .assert_ok();

    assert_eq!((unread(&alice).await, unread(&bob).await), (0, 5));
    assert_eq!(
        starred(&alice).await,
        support::ids(&[lib.items[4].clone(), lib.items[0].clone()])
    );
    assert_eq!(starred(&bob).await, Vec::<String>::new());

    Ok(())
}

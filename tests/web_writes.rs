//! Every write the reader makes is behind the browser's sign-in, its CSRF protection and the account its tab
//! was drawn for.

mod support;

use app::actions::app_passwords;
use app::models::AppPassword;
use laravel::http::client;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use support::{Library, inertia_form, library, state, visit};

/// Sign-out and each of the reader's writes on Alice's library, as its page sends them.
fn writes(app: &Application, library: &Library, app_password_id: i64) -> Vec<TestRequest> {
    let (feed, entry) = (library.blog.id, library.items[0].id);

    vec![
        inertia_form(app.delete("/app/session"), json!({})),
        inertia_form(
            app.post("/app/subscriptions"),
            json!({ "url": "https://example.org/new.xml" }),
        ),
        inertia_form(
            app.patch(format!("/app/subscriptions/{feed}")),
            json!({ "title": "Renamed" }),
        ),
        inertia_form(app.delete(format!("/app/subscriptions/{feed}")), json!({})),
        inertia_form(app.post(format!("/app/subscriptions/{feed}/refresh")), json!({})),
        inertia_form(app.patch("/app/folders/Tech"), json!({ "name": "Renamed" })),
        inertia_form(app.delete("/app/folders/Tech"), json!({})),
        inertia_form(
            app.patch(format!("/app/entries/{entry}/state")),
            json!({ "read": true }),
        ),
        inertia_form(
            app.post("/app/stream-reads"),
            json!({ "all": true, "cutoff": "2100-01-01T00:00:00Z" }),
        ),
        inertia_form(app.post("/app/app-passwords"), json!({ "label": "Stolen" })),
        inertia_form(app.delete(format!("/app/app-passwords/{app_password_id}")), json!({})),
    ]
}

async fn existing_app_password_id(library: &Library) -> i64 {
    app_passwords::issue(&library.alice, "Existing").await.unwrap();
    AppPassword::first_where(AppPassword::user_id.eq(library.alice.id))
        .await
        .unwrap()
        .unwrap()
        .id
}

/// Nothing any of the writes would have changed has changed.
async fn assert_unchanged(app: &Application, library: &Library, app_password_id: i64) {
    app.assert_database_has(
        "subscriptions",
        json!({ "user_id": library.alice.id, "feed_id": library.blog.id, "title": null }),
    )
    .await;
    app.assert_database_has("folders", json!({ "user_id": library.alice.id, "name": "Tech" }))
        .await;
    app.assert_database_missing("feeds", json!({ "url": "https://example.org/new.xml" }))
        .await;
    app.assert_database_has("app_passwords", json!({ "id": app_password_id }))
        .await;
    app.assert_database_missing("app_passwords", json!({ "label": "Stolen" }))
        .await;
    assert_eq!(state(&library.alice, &library.items[0]).await, None);
}

#[laravel::test]
async fn a_guest_is_sent_to_sign_in_and_nothing_changes(app: Application) {
    let library = library().await;
    let app_password_id = existing_app_password_id(&library).await;
    let http = client::fake().with("*", "");

    for write in writes(&app, &library, app_password_id) {
        write.await.assert_redirect_to("/app/login");
    }

    http.assert_nothing_sent();
    assert_unchanged(&app, &library, app_password_id).await;
}

#[laravel::test]
async fn a_cross_site_write_without_the_xsrf_token_is_refused(app: Application) {
    let library = library().await;
    let app_password_id = existing_app_password_id(&library).await;
    let http = client::fake().with("*", "");
    let page = app.get("/app").acting_as(&library.alice).await;

    for write in writes(&app, &library, app_password_id) {
        write
            .acting_as(&library.alice)
            .with_cookies_from(&page)
            .header("sec-fetch-site", "cross-site")
            .await
            .assert_forbidden();
    }
    http.assert_nothing_sent();
    assert_unchanged(&app, &library, app_password_id).await;
}

/// Alice has signed in on the browser since Bob's tab was drawn: the tab's visits and writes load `/app` afresh
/// instead of running.
#[laravel::test]
async fn a_tab_drawn_for_another_account_is_sent_to_the_reader_and_nothing_changes(app: Application) {
    let library = library().await;
    let app_password_id = existing_app_password_id(&library).await;
    let alice = &library.alice;
    let http = client::fake().with("*", "");
    let drawn_for = |request: TestRequest, account: i64| {
        request
            .acting_as(alice)
            .header("x-offprint-account", account.to_string())
    };

    for write in writes(&app, &library, app_password_id) {
        drawn_for(write, library.bob.id)
            .await
            .assert_status(409)
            .assert_header("x-inertia-location", "/app");
    }
    http.assert_nothing_sent();
    assert_unchanged(&app, &library, app_password_id).await;

    let version = app
        .get("/app")
        .acting_as(alice)
        .await
        .assert_inertia()
        .page()
        .version
        .clone();
    drawn_for(visit(&app, "/app/starred", &version), library.bob.id)
        .await
        .assert_status(409)
        .assert_header("x-inertia-location", "/app");
    drawn_for(visit(&app, "/app/starred", &version), alice.id)
        .await
        .assert_inertia()
        .component("stream");
}

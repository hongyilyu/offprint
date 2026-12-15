//! Every write the reader makes is behind the browser's sign-in and its CSRF protection.

mod support;

use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use support::{Library, State, inertia_form, library, state, xsrf_token};

/// Each of the reader's writes on Alice's library, as its page sends it.
fn writes(app: &Application, library: &Library) -> Vec<TestRequest> {
    let entry = library.items[0].id;

    vec![
        inertia_form(
            app.patch(format!("/app/entries/{entry}/state")),
            json!({ "read": true }),
        ),
        inertia_form(
            app.post("/app/stream-reads"),
            json!({ "all": true, "cutoff": "2100-01-01T00:00:00Z" }),
        ),
    ]
}

/// Nothing any of the writes would have changed has changed.
async fn assert_unchanged(library: &Library) {
    assert_eq!(state(&library.alice, &library.items[0]).await, None);
}

#[laravel::test]
async fn a_guest_is_sent_to_sign_in_and_nothing_changes(app: Application) {
    let library = library().await;

    for write in writes(&app, &library) {
        write.await.assert_redirect_to("/app/login");
    }

    assert_unchanged(&library).await;
}

#[laravel::test]
async fn a_cross_site_write_needs_the_xsrf_token_from_the_cookie(app: Application) {
    let library = library().await;
    let page = app.get("/app").acting_as(&library.alice).await;

    for write in writes(&app, &library) {
        write
            .acting_as(&library.alice)
            .with_cookies_from(&page)
            .header("sec-fetch-site", "cross-site")
            .await
            .assert_forbidden();
    }
    assert_unchanged(&library).await;

    let entry = &library.items[0];
    inertia_form(
        app.patch(format!("/app/entries/{}/state", entry.id)),
        json!({ "starred": true }),
    )
    .acting_as(&library.alice)
    .with_cookies_from(&page)
    .header("sec-fetch-site", "cross-site")
    .header("x-xsrf-token", xsrf_token(&page))
    .from("/app")
    .await
    .assert_redirect_back_without_errors();
    assert_eq!(
        state(&library.alice, entry).await,
        Some(State {
            is_read: false,
            is_starred: true
        })
    );
}

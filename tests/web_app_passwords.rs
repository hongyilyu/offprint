//! Generating, listing, and revoking app passwords from the web reader's "Set up a reader" dialog.

mod support;

use app::actions::app_passwords::{self, Issued};
use app::models::{AppPassword, User};
use laravel::model::create;
use laravel::testing::{TestResponse, prelude::*};
use support::{client_login, inertia_form, visit};

async fn reload_app_passwords(app: &Application, user: &User, version: &str) -> TestResponse {
    visit(app, "/app", version)
        .acting_as(user)
        .header("x-inertia-partial-component", "stream")
        .header("x-inertia-partial-data", "app_passwords")
        .await
}

#[laravel::test]
async fn one_click_returns_a_working_app_password_directly_and_lists_only_this_accounts(
    app: Application,
) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org" }).await?;
    let bob = create!(User::factory() { email: "bob@example.org" }).await?;
    app_passwords::issue(&bob, "Bob's reader").await?;

    let initial = app.get("/app").acting_as(&alice).await;
    let initial_page = initial.assert_inertia();
    initial_page.missing("app_passwords").missing_flash("app_password");
    let version = initial_page.page().version.clone();

    let created = app
        .post("/app/app-passwords")
        .acting_as(&alice)
        .with_cookies_from(&initial)
        .json(json!({ "label": null }))
        .await;
    created.assert_created().assert_header("cache-control", "no-store");

    let body = created.json();
    let secret = body["secret"].as_str().unwrap().to_owned();
    assert_eq!(body["label"].as_str(), Some("Reader 1"));
    assert!(body["id"].as_i64().is_some());
    assert!(body["created_at"].as_str().is_some());

    // The generated secret signs a native client in through ClientLogin.
    let token = client_login(&app, format!("Email=alice%40example.org&Passwd={secret}")).await;
    assert_eq!(
        app_passwords::user_for_token(&token).await?.map(|u| u.id),
        Some(alice.id)
    );

    // The secret is never flashed into the session, and the list only includes Alice's passwords.
    let reloaded = reload_app_passwords(&app, &alice, &version).await;
    reloaded
        .assert_inertia()
        .missing_flash("app_password")
        .has_count("app_passwords", 1)
        .first("app_passwords", |item| {
            item.has("id")
                .equals("label", "Reader 1")
                .has("created_at")
                .missing("secret")
                .missing("secret_hash")
                .missing("token_hash")
        });

    Ok(())
}

#[laravel::test]
async fn a_guest_json_request_is_unauthorized(app: Application) {
    app.post("/app/app-passwords")
        .json(json!({}))
        .await
        .assert_unauthorized();

    app.assert_database_empty("app_passwords").await;
}

#[laravel::test]
async fn repeated_one_click_generations_pick_the_next_unused_label(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org" }).await?;

    for expected in ["Reader 1", "Reader 2"] {
        let created = app
            .post("/app/app-passwords")
            .acting_as(&alice)
            .json(json!({ "label": "   " }))
            .await;
        created.assert_created();
        assert_eq!(created.json()["label"].as_str(), Some(expected));
        app.assert_database_has("app_passwords", json!({ "user_id": alice.id, "label": expected }))
            .await;
    }

    let first = AppPassword::first_where(AppPassword::user_id.eq(alice.id) & AppPassword::label.eq("Reader 1"))
        .await?
        .unwrap();
    inertia_form(
        app.delete(format!("/app/app-passwords/{}", first.id)).acting_as(&alice),
        json!({}),
    )
    .from("/app")
    .await
    .assert_redirect_back_without_errors();

    let created = app.post("/app/app-passwords").acting_as(&alice).json(json!({})).await;
    created.assert_created();
    assert_eq!(created.json()["label"].as_str(), Some("Reader 1"));

    app.assert_database_has("app_passwords", json!({ "user_id": alice.id, "label": "Reader 1" }))
        .await;
    app.assert_database_has("app_passwords", json!({ "user_id": alice.id, "label": "Reader 2" }))
        .await;

    Ok(())
}

#[laravel::test]
async fn custom_labels_are_trimmed_validated_and_unique_per_account(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org" }).await?;
    let bob = create!(User::factory() { email: "bob@example.org" }).await?;

    let created = app
        .post("/app/app-passwords")
        .acting_as(&alice)
        .json(json!({ "label": "  iPhone NetNewsWire  " }))
        .await;
    created.assert_created();
    assert_eq!(created.json()["label"].as_str(), Some("iPhone NetNewsWire"));
    app.assert_database_has(
        "app_passwords",
        json!({ "user_id": alice.id, "label": "iPhone NetNewsWire" }),
    )
    .await;

    let duplicate = app
        .post("/app/app-passwords")
        .acting_as(&alice)
        .json(json!({ "label": "iPhone NetNewsWire" }))
        .await;
    duplicate
        .assert_unprocessable()
        .assert_invalid(&["label"])
        .assert_invalid_messages(&[("label", "You already have an app password with this label.")]);

    // Another account may reuse the same label.
    app.post("/app/app-passwords")
        .acting_as(&bob)
        .json(json!({ "label": "iPhone NetNewsWire" }))
        .await
        .assert_created();
    app.assert_database_has(
        "app_passwords",
        json!({ "user_id": bob.id, "label": "iPhone NetNewsWire" }),
    )
    .await;

    for invalid_label in [
        "é".repeat(256),
        "\u{001b}[31mred".to_owned(),
        "line1\nline2".to_owned(),
        "bad\0label".to_owned(),
    ] {
        app.post("/app/app-passwords")
            .acting_as(&alice)
            .json(json!({ "label": invalid_label }))
            .await
            .assert_unprocessable()
            .assert_invalid(&["label"]);
    }

    Ok(())
}

#[laravel::test]
async fn an_account_cannot_exceed_the_app_password_cap(app: Application) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org" }).await?;
    for n in 1..=AppPassword::MAX_PER_ACCOUNT {
        app_passwords::issue(&alice, &format!("Reader {n}")).await?;
    }

    app.post("/app/app-passwords")
        .acting_as(&alice)
        .json(json!({}))
        .await
        .assert_unprocessable()
        .assert_invalid(&["label"]);

    app.assert_database_count("app_passwords", AppPassword::MAX_PER_ACCOUNT as u64)
        .await;

    Ok(())
}

#[laravel::test]
async fn revoking_is_idempotent_and_deletes_only_the_signed_in_accounts_app_password(
    app: Application,
) -> laravel::Result<()> {
    let alice = create!(User::factory() { email: "alice@example.org" }).await?;
    let bob = create!(User::factory() { email: "bob@example.org" }).await?;

    let alice_secret = app_passwords::issue(&alice, "phone").await?;
    let alice_token = app_passwords::sign_in(&alice.email, &alice_secret).await?.unwrap();
    let alice_row = AppPassword::first_where(AppPassword::user_id.eq(alice.id))
        .await?
        .unwrap();

    app_passwords::issue(&bob, "phone").await?;
    let bob_row = AppPassword::first_where(AppPassword::user_id.eq(bob.id))
        .await?
        .unwrap();

    // Alice cannot revoke Bob's app password or a missing id, and neither lands her on a 404 page.
    for id in [bob_row.id, 999_999_999] {
        inertia_form(
            app.delete(format!("/app/app-passwords/{id}")).acting_as(&alice),
            json!({}),
        )
        .from("/app")
        .await
        .assert_redirect_back_without_errors();
    }
    app.assert_database_has("app_passwords", json!({ "id": bob_row.id }))
        .await;

    // Alice revokes her own, invalidating its ClientLogin token; revoking it again is a no-op redirect.
    for _ in 0..2 {
        inertia_form(
            app.delete(format!("/app/app-passwords/{}", alice_row.id))
                .acting_as(&alice),
            json!({}),
        )
        .from("/app")
        .await
        .assert_redirect_back_without_errors();
    }

    app.assert_database_missing("app_passwords", json!({ "id": alice_row.id }))
        .await;
    assert!(app_passwords::user_for_token(&alice_token).await?.is_none());

    Ok(())
}

#[test]
fn issued_debug_redacts_secret() {
    let issued = Issued {
        id: 1,
        label: "Reader 1".to_owned(),
        secret: "super-secret-value".to_owned(),
        created_at: "2026-12-13T12:00:00Z".parse().unwrap(),
    };

    let formatted = format!("{issued:?}");
    assert!(!formatted.contains("super-secret-value"));
    assert!(formatted.contains("[REDACTED]"));
}

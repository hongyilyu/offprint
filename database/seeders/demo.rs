use laravel::db::seeder;
use laravel::model::create;
use laravel::prelude::*;
use laravel::time::Timestamp;

use crate::actions::entry_states::{self, StateChange};
use crate::models::{Entry, Feed, Folder, Subscription, User};

/// Seed two demo accounts that share one feed, for trying native clients locally:
/// `db:seed demo`, then `app-password:create alice@example.org newsboat` prints a secret to sign in with.
///
/// Alice and Bob both follow the shared feed under their own titles and folders, and only Alice
/// follows the second feed. Four shared entries arrived at the same instant, so paging across equal
/// crawl times shows up in a real client. Alice has read the oldest shared entry and Bob has starred
/// the first burst entry. The browser password for both accounts is `password`.
#[seeder(without_events)]
pub async fn demo() -> laravel::Result<()> {
    let alice = create!(User {
        name: "Alice",
        email: "alice@example.org",
        password: "password"
    })
    .await?;
    let bob = create!(User {
        name: "Bob",
        email: "bob@example.org",
        password: "password"
    })
    .await?;

    let tech = create!(Folder {
        user: &alice,
        name: "Tech"
    })
    .await?;
    create!(Folder {
        user: &alice,
        name: "Empty"
    })
    .await?;
    let reading = create!(Folder {
        user: &bob,
        name: "Reading"
    })
    .await?;

    let shared = create!(Feed {
        url: "https://offprint.example/shared.xml?format=rss",
        title: "Shared Feed",
        site_url: "https://offprint.example/",
    })
    .await?;
    let solo = create!(Feed {
        url: "https://offprint.example/alice-only.xml",
        title: "Alice's Feed",
        site_url: "https://offprint.example/alice/",
    })
    .await?;

    create!(Subscription {
        user: &alice,
        feed: &shared,
        folder: &tech
    })
    .await?;
    create!(Subscription {
        user: &alice,
        feed: &solo
    })
    .await?;
    create!(Subscription {
        user: &bob,
        feed: &shared,
        folder: &reading,
        title: "Bob's Shared Feed"
    })
    .await?;

    let now = laravel::now().timestamp();
    let burst = now - 1.hour();
    let shared_entries = [
        (now - 72.hours(), "An older article"),
        (now - 24.hours(), "Yesterday's article"),
        (burst, "Burst article one"),
        (burst, "Burst article two"),
        (burst, "Burst article three"),
        (burst, "Burst article four"),
    ];
    let mut shared_ids = Vec::new();
    for (index, (seen, title)) in shared_entries.into_iter().enumerate() {
        shared_ids.push(article(&shared, index, seen, title).await?.id);
    }
    for (index, title) in ["Alice's first", "Alice's second", "Alice's third"]
        .into_iter()
        .enumerate()
    {
        article(&solo, index, now - (index as i64 + 1).hours(), title).await?;
    }

    let read = StateChange {
        read: Some(true),
        starred: None,
    };
    let starred = StateChange {
        read: None,
        starred: Some(true),
    };
    entry_states::change(alice.id, &shared_ids[..1], read).await?;
    entry_states::change(bob.id, &shared_ids[2..3], starred).await?;

    Ok(())
}

async fn article(feed: &Feed, index: usize, first_seen_at: Timestamp, title: &str) -> laravel::Result<Entry> {
    let url = format!("{}posts/{}", feed.site_url.as_deref().unwrap_or_default(), index + 1);

    create!(Entry {
        feed,
        source_item_key: &url,
        url: &url,
        title,
        author: "offprint",
        content_html: format!("<p>{title}, seeded for trying clients.</p>"),
        published_at: first_seen_at - 5.minutes(),
        first_seen_at,
    })
    .await
}

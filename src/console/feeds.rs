use laravel::console::{Console, command};
use laravel::db;

use crate::actions::feeds::{self, DueFeed};
use crate::models::Feed;

/// Refresh the feeds that are due now, as the server's poller does, or one feed whether or not it's due.
#[command("feeds:refresh")]
pub async fn refresh_feeds(
    /// Refresh only the feed with this id, even when nobody subscribes to it or it isn't due.
    #[arg(long)]
    feed: Option<i64>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(feed_id) = feed else {
        return match feeds::refresh_due_feeds().await? {
            Some(count) => {
                console.success(format!("Refreshed {count} due feeds."));
                Ok(0)
            }
            None => {
                console.warn("Another process is polling feeds right now.");
                Ok(1)
            }
        };
    };

    let due: Option<DueFeed> =
        db::query!("SELECT id, url, etag, last_modified, failure_count FROM feeds WHERE id = {feed_id}")
            .select_one_as()
            .await?;
    let Some(due) = due else {
        console.error(format!("No feed has the id {feed_id}."));
        return Ok(1);
    };

    feeds::refresh(due).await?;

    let feed = Feed::find(feed_id).await?.expect("the feed was just refreshed");
    match feed.last_error {
        None => console.success(format!("Refreshed `{}`.", feed.url)),
        Some(error) => {
            console.error(format!(
                "`{}` failed: {error}. Next try at {}.",
                feed.url, feed.next_fetch_at
            ));
            return Ok(1);
        }
    }

    Ok(0)
}

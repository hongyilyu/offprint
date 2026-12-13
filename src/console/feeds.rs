use laravel::console::{Console, command};

use crate::actions::feeds::{self, PollerLock};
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

    let Some(lock) = PollerLock::take().await? else {
        console.warn("Another process is polling feeds right now.");
        return Ok(1);
    };
    let found = feeds::refresh_feed(&lock, feed_id).await?;
    lock.release().await?;
    if !found {
        console.error(format!("No feed has the id {feed_id}."));
        return Ok(1);
    }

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

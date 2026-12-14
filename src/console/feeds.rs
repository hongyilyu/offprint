use laravel::console::{Console, command};

use crate::actions::feeds::{self, PollerLock, Refreshed, child};

/// Refresh a batch of the feeds that are due now, as one tick of the server's poller does, or one feed
/// whether or not it's due.
#[command("feeds:refresh")]
pub async fn refresh_feeds(
    /// Refresh only the feed with this id, even when nobody subscribes to it or it isn't due.
    #[arg(long)]
    feed: Option<i64>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(feed_id) = feed else {
        return refresh_due_feeds(console).await;
    };

    let Some(lock) = PollerLock::take().await? else {
        console.warn("Another process is polling feeds right now.");
        return Ok(1);
    };
    let refreshed = feeds::refresh_feed(&lock, feed_id).await?;
    lock.release().await?;

    match refreshed {
        None => {
            console.error(format!("No feed has the id {feed_id}."));
            Ok(1)
        }
        Some(Refreshed { url, result: Ok(()) }) => {
            console.success(format!("Refreshed `{url}`."));
            Ok(0)
        }
        Some(Refreshed {
            url,
            result: Err(failure),
        }) => {
            console.error(format!("`{url}` failed: {}.", failure.reason));
            Ok(1)
        }
    }
}

async fn refresh_due_feeds(console: &mut Console) -> laravel::Result<u8> {
    let Some(refreshed) = feeds::refresh_due_feeds().await? else {
        console.warn("Another process is polling feeds right now.");
        return Ok(1);
    };

    if refreshed.is_empty() {
        console.success("No feeds are due.");
        return Ok(0);
    }

    let failed: Vec<(&str, &str)> = refreshed
        .iter()
        .filter_map(|feed| Some((feed.url.as_str(), feed.result.as_ref().err()?.reason.as_str())))
        .collect();
    let count = match refreshed.len() {
        1 => "1 due feed".to_owned(),
        count => format!("{count} due feeds"),
    };
    if failed.is_empty() {
        console.success(format!("Refreshed {count}."));
        return Ok(0);
    }

    console.error(format!("Refreshed {count}; {} failed:", failed.len()));
    for (url, reason) in failed {
        console.error(format!("  `{url}`: {reason}"));
    }

    Ok(1)
}

/// Parse one fetched feed from standard input into JSON on standard output, within memory and CPU
/// limits this process sets itself. The poller runs it as a child for every body it fetches.
#[command("feeds:parse", hide = true)]
pub async fn parse_feed(console: &mut Console) -> u8 {
    match child::run() {
        Ok(()) => 0,
        Err(reason) => {
            console.error(reason);
            1
        }
    }
}

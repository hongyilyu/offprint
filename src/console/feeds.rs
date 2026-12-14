use laravel::console::{Console, command};

use crate::actions::feeds::child;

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

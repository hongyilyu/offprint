use laravel::console::{Console, command};

use crate::actions::feeds::child::{self, Kind};

/// Parse one fetched feed from standard input into JSON on standard output, within memory and CPU
/// limits this process sets itself. The poller runs it as a child for every body it fetches.
#[command("feeds:parse", hide = true)]
pub async fn parse_feed(console: &mut Console) -> u8 {
    serve(console, &child::PARSER)
}

/// Re-encode one fetched image from standard input as offprint's own small PNG on standard output,
/// within memory and CPU limits this process sets itself. The server runs it as a child for each image
/// it fetches as a feed's icon.
#[command("feeds:icon", hide = true)]
pub async fn read_icon(console: &mut Console) -> u8 {
    serve(console, &child::ICON_READER)
}

fn serve(console: &mut Console, kind: &Kind) -> u8 {
    match kind.serve() {
        Ok(()) => 0,
        Err(reason) => {
            console.error(reason);
            1
        }
    }
}

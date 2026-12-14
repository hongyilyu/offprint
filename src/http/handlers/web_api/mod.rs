//! The web reader's same-origin JSON API, on the account's browser session, over the same account-scoped
//! actions as the Reader API.

pub mod entries;
pub mod entry_states;
pub mod folders;
pub mod sessions;
pub mod stream_reads;
pub mod subscription_refreshes;
pub mod subscriptions;

use laravel::validation::InvalidInput;

use crate::actions::folders::FolderName;
use crate::actions::subscriptions::{FeedUrl, SubscriptionTitle};
use crate::models::{Folder, Subscription};

fn feed_url(field: &str, raw: &str) -> laravel::Result<FeedUrl> {
    FeedUrl::parse(raw).ok_or_else(|| {
        let refused = "Enter the address of a feed on the public web, starting with http:// or https://.";
        InvalidInput::new().with(field, refused).into()
    })
}

fn folder_name(field: &str, raw: &str) -> laravel::Result<FolderName> {
    FolderName::parse(raw).ok_or_else(|| {
        let refused = format!(
            "A folder name can't be empty, . or .., and can have at most {} characters and no NUL character.",
            Folder::MAX_NAME_CHARS
        );
        InvalidInput::new().with(field, refused).into()
    })
}

fn optional_folder_name(field: &str, raw: Option<&str>) -> laravel::Result<Option<FolderName>> {
    raw.map(|name| folder_name(field, name)).transpose()
}

fn subscription_title(field: &str, raw: &str) -> laravel::Result<SubscriptionTitle> {
    SubscriptionTitle::parse(raw).ok_or_else(|| {
        let refused = format!(
            "A title can't be empty, and can have at most {} characters and no NUL character.",
            Subscription::MAX_TITLE_CHARS
        );
        InvalidInput::new().with(field, refused).into()
    })
}

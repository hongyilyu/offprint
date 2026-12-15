//! The web reader's same-origin JSON API, on the account's browser session, over the same account-scoped
//! actions as the Reader API.

pub mod entries;
pub mod folders;
pub mod subscription_refreshes;
pub mod subscriptions;

use laravel::validation::InvalidInput;

use super::{folder_name, optional_folder_name};
use crate::actions::subscriptions::SubscriptionTitle;
use crate::models::Subscription;

fn subscription_title(field: &str, raw: &str) -> laravel::Result<SubscriptionTitle> {
    SubscriptionTitle::parse(raw).ok_or_else(|| {
        let refused = format!(
            "A title can't be empty, and can have at most {} characters and no NUL character.",
            Subscription::MAX_TITLE_CHARS
        );
        InvalidInput::new().with(field, refused).into()
    })
}

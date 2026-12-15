use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::{Feed, Folder, User};

#[model]
pub struct Subscription {
    pub id: i64,
    pub user_id: i64,
    pub feed_id: i64,
    pub folder_id: Option<i64>,
    pub title: Option<String>,
    pub created_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub feed: BelongsTo<Feed>,
    #[belongs_to]
    pub folder: BelongsTo<Option<Folder>>,
}

impl Subscription {
    /// The longest title an account may give a subscription, and the longest feed title kept.
    /// `title` is unbounded `text`, so this bounds what one rename or one refresh stores. Every entry
    /// row the reader lists carries its feed's title, so a longer one would be read once per entry of
    /// every page.
    pub const MAX_TITLE_CHARS: usize = 255;
}

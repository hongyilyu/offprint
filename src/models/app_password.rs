use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;

#[model]
pub struct AppPassword {
    pub id: i64,
    pub user_id: i64,
    pub label: String,
    #[serde(skip)]
    pub secret_hash: String,
    #[serde(skip)]
    pub token_hash: String,
    pub created_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl AppPassword {
    /// The longest label an app password may have, matching `app_passwords.label`.
    pub const MAX_LABEL_CHARS: usize = 255;

    /// Maximum app passwords one account may hold at once.
    pub const MAX_PER_ACCOUNT: usize = 50;
}

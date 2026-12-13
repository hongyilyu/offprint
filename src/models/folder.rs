use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;

#[model]
pub struct Folder {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl Folder {
    /// The longest name a folder may have, so a name always fits the unique btree index on
    /// `folders (user_id, name)`.
    pub const MAX_NAME_CHARS: usize = 255;
}

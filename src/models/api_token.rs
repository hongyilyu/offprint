use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::AppPassword;

#[model]
pub struct ApiToken {
    pub id: i64,
    pub app_password_id: i64,
    #[serde(skip)]
    pub token_hash: String,
    pub last_used_at: Option<Timestamp>,
    #[default]
    pub created_at: Timestamp,

    #[belongs_to]
    pub app_password: BelongsTo<AppPassword>,
}

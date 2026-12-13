use laravel::prelude::*;
use serde::Serialize;

use crate::models::User;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserInfo {
    user_id: String,
    user_name: String,
    user_profile_id: String,
    user_email: String,
}

pub async fn show(Authenticated(user): Authenticated<User>) -> Json<UserInfo> {
    Json(UserInfo {
        user_id: user.id.to_string(),
        user_name: user.name,
        user_profile_id: user.id.to_string(),
        user_email: user.email,
    })
}

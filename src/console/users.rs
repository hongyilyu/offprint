use laravel::console::{Console, command};
use laravel::model::create;
use laravel::str;

use crate::actions::app_passwords::normalize_email;
use crate::models::User;

/// Create an account. Leave the browser password blank to generate one, which is printed once.
#[command("user:create")]
pub async fn create_user(
    /// The name shown in the reader.
    name: String,
    /// The email address the account signs in with.
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let email = normalize_email(&email);

    if !email.contains('@') {
        console.error(format!("`{email}` isn't an email address."));
        return Ok(1);
    }
    if User::query().filter(User::email.eq(&email)).exists().await? {
        console.error(format!("An account with the email `{email}` already exists."));
        return Ok(1);
    }

    let typed = console
        .password("Browser password (leave blank to generate one)")
        .default("")
        .await?;
    let generated = typed.is_empty();
    let password = if generated { str::random(24) } else { typed };

    create!(User {
        name: &name,
        email: &email,
        password: &password,
    })
    .await?;

    console.success(format!("Created the account `{email}`."));
    if generated {
        console.line(format!("Browser password: {password}"));
    }

    Ok(0)
}

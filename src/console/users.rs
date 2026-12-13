use laravel::console::{Console, command};
use laravel::model::{create, update};
use laravel::str;
use laravel::validation::{Validate, ValidationError};

use crate::models::{User, normalize_email};

/// An account's email, checked by the rule the browser's sign-in checks it with, so no account is made
/// that could only ever sign in through an app password.
#[derive(Validate)]
struct Address {
    #[validate(required, email)]
    email: String,
}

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

    match (Address { email: email.clone() }).validate().await {
        Ok(_) => {}
        Err(ValidationError::Failed(error)) => return Err(error),
        Err(_) => {
            console.error(format!("`{email}` isn't an email address."));
            return Ok(1);
        }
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

/// Set an account's browser password, signing every browser out. Leave it blank to generate one, which is
/// printed once. App passwords keep working.
#[command("user:password")]
pub async fn reset_password(
    /// The account's email address.
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(mut user) = account(&email, console).await? else {
        return Ok(1);
    };

    let typed = console
        .password("New browser password (leave blank to generate one)")
        .default("")
        .await?;
    let generated = typed.is_empty();
    let password = if generated { str::random(24) } else { typed };

    update!(user { password: &password }).await?;

    console.success(format!("Changed the browser password of `{}`.", user.email));
    if generated {
        console.line(format!("Browser password: {password}"));
    }

    Ok(0)
}

pub(super) async fn account(email: &str, console: &mut Console) -> laravel::Result<Option<User>> {
    let email = normalize_email(email);
    let user = User::first_where(User::email.eq(&email)).await?;

    if user.is_none() {
        console.error(format!("No account has the email `{email}`."));
    }

    Ok(user)
}

use laravel::console::{Console, command};
use laravel::model::{create, update};
use laravel::str;

use crate::models::{User, normalize_email};

/// Create an account with a generated browser password, which is printed once.
#[command("user:create")]
pub async fn create_user(
    /// The email address the account signs in with.
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let email = normalize_email(&email);
    let password = str::random(24);

    create!(User {
        email: &email,
        password: password.as_str(),
    })
    .await?;

    console.success(format!("Created the account `{email}`."));
    console.line(format!("Browser password: {password}"));

    Ok(0)
}

/// Give an account a new generated browser password, printed once, signing every browser out. App
/// passwords keep working.
#[command("user:password")]
pub async fn reset_password(
    /// The account's email address.
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(mut user) = account(&email, console).await? else {
        return Ok(1);
    };

    let password = str::random(24);

    update!(user {
        password: password.as_str()
    })
    .await?;

    console.success(format!("Changed the browser password of `{}`.", user.email));
    console.line(format!("Browser password: {password}"));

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

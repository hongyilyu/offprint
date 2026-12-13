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

/// Create an account. Leave the browser password blank to generate one, which is printed once; a typed one
/// is asked for twice.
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

    let Some(password) = browser_password(console, "Browser password (leave blank to generate one)").await? else {
        return Ok(1);
    };

    create!(User {
        name: &name,
        email: &email,
        password: password.as_str(),
    })
    .await?;

    console.success(format!("Created the account `{email}`."));
    password.print_if_generated(console);

    Ok(0)
}

/// Set an account's browser password, signing every browser out. Leave it blank to generate one, which is
/// printed once; a typed one is asked for twice. App passwords keep working.
#[command("user:password")]
pub async fn reset_password(
    /// The account's email address.
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(mut user) = account(&email, console).await? else {
        return Ok(1);
    };

    let Some(password) = browser_password(console, "New browser password (leave blank to generate one)").await? else {
        return Ok(1);
    };

    update!(user {
        password: password.as_str()
    })
    .await?;

    console.success(format!("Changed the browser password of `{}`.", user.email));
    password.print_if_generated(console);

    Ok(0)
}

/// A browser password the operator typed twice, or one generated for a blank answer, which is the answer
/// without a terminal.
enum BrowserPassword {
    Typed(String),
    Generated(String),
}

impl BrowserPassword {
    fn as_str(&self) -> &str {
        match self {
            Self::Typed(password) | Self::Generated(password) => password,
        }
    }

    /// Nobody has seen a generated password, so it's printed, once, after the account has it.
    fn print_if_generated(&self, console: &mut Console) {
        if let Self::Generated(password) = self {
            console.line(format!("Browser password: {password}"));
        }
    }
}

/// Ask for a browser password, then for it again, since a typo would set one nobody knows. `None` when
/// the two differ.
async fn browser_password(console: &mut Console, question: &str) -> laravel::Result<Option<BrowserPassword>> {
    let typed = console.password(question).default("").await?;
    if typed.is_empty() {
        return Ok(Some(BrowserPassword::Generated(str::random(24))));
    }

    if console.password("Type it again").await? != typed {
        console.error("The passwords don't match, so nothing changed.");
        return Ok(None);
    }

    Ok(Some(BrowserPassword::Typed(typed)))
}

pub(super) async fn account(email: &str, console: &mut Console) -> laravel::Result<Option<User>> {
    let email = normalize_email(email);
    let user = User::first_where(User::email.eq(&email)).await?;

    if user.is_none() {
        console.error(format!("No account has the email `{email}`."));
    }

    Ok(user)
}

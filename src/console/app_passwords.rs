use laravel::console::{Console, command};
use url::Url;

use crate::actions::app_passwords;
use crate::models::{AppPassword, User, normalize_email};

/// Issue an app password for a native client such as NetNewsWire or Newsboat. The secret is printed once.
#[command("app-password:create")]
pub async fn create_app_password(
    /// The account's email address.
    email: String,
    /// A name for the client, such as "laptop newsboat".
    label: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(user) = account(&email, console).await? else {
        return Ok(1);
    };

    let taken = AppPassword::query()
        .filter(AppPassword::user_id.eq(user.id) & AppPassword::label.eq(&label))
        .exists()
        .await?;
    if taken {
        console.error(format!(
            "`{}` already has an app password labeled `{label}`.",
            user.email
        ));
        return Ok(1);
    }

    let secret = app_passwords::issue(&user, &label).await?;

    console.success(format!(
        "Issued `{label}` for `{}`. It won't be shown again.",
        user.email
    ));
    console.line(secret);
    console.info(format!(
        "Sign in with server URL {origin} (not {origin}/api/greader.php), username {}, and the password above.",
        user.email,
        origin = server_origin(),
    ));

    Ok(0)
}

/// The scheme, host and port of `APP_URL`, the base URL both clients take, since the Reader API is
/// mounted at the root rather than FreshRSS's `/api/greader.php`.
fn server_origin() -> String {
    let url = laravel::config().app.url.clone();

    Url::parse(&url)
        .ok()
        .map(|parsed| parsed.origin().ascii_serialization())
        .filter(|origin| origin != "null")
        .unwrap_or(url)
}

/// List an account's app passwords and when each was last used.
#[command("app-password:list")]
pub async fn list_app_passwords(
    /// The account's email address.
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(user) = account(&email, console).await? else {
        return Ok(1);
    };

    let passwords = AppPassword::query()
        .filter(AppPassword::user_id.eq(user.id))
        .order_by(AppPassword::label)
        .get()
        .await?;

    console.table(
        ["Label", "Created", "Last used"],
        passwords.iter().map(|password| {
            [
                password.label.clone(),
                password.created_at.to_string(),
                password
                    .last_used_at
                    .map_or_else(|| "never".to_owned(), |at| at.to_string()),
            ]
        }),
    );

    Ok(0)
}

/// Revoke an app password. Clients signed in with it stop syncing.
#[command("app-password:revoke")]
pub async fn revoke_app_password(
    /// The account's email address.
    email: String,
    /// The label of the app password to revoke.
    label: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(user) = account(&email, console).await? else {
        return Ok(1);
    };

    if !app_passwords::revoke(&user, &label).await? {
        console.error(format!("`{}` has no app password labeled `{label}`.", user.email));
        return Ok(1);
    }

    console.success(format!("Revoked `{label}` for `{}`.", user.email));

    Ok(0)
}

async fn account(email: &str, console: &mut Console) -> laravel::Result<Option<User>> {
    let email = normalize_email(email);
    let user = User::first_where(User::email.eq(&email)).await?;

    if user.is_none() {
        console.error(format!("No account has the email `{email}`."));
    }

    Ok(user)
}

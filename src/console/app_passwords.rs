use laravel::console::{Console, command};

use super::users::account;
use crate::actions::app_passwords::{self, CreateError, Label};
use crate::models::AppPassword;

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

    let Some(label) = Label::parse(&label) else {
        console.error(format!(
            "A label can't be empty, can have at most {} characters, and can't contain control characters.",
            AppPassword::MAX_LABEL_CHARS
        ));
        return Ok(1);
    };

    let issued = match app_passwords::create(&user, Some(&label)).await? {
        Ok(issued) => issued,
        Err(CreateError::DuplicateLabel) => {
            console.error(format!(
                "`{}` already has an app password labeled `{}`.",
                user.email,
                label.as_str()
            ));
            return Ok(1);
        }
        Err(CreateError::LimitReached) => {
            console.error(format!(
                "`{}` already has the maximum of {} app passwords.",
                user.email,
                AppPassword::MAX_PER_ACCOUNT
            ));
            return Ok(1);
        }
    };

    console.success(format!(
        "Issued `{}` for `{}`. It won't be shown again.",
        issued.label, user.email
    ));
    console.line(issued.secret);
    console.info(format!(
        "Sign in with server URL {base} (not {base}/api/greader.php), username {}, and the password above.",
        user.email,
        base = laravel::config().app.url,
    ));

    Ok(0)
}

/// List an account's app passwords and when each was created.
#[command("app-password:list")]
pub async fn list_app_passwords(
    /// The account's email address.
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(user) = account(&email, console).await? else {
        return Ok(1);
    };

    let passwords = app_passwords::list(user.id).await?;

    console.table(
        ["Label", "Created"],
        passwords
            .iter()
            .map(|password| [password.label.clone(), password.created_at.to_string()]),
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

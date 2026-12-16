use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, invalid};

use crate::actions::app_passwords::{self, CreateError, Issued, Label};
use crate::models::{AppPassword, User};

#[laravel::input]
#[validate(authenticated)]
pub struct NewAppPassword {
    label: Option<String>,
}

/// Issue an app password for the signed-in account and return its secret directly in the JSON body so
/// it never touches the `sessions` table. When `label` is omitted or blank, a unique `Reader N` label
/// is chosen.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewAppPassword>,
) -> laravel::Result<(StatusCode, Json<Issued>)> {
    let label = input.label.as_deref().map(parse_label).transpose()?;

    match app_passwords::create(&user, label.as_ref()).await? {
        Ok(issued) => Ok((StatusCode::CREATED, Json(issued))),
        Err(CreateError::DuplicateLabel) => {
            invalid!(label => "You already have an app password with this label.")
        }
        Err(CreateError::LimitReached) => {
            invalid!(
                label => format!(
                    "You can have at most {} app passwords. Revoke an unused one first.",
                    AppPassword::MAX_PER_ACCOUNT
                )
            )
        }
    }
}

/// Revoke one of the signed-in account's app passwords. Idempotent so revoking an already-gone entry
/// from a stale tab refreshes the list rather than sending the user to a 404 page.
pub async fn destroy(Authenticated(user): Authenticated<User>, Params(id): Params<i64>) -> laravel::Result<Redirect> {
    app_passwords::revoke_by_id(user.id, id).await?;

    Ok(Redirect::back())
}

fn parse_label(raw: &str) -> laravel::Result<Label> {
    Label::parse(raw).ok_or_else(|| {
        let refused = format!(
            "A label can have at most {} characters and can't contain control characters.",
            AppPassword::MAX_LABEL_CHARS
        );
        InvalidInput::new().with("label", refused).into()
    })
}

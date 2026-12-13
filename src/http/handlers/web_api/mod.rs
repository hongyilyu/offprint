//! The web reader's same-origin JSON API, on the account's browser session, over the same account-scoped
//! actions as the Reader API.

pub mod folders;
pub mod sessions;
pub mod subscriptions;

use laravel::validation::InvalidInput;

use crate::actions::folders::FolderName;

/// A field's text as a folder name, or the field's validation error when no folder can have that name.
fn folder_name(field: &str, raw: &str) -> laravel::Result<FolderName> {
    FolderName::parse(raw).ok_or_else(|| {
        let refused = "A folder name can have at most 255 characters and no NUL character.";
        InvalidInput::new().with(field, refused).into()
    })
}

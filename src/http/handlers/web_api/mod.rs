//! The web reader's same-origin JSON API, on the account's browser session, over the same account-scoped
//! actions as the Reader API.

pub mod entries;
pub mod entry_states;
pub mod folders;
pub mod sessions;
pub mod stream_reads;
pub mod subscriptions;

use laravel::validation::InvalidInput;

use crate::actions::folders::FolderName;
use crate::actions::streams::{Scope, Selection};

/// The entries a reader page lists: one feed's, one folder's or every subscription's, and only starred ones
/// on the starred page. A feed or folder the account doesn't have selects nothing.
fn stream(feed: Option<i64>, folder: Option<String>, starred: bool) -> Selection {
    let scope = match (feed, folder) {
        (Some(feed_id), _) => Scope::Feed(feed_id),
        (None, Some(name)) => FolderName::parse(&name).map_or(Scope::Nothing, Scope::Folder),
        (None, None) => Scope::All,
    };
    let selection = Selection::of(scope);

    if starred { selection.starred(true) } else { selection }
}

/// A field's text as a folder name, or the field's validation error when no folder can have that name.
fn folder_name(field: &str, raw: &str) -> laravel::Result<FolderName> {
    FolderName::parse(raw).ok_or_else(|| {
        let refused = "A folder name can have at most 255 characters and no NUL character.";
        InvalidInput::new().with(field, refused).into()
    })
}

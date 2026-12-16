pub mod app_passwords;
pub mod entry_states;
pub mod feed_refreshes;
pub mod folders;
pub mod reader_api;
pub mod sessions;
pub mod stream_reads;
pub mod streams;
pub mod subscription_refreshes;
pub mod subscriptions;

use laravel::validation::InvalidInput;

use crate::actions::folders::FolderName;
use crate::models::Folder;

fn folder_name(field: &str, raw: &str) -> laravel::Result<FolderName> {
    FolderName::parse(raw).ok_or_else(|| {
        let refused = format!(
            "A folder name can't be empty, . or .., and can have at most {} characters.",
            Folder::MAX_NAME_CHARS
        );
        InvalidInput::new().with(field, refused).into()
    })
}

fn optional_folder_name(raw: Option<&str>) -> laravel::Result<Option<FolderName>> {
    raw.map(|name| folder_name("folder", name)).transpose()
}

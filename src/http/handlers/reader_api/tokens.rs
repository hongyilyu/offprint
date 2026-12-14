use laravel::prelude::*;

use crate::http::reader_api::text;

/// Issue the write token `T` that edit requests send back. Writes are authorized by the `Authorization`
/// header alone, which a page in a browser can't send, so the token is the same for every account.
pub async fn show() -> Response {
    text(StatusCode::OK, "offprint\n")
}

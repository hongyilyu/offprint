//! The reader's lists of articles: all of them, the starred ones, one feed's and one folder's.

use laravel::inertia::{self, Page};

#[laravel::auth::page(home)]
pub async fn index() -> Page {
    inertia::render("stream", ())
}

pub async fn show() -> Page {
    inertia::render("stream", ())
}

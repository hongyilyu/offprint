mod app;
mod config;
pub mod models;
pub mod routes;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod testing;

pub use app::{configure, create};

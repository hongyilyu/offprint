use laravel::prelude::*;

use crate::http::handlers::reader;

pub fn routes(route: &mut Router) {
    route.redirect("/", "/app");
    route.get("/app", reader::show);
    route.get("/app/{*path}", reader::show);

    route.fallback(async || laravel::abort(404));
}

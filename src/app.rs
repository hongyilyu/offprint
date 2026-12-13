use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::HandleCors;
use laravel::{Application, model};

use crate::http::handlers::reader_api::MAX_FORM_FIELDS;
use crate::http::middleware::collapse_leading_slashes;
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_config(|config, _| {
            config.server.max_input_vars = config.server.max_input_vars.max(MAX_FORM_FIELDS);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::reader_api::routes)
                .api_prefix("")
                .health("/up");
        })
        .with_middleware(|middleware, _| {
            middleware.remove::<HandleCors>().append(collapse_leading_slashes);
        })
}

pub fn create() -> Application {
    configure().create()
}

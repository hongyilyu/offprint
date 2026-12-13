use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::{ConvertEmptyStringsToNull, HandleCors, SpoofMethods};
use laravel::prelude::*;
use laravel::{Application, model};

use crate::actions::feeds;
use crate::http::handlers::reader;
use crate::http::middleware::{collapse_slash_runs, reader_api_errors, reader_api_responses, web_api_json};
use crate::http::reader_api::MAX_FORM_FIELDS;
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
        .with_errors(|errors, _| {
            errors.respond(reader_api_errors);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::reader_api::routes)
                .api_prefix("")
                .assets("reader", reader::assets())
                .health("/up");
        })
        .with_ticks(|ticks, _| {
            ticks
                .every(60.seconds(), async || feeds::refresh_due_feeds().await.map(drop))
                .name("refresh-due-feeds")
                .when(|host| host.is_server())
                .immediately();
        })
        .with_middleware(|middleware, _| {
            // Nothing sends `_method`, and SpoofMethods reads a form before the Reader API shapes its errors...
            // A browser's empty folder name or title reaches its handler as text, which it refuses: only
            // `null` unfiles or goes back to the publisher's title, as the Reader API refuses an empty label...
            middleware
                .remove::<HandleCors>()
                .remove::<SpoofMethods>()
                .replace(ConvertEmptyStringsToNull::except(["folder", "title"]))
                .append(collapse_slash_runs)
                .append(reader_api_responses)
                .append(web_api_json);
        })
}

pub fn create() -> Application {
    configure().create()
}

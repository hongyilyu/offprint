use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::{HandleCors, SpoofMethods};
use laravel::prelude::*;
use laravel::{Application, inertia, model};

use crate::actions::feeds;
use crate::config::proxies::Proxies;
use crate::http::middleware::{HandleInertiaRequests, collapse_leading_slashes, reader_headers};
use crate::http::reader_api::MAX_FORM_FIELDS;
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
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
                .assets("reader", laravel::embed!("dist/reader"))
                .health("/up");
        })
        .with_ticks(|ticks, _| {
            ticks
                .every(60.seconds(), feeds::poll)
                .name("refresh-due-feeds")
                .when(|host| host.is_server())
                .immediately();
            ticks
                .every(60.seconds(), feeds::icons::refresh_due_icons)
                .name("refresh-due-icons")
                .when(|host| host.is_server());
        })
        .with_middleware(|middleware, config| {
            // Nothing sends `_method`.
            middleware
                .remove::<HandleCors>()
                .remove::<SpoofMethods>()
                .append(collapse_leading_slashes)
                .web(|web| {
                    web.prepend(reader_headers)
                        .append(inertia::middleware(HandleInertiaRequests));
                });

            middleware.trust_proxies(&config.section::<Proxies>().trusted);
        })
}

pub fn create() -> Application {
    configure().create()
}

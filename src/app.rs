use laravel::crypt::Encrypter;
use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::{HandleCors, SpoofMethods};
use laravel::prelude::*;
use laravel::{Application, inertia, model};

use crate::actions::feeds;
use crate::config::app::is_deployed_server;
use crate::config::proxies::{Proxies, TrustedProxies};
use crate::http::middleware::{HandleInertiaRequests, api_json, collapse_leading_slashes, reader_headers};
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
        .booted(async |_| {
            // A key the encrypter can't use passes `/up` and then fails every page with a 500. Reading it
            // through `Env` would report it with the others, but print the key in the error...
            let app = &laravel::config().app;
            if is_deployed_server(app) {
                Encrypter::from_config(app)?;
            }

            Ok(())
        })
        .with_ticks(|ticks, _| {
            ticks
                .every(60.seconds(), feeds::poll)
                .name("refresh-due-feeds")
                .when(|host| host.is_server())
                .immediately();
        })
        .with_middleware(|middleware, config| {
            // Nothing sends `_method`.
            middleware
                .remove::<HandleCors>()
                .remove::<SpoofMethods>()
                .append(collapse_leading_slashes)
                .append(api_json)
                .web(|web| {
                    web.prepend(reader_headers)
                        .append(inertia::middleware(HandleInertiaRequests));
                });

            let TrustedProxies(proxies) = &config.section::<Proxies>().trusted;
            middleware.trust_proxies(proxies);
        })
}

pub fn create() -> Application {
    configure().create()
}

use laravel::crypt::{Cipher, Encrypter, KeyError};
use laravel::foundation::ApplicationBuilder;
use laravel::http::middleware::{ConvertEmptyStringsToNull, HandleCors, SpoofMethods};
use laravel::prelude::*;
use laravel::{Application, model};

use crate::actions::feeds;
use crate::config::app::is_deployed_server;
use crate::config::proxies::{Proxies, TrustedProxies};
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
        .booted(async |_| {
            // A key the encrypter can't use passes `/up` and then fails every page with a 500. Reading it
            // through `Env` would report it with the others, but print the key in the error...
            let app = &laravel::config().app;
            if is_deployed_server(app) {
                Encrypter::from_config(app).map_err(|error| unusable_key(app.cipher, error))?;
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

            // Trusting an empty list would trust no proxy even on Laravel Cloud, which otherwise trusts the one that calls it...
            let TrustedProxies(proxies) = &config.section::<Proxies>().trusted;
            if !proxies.is_empty() {
                middleware.trust_proxies(proxies);
            }
        })
}

pub fn create() -> Application {
    configure().create()
}

/// The framework's advice for a bad key, `cargo run -- key:generate`, runs in neither the image nor
/// Railway, so this names the image's own ways to make one.
fn unusable_key(cipher: Cipher, error: KeyError) -> laravel::Error {
    let problem = match error {
        KeyError::InvalidLength { length, .. } => {
            format!("it is {length} bytes and {cipher} needs {}", cipher.key_size())
        }
        KeyError::InvalidEncoding => "what follows `base64:` isn't valid base64".to_owned(),
        other => return other.into(),
    };
    let size = cipher.key_size();

    laravel::Error::msg(format!(
        "`APP_KEY` isn't a usable key, because {problem}. Set it to `base64:` and {size} random bytes in base64, \
         as `/app/offprint key:generate --show` or `echo \"base64:$(openssl rand -base64 {size})\"` prints"
    ))
}

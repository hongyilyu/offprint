use laravel::config::app::{App, Environment};
use laravel::config::{self, Env};

/// A server outside `local` and `testing` refuses to start without these. Without a key it would still
/// pass `/up` and then fail every page with a 500; without a URL `TrustHosts` would turn every request
/// away with a 400; without a database it would reach for the default `postgres@127.0.0.1/laravel`.
/// Commands work without them (`app-password:create` only prints `APP_URL` in its sign-in hint), and the
/// poller's `feeds:parse` child, which gets none of the server's environment and so starts as
/// production, must still start.
const SERVER_SETTINGS: [&str; 3] = ["APP_KEY", "APP_URL", "DATABASE_URL"];

#[config::section]
fn app(env: &Env) -> App {
    let app = App::from_env(env);

    if is_deployed_server(&app) {
        for setting in SERVER_SETTINGS {
            env.require::<String>(setting);
        }
    }

    app
}

/// Whether this process is a server that others reach: one that serves, in any environment but
/// `local` and `testing`, which `TrustHosts` also exempts.
pub fn is_deployed_server(app: &App) -> bool {
    !matches!(app.env, Environment::Local | Environment::Testing) && serves()
}

/// Whether this process serves: the first argument is `serve` or an option other than help or version, or
/// there is none. `run`'s own rule (laravel-rust foundation/console.rs, `default_to_serve`) skips the global
/// flags first, so a command after `-q` counts as serving here, and asks for the settings.
fn serves() -> bool {
    std::env::args_os().nth(1).is_none_or(|argument| {
        argument == "serve"
            || argument.to_str().is_some_and(|argument| {
                argument.starts_with('-') && !matches!(argument, "-h" | "--help" | "-V" | "--version")
            })
    })
}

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

/// Whether this process serves, decided as `run` decides it (laravel-rust foundation/console.rs,
/// `default_to_serve`): past the global flags `-q`, `-v` and `-n` and their long forms, the next argument
/// is `serve` or an option other than help or version, or there is none.
fn serves() -> bool {
    std::env::args_os()
        .skip(1)
        .find(|argument| !argument.to_str().is_some_and(is_global_flag))
        .is_none_or(|argument| {
            argument == "serve"
                || argument.to_str().is_some_and(|argument| {
                    argument.starts_with('-') && !matches!(argument, "-h" | "--help" | "-V" | "--version")
                })
        })
}

fn is_global_flag(argument: &str) -> bool {
    match argument.strip_prefix("--") {
        Some(long) => matches!(long, "quiet" | "verbose" | "no-interaction"),
        None => argument
            .strip_prefix('-')
            .is_some_and(|flags| !flags.is_empty() && flags.chars().all(|flag| matches!(flag, 'q' | 'v' | 'n'))),
    }
}

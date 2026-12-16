use laravel::config::app::Environment;
use laravel::config::logging::{LogFormat, Logging};
use laravel::config::{self, Env};

/// Outside `local`, logs default to JSON so container platforms and log collectors parse levels.
/// An explicit `LOG_FORMAT` always wins.
#[config::section]
fn logging(env: &Env) -> Logging {
    let mut logging = Logging::from_env(env);

    if env.get::<String>("LOG_FORMAT").is_none() && env.get::<Environment>("APP_ENV").is_none_or(|env| !env.is_local())
    {
        logging.format = LogFormat::Json;
    }

    logging
}

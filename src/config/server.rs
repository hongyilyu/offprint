use std::num::NonZeroU16;

use laravel::config::server::Server;
use laravel::config::{self, Env};

/// Railway, like most container platforms, says which port to listen on in `PORT`, which Laravel reads only
/// on Laravel Cloud. `SERVER_PORT` still wins when both are set. As on Laravel Cloud, a `PORT` that isn't a
/// port keeps the default, since the platform or another tool set it, not the application.
#[config::section]
fn server(env: &Env) -> Server {
    let mut server = Server::from_env(env);

    if env.get::<String>("SERVER_PORT").is_none()
        && let Some(port) = env
            .get::<String>("PORT")
            .and_then(|port| port.parse::<NonZeroU16>().ok())
    {
        server.port = port.get();
    }

    server
}

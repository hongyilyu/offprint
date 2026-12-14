use std::num::NonZeroU16;

use laravel::config::server::Server;
use laravel::config::{self, Env};

/// Railway, like most container platforms, says which port to listen on in `PORT`, which Laravel reads only
/// on Laravel Cloud. `SERVER_PORT` still wins when both are set.
#[config::section]
fn server(env: &Env) -> Server {
    let mut server = Server::from_env(env);

    if env.get::<String>("SERVER_PORT").is_none()
        && let Some(port) = env.get::<NonZeroU16>("PORT")
    {
        server.port = port.get();
    }

    server
}

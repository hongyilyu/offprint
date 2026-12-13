# offprint

A self-hosted, multi-user Google Reader API server for NetNewsWire and Newsboat, with a web reader in the browser. Each feed URL is fetched once and its articles stored once; every account keeps its own subscriptions, folders, read state and stars.

## Development

offprint needs Rust, Node and PostgreSQL. Put the database's `DATABASE_URL` in `.env` (see `.env.example`), then:

```shell
npm ci
cargo run -- migrate
cargo run -- db:seed demo   # optional: alice@example.org and bob@example.org, password `password`
npm run dev
```

`npm run dev` runs the Rust server on `127.0.0.1`, on port `SERVER_PORT`, else `PORT`, else 8000, and Vite's dev server on `127.0.0.1:5173`. Open <http://127.0.0.1:5173/app> to work on the web reader with hot reloading: Vite serves the reader and forwards `/web-api`, the Reader API and `/up` to the Rust server, on the same port.

The binary embeds the reader's production build from `dist/`, which `npm run build` writes. Run it before `cargo build` or `cargo test`; without it a development build answers `/app` with a message saying so and the shell tests fail, and a release build stops with an error.

## Checks

```shell
npm run build && cargo test
cargo fmt --check && cargo clippy --all-targets -- -D warnings
npm run types:check && npm run check && npm test
```

# offprint

offprint is a self-hosted, multi-user feed reader. NetNewsWire and Newsboat sync with it through the Google Reader API. Its web reader in the browser manages subscriptions and folders, and lists articles by title to mark read, star or open on the publisher's site. Each feed URL is fetched once and its articles are stored once. Every account keeps its own subscriptions, folders, read state and stars, so marking an article read on your phone shows up in Newsboat and in the browser.

It ships as one binary, or one container image, with the web reader and the database migrations compiled in. Its only dependency is PostgreSQL 15 or later. The server polls feeds itself, so it needs no queue, cron job or cache server. It parses each fetched feed in a short-lived child process of the same binary, under operating-system limits on memory and CPU time. Polling works only on Linux, so on macOS or Windows run the Docker image.

Give offprint 512 MiB for ordinary feeds and 1 GiB to be safe from hostile ones. One test ran it at about 30 times its real load: it fetched and parsed the saved bodies of 41 real feeds in full every minute, and its 120 polls match about 60 hours of real polling. Server and parse children together peaked at 347 MiB. The server's memory drifted up 0.2 to 0.3 MiB a poll, and it had not leveled off after 120 polls.

## Quick start with Docker

Build the image from a checkout, then keep its secrets in a directory outside the checkout:

```shell
docker build -t offprint .
mkdir -p ~/offprint && cd ~/offprint && umask 077

password=$(openssl rand -hex 24)
printf 'POSTGRES_PASSWORD=%s\nPOSTGRES_DB=offprint\n' "$password" > postgres.env
cat > offprint.env <<EOF
APP_KEY=$(docker run --rm offprint /app/offprint key:generate --show)
APP_URL=http://127.0.0.1:8000
DATABASE_URL=postgres://postgres:$password@offprint-db:5432/offprint
EOF

docker network create offprint
docker run -d --name offprint-db --network offprint --env-file postgres.env --restart unless-stopped \
    -v offprint-pgdata:/var/lib/postgresql postgres:18-alpine
docker exec offprint-db pg_isready -h 127.0.0.1 -U postgres   # repeat until it accepts connections
docker run --rm --network offprint --env-file offprint.env offprint /app/offprint migrate --force
docker run -d --name offprint --network offprint --env-file offprint.env --restart unless-stopped \
    --stop-timeout 30 -p 127.0.0.1:8000:8000 offprint
```

Both containers start again after a reboot. `docker logs offprint` shows the server's log.

Create an account, then open <http://127.0.0.1:8000/app>:

```shell
docker exec -it offprint /app/offprint user:create "Alice" alice@example.org
docker exec offprint /app/offprint app-password:create alice@example.org "laptop newsboat"
```

Open the server at the host in `APP_URL`. Outside `local`, the server answers only requests for that host, so with `APP_URL=http://127.0.0.1:8000`, <http://localhost:8000/app> gets a bare 400 page.

### Reaching it from another machine

The database stays on the private `offprint` network, and the app is published on 127.0.0.1 only. The web reader needs HTTPS or a loopback address, such as an SSH tunnel's, because over plain HTTP on any other host name its pages stop changing after the first one. To use it from another machine, open an SSH tunnel (`ssh -L 8000:127.0.0.1:8000 your-server`), or put an HTTPS reverse proxy on the same host in front of it:

- Have the proxy pass on the original `Host`, the client's address in `X-Forwarded-For` and the scheme in `X-Forwarded-Proto`. Caddy's `reverse_proxy 127.0.0.1:8000` does all three. In nginx, put `proxy_set_header Host $host;`, `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;` and `proxy_set_header X-Forwarded-Proto $scheme;` beside `proxy_pass http://127.0.0.1:8000;`. A proxy that sends its upstream's host instead gets 400 for every page but `/up`.
- In `offprint.env`, set `APP_URL` to the proxy's origin, such as `https://reader.example.org`.
- In `offprint.env`, set `TRUSTED_PROXIES`, or the server ignores the proxy's `X-Forwarded-For` and `X-Forwarded-Proto`: the web reader's redirects then point at `http://`, which the browser refuses, so signing in appears to do nothing, and the sign-in limits count every client as one. Docker's port publishing hides the proxy's 127.0.0.1, so the container sees each connection to the published port come from another address. On Linux that address is the `offprint` network's gateway, which `docker network inspect offprint --format '{{(index .IPAM.Config 0).Gateway}}'` prints; set `TRUSTED_PROXIES` to it. On Docker Desktop, set `*`. For a proxy that runs in a container on the `offprint` network instead, use the network's subnet, from `docker network inspect offprint --format '{{(index .IPAM.Config 0).Subnet}}'`. `*` and the subnet both trust every container on the `offprint` network that connects to offprint directly, and such a container can choose the address its sign-ins count against, so attach only containers you trust.

Then replace the container (`docker stop offprint && docker rm offprint`, and the `docker run` above), since a container keeps the environment it started with. To check the value, sign in at `/app` through the proxy and read your own session's address as step 6 of [Deploying to Railway](#deploying-to-railway) does, with `docker exec -it offprint-db psql -U postgres -d offprint` in place of `railway connect`. It should be your device's address. The gateway's or the proxy's address means the sign-in limits still count every client as one.

### Upgrading

Accounts, sessions, articles and reading state all live in PostgreSQL, so replacing the app container keeps them. From the updated checkout:

```shell
docker build -t offprint .
cd ~/offprint
docker run --rm --network offprint --env-file offprint.env offprint /app/offprint migrate --force
docker stop offprint && docker rm offprint
docker run -d --name offprint --network offprint --env-file offprint.env --restart unless-stopped \
    --stop-timeout 30 -p 127.0.0.1:8000:8000 offprint
```

## Accounts

Each account has one browser password, which signs the web reader in, and one app password for each native client. NetNewsWire and Newsboat sign in with an app password, never with the browser password, so revoking one client's app password signs out only that client. Run these commands with the binary, inside the container as above, or with `railway ssh` on Railway.

| Command | What it does and prints |
| --- | --- |
| `user:create <name> <email>` | Creates an account. It asks for the browser password twice, and stops without an account if the two differ; leave it blank, or run without a terminal, and it generates one and prints it once as `Browser password: …`. |
| `user:password <email>` | Sets a new browser password, asked for twice, and signs every browser out of the account. Leave it blank, or run without a terminal, and it generates one and prints it once. App passwords keep working. |
| `app-password:create <email> <label>` | Issues an app password for one native client and prints it once, with the server URL and username to enter. |
| `app-password:list <email>` | Lists an account's app passwords by label, with when each was created and last used. It never shows the passwords. |
| `app-password:revoke <email> <label>` | Revokes an app password. The client signed in with it stops syncing. |

## Operator commands

Run these the same way.

| Command | What it does |
| --- | --- |
| `migrate --force` | Runs pending migrations. Every deploy runs it before the new version starts. |
| `key:generate --show` | Prints a new `APP_KEY`. |
| `db:seed demo --force` | Adds two demo accounts, `alice@example.org` and `bob@example.org`, with the password `password`. Never run it on a server others can reach. |

## Connecting clients

Every client uses the server's origin, such as `https://reader.example.org`, as its base URL, without `/api/greader.php`. Native clients sign in with the account email and an app password. Give each client its own app password, so you can revoke one without signing out the others.

**NetNewsWire** (macOS and iOS). Add a FreshRSS account (or a Reader API account), enter the origin as the API URL, the email as the username, and the app password.

**Newsboat.** Put the app password in a file only you can read, then add this to `~/.newsboat/config`:

```
urls-source "freshrss"
freshrss-url "https://reader.example.org"
freshrss-login "alice@example.org"
freshrss-passwordfile "~/.newsboat/offprint-password"
freshrss-flag-star "s"
```

**Browser.** Open `/app` on the origin and sign in with the account email and browser password. A feed's page and its Feed settings dialog say where its polling stands, and All articles lists every failing feed with a Try again button. Fetch now, in Feed settings, and Try again refresh a feed while you wait. A press made while another refresh holds the poller's lock waits for the next fetch.

## Configuration

offprint reads its settings from environment variables, or from a `.env` file in the directory it starts in (see `.env.example`). The image sets the values in the last column.

| Variable | Meaning | Default | Image |
| --- | --- | --- | --- |
| `DATABASE_URL` | PostgreSQL 15 or later, as `postgres://` or `postgresql://`. | required | |
| `APP_KEY` | Encrypts the session cookies: `base64:` and 32 random bytes, as `key:generate --show` or `echo "base64:$(openssl rand -base64 32)"` prints it. Keep it stable: a new key signs every browser out. | required to serve outside `local` | |
| `APP_URL` | The public origin. Outside `local` the server answers only requests for this host and its subdomains, and other hosts get 400. An `https` URL makes the session cookie `Secure`. | required to serve outside `local` | |
| `PORT` | The port a platform such as Railway assigns. Used when `SERVER_PORT` is unset. | | |
| `SERVER_PORT` | The port to listen on. | `8000` | |
| `SERVER_HOST` | The address to listen on. | `127.0.0.1` | `0.0.0.0` |
| `TRUSTED_PROXIES` | Proxies whose `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host` to believe: `*`, or addresses and networks such as `10.0.0.0/8`. Set it when a proxy is the only way in, so the web reader's redirects keep the proxy's `https` and sign-in limits count each client, not the proxy. Behind Docker's port publishing the proxy's address isn't 127.0.0.1 (see [Reaching it from another machine](#reaching-it-from-another-machine)). Unset trusts none. | none | |
| `APP_ENV` | `production`, `staging` or `local`. Every environment but `local` (and `testing`) needs `APP_KEY`, `APP_URL` and `DATABASE_URL` to serve. | `production` | `production` |
| `APP_DEBUG` | Detailed error pages. Never enable it on a server others can reach. | `false` | `false` |
| `APP_NAME` | The name the web reader's page titles end with, as in `Starred · offprint`. It also names the session cookie and the cache prefix, so renaming it signs out every browser not kept signed in and starts the sign-in attempt counts over. `.env.example` sets `offprint`. | `Laravel` | `offprint` |
| `SESSION_LIFETIME` | Minutes an idle browser session lasts. "Keep me signed in" outlasts it, until the account signs out in any browser. | `120` | |
| `LOG_LEVEL`, `LOG_FORMAT` | Log level, such as `info` or `info,app=debug`, and `text` or `json`. Logs go to standard error. | `info`, `text` | |
| `SERVER_SHUTDOWN_TIMEOUT` | Seconds in-flight requests get to finish after `SIGTERM`. | `20` | |
| `MIMALLOC_ALLOW_THP`, `MIMALLOC_ARENA_RESERVE` | The memory allocator's transparent huge pages and the 1 GiB of address space it reserves up front. Set them in the process environment, since the allocator reads them before a `.env` file is read. At `0`, after five polls, the server held about a third less memory. | on, 1 GiB | `0`, `0` |

## Deploying to Railway

The repository's `railway.json` builds the Dockerfile, runs `/app/offprint migrate --force` before each deploy, checks `/up`, keeps one replica with App Sleeping off, and gives a replaced deployment up to 30 seconds after `SIGTERM` before Railway kills it, longer than `SERVER_SHUTDOWN_TIMEOUT`, 20 seconds by default.

1. Create a project with a PostgreSQL service (version 15 or later) and a service deployed from this repository.
2. On the offprint service, set `PORT` to `8080`, then generate a public domain for the service with target port 8080. offprint listens on `PORT`.
3. Set these variables on the offprint service:
    - `DATABASE_URL` to `${{Postgres.DATABASE_URL}}`, the database's private URL.
    - `APP_KEY` to the output of `echo "base64:$(openssl rand -base64 32)"`, or of `docker run --rm offprint /app/offprint key:generate --show`.
    - `APP_URL` to `https://${{RAILWAY_PUBLIC_DOMAIN}}`, or to `https://` and your own domain.
    - `TRUSTED_PROXIES` to `*`. Railway's edge is the only public way in, and it replaces any `X-Forwarded-For` a client sends rather than appending to it ([Railway staff, October 2026](https://station.railway.com/questions/supported-client-ip-trust-boundary-for-f-0e4c52d9)), so a client can't choose the address its sign-ins count against. Other services in the same project reach the port privately, without the edge, and can send any `X-Forwarded-For`, so keep only services you trust in the project. If you put Cloudflare or another proxy in front of Railway, the server sees that proxy's address, and its clients share one sign-in limit.
    - `LOG_FORMAT` to `json`, so Railway shows each line at its level. It shows plain text lines on standard error as errors.
4. Deploy. Railway runs the migrations, waits for `/up` to answer 200, then switches traffic to the new deployment.
5. Create your account with `railway ssh`, then `/app/offprint user:create "Your Name" you@example.org`.
6. Check that sign-in limits count your own address. Sign in at `/app`, run `railway connect` on the PostgreSQL service, which opens `psql` and needs it installed locally, and read your session's address: `SELECT s.ip_address FROM sessions s JOIN users u ON u.id = s.user_id WHERE u.email = lower('you@example.org') ORDER BY s.last_activity DESC LIMIT 1`. It should match the address a what's-my-IP page shows on the same device, IPv4 with IPv4 or IPv6 with IPv6. If it doesn't, report it at https://github.com/hongyilyu/offprint/issues, and don't change `TRUSTED_PROXIES` in response. The tracker is public, so post the address itself only when it's a private one.

Clients must use the `https://` URL. Railway redirects plain HTTP to HTTPS, and a redirected POST arrives as a GET, so a native client's sign-in over `http://` fails.

Keep exactly one replica running, and leave Serverless (App Sleeping) off. The server polls feeds every minute, and a sleeping service stops polling until someone visits it.

If you set PostgreSQL's `idle_in_transaction_session_timeout`, keep it above 5 minutes: the poller holds a transaction open while it refreshes a batch.

Each minute that refreshes at least one feed logs one `info` line, such as `Polled due feeds feeds=3 failed=1 duration_ms=812`. It names no feed. The web reader shows why a feed failed on the feed's page, in its Feed settings, and in the failing feeds listed on All articles.

`/up` answers 200 once the server has booted, for any `Host`, including Railway's `healthcheck.railway.app`. It doesn't query the database, so a database outage shows up as errors on other pages, not as a failed health check.

## Security

- App passwords are 32 random characters, and offprint stores only their SHA-256 hashes. Browser passwords are hashed with bcrypt. Failed sign-ins are limited per account and client address: 10 a minute for native clients (ClientLogin) and 5 a minute in the browser.
- Each account sees and changes only the articles of feeds it subscribes to.
- The server fetches only public HTTP and HTTPS addresses, checked again after every redirect and DNS lookup, and it reads at most 10 MiB per feed with a 30-second limit. It never fetches private, loopback or link-local addresses, so a subscription can't reach your internal network.
- Feed HTML is sanitized when it's stored, so native clients receive only sanitized HTML. The web reader's pages carry no article HTML, only titles and links, and may run only their own scripts.
- The image runs as an unprivileged user and holds no secrets. Pass them as environment variables.

## Known limitations

- A feed encoded in UTF-16 or ISO-2022-JP fails with "the response isn't a feed", whatever its declaration says. UTF-8 and the encodings that keep ASCII as is, such as Shift_JIS, EUC-JP and windows-1252, read.
- Newsboat never marks a cached article unread again when another client does, and it doesn't show server-side stars in its flags. Starred articles appear in its Starred feed.
- Newsboat reads only the first page of each feed (`freshrss-min-items`, 20 by default), so older unread articles may be missing there.
- Newsboat marks a feed read up to the moment the server gets the request, so an article that arrived after Newsboat's last reload is marked read unseen. Reload before you mark a feed read.
- NetNewsWire creates a folder on the server only when you move a feed into it, and it ignores errors from rename and move, so a failed rename shows only in NetNewsWire.

## Development

offprint needs Rust, Node and PostgreSQL. Copy `.env.example` to `.env`, set `DATABASE_URL` in it to your database, and generate an `APP_KEY`, which the browser sign-in needs:

```shell
cp .env.example .env
cargo run -- key:generate
npm ci
cargo run -- migrate
cargo run -- db:seed demo   # optional: alice@example.org and bob@example.org, password `password`
npm run dev
```

`npm run dev` runs the Rust server on `127.0.0.1`, on port `SERVER_PORT`, else `PORT`, else 8000, and rebuilds the web reader into `dist/` whenever its source changes. The server restarts on each rebuild, since the binary embeds `dist/`. Open <http://127.0.0.1:8000/app>. After a change, the next click in an open tab loads the new build.

Polling works only on Linux. On macOS a native server serves every page, but every feed refresh fails, so run the server in Docker to poll.

The binary embeds the reader's production build from `dist/`, which `npm run build` writes, so run it before `cargo build` or `cargo test`.

## Checks

```shell
npm run build && cargo test
cargo fmt --check && cargo clippy --all-targets -- -D warnings
npm run types:check && npm run check && npm test
docker build -t offprint . && OFFPRINT_IMAGE=offprint python3 scripts/container_acceptance.py
```

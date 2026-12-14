# offprint

offprint is a self-hosted, multi-user feed reader. NetNewsWire and Newsboat sync with it through the Google Reader API. Its web reader in the browser manages subscriptions and folders, and lists articles by title to mark read, star or open on the publisher's site. Each feed URL is fetched once and its articles are stored once. Every account keeps its own subscriptions, folders, read state and stars, so marking an article read on your phone shows up in Newsboat and in the browser.

It ships as one binary, or one container image, with the web reader and the database migrations compiled in. Its only dependency is PostgreSQL 15 or later. The server polls feeds itself, so it needs no queue, cron job or cache server. It parses each fetched feed in a short-lived child process of the same binary, under operating-system limits on memory and CPU time. The server starts that child through `/proc`, so polling works only on Linux. The Docker image polls on any host, Docker Desktop on macOS and Windows included, because its containers run on Linux.

Give offprint 512 MiB for ordinary feeds and 1 GiB to be safe from hostile ones. In the image the server starts near 26 MiB. One test ran it at about 30 times its real load. It fetched and parsed the saved bodies of 41 real feeds in full every minute rather than every 30 minutes, with no `304` answers, in RSS, Atom, RDF and JSON Feed and up to 6.7 MB each. Its 120 polls match about 60 hours of real polling. The server's own memory peaked at 201 MiB. After a poll it held at most 174 MiB. Its parse children peaked at 184 MiB between them. Server and children together peaked at 347 MiB, within the 512 MiB. From poll to poll the server's memory climbed about 1.2 MiB. It fell back every 30 minutes, likely as the database pool replaced its connections, so that climb stayed bounded. A slower drift of 0.2 to 0.3 MiB a poll remained. It had not leveled off after 120 polls. After 15 idle minutes the server held 127 MiB. Feeds at the 10 MiB body cap raised the server's own peak to about 320 MiB, measured before the image turned off huge pages and the up-front arena. Each parse child can reach about 300 MiB before its own limit stops it.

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

Both containers start again after a reboot. `--stop-timeout 30` gives the server longer than its 20-second shutdown timeout before Docker kills it. It stops within that time, and an idle server stops in under a second. `docker logs offprint` shows the server's log.

Create an account, then open <http://127.0.0.1:8000/app>:

```shell
docker exec -it offprint /app/offprint user:create "Alice" alice@example.org
docker exec offprint /app/offprint app-password:create alice@example.org "laptop newsboat"
```

Open the server at the host in `APP_URL`. Outside `local`, the server answers only requests for that host, so with `APP_URL=http://127.0.0.1:8000`, <http://localhost:8000/app> gets a bare 400 page.

### Reaching it from another machine

The database stays on the private `offprint` network, and the app is published on 127.0.0.1 only. To use it from another machine, open an SSH tunnel (`ssh -L 8000:127.0.0.1:8000 your-server`), or put an HTTPS reverse proxy on the same host in front of it:

- Have the proxy pass on the original `Host` and the client's address in `X-Forwarded-For`. Caddy's `reverse_proxy 127.0.0.1:8000` does both. In nginx, put `proxy_set_header Host $host;` and `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;` beside `proxy_pass http://127.0.0.1:8000;`. A proxy that sends its upstream's host instead gets 400 for every page but `/up`.
- In `offprint.env`, set `APP_URL` to the proxy's origin, such as `https://reader.example.org`.
- In `offprint.env`, set `TRUSTED_PROXIES`, or the sign-in limits count every client as one. Docker's port publishing hides the proxy's 127.0.0.1, so the container sees each connection to the published port come from another address. On Linux that address is the `offprint` network's gateway, which `docker network inspect offprint --format '{{(index .IPAM.Config 0).Gateway}}'` prints; set `TRUSTED_PROXIES` to it. On Docker Desktop connections arrive from its virtual machine's address instead, so set `*`. For a proxy that runs in a container on the `offprint` network instead, use the network's subnet, from `docker network inspect offprint --format '{{(index .IPAM.Config 0).Subnet}}'`. `*` and the subnet both trust every container on the `offprint` network that connects to offprint directly, and such a container can choose the address its sign-ins count against, so attach only containers you trust.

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
| `feeds:refresh [--feed <id>]` | Refreshes the feeds that are due now, as the server's poller does, or one feed whether or not it's due. |
| `migrate --force` | Runs pending migrations. Every deploy runs it before the new version starts. |
| `key:generate --show` | Prints a new `APP_KEY`. |
| `db:seed demo --force` | Adds two demo accounts, `alice@example.org` and `bob@example.org`, with the password `password`. Never run it on a server others can reach. Its feeds live on the reserved `offprint.example` domain, so they back off after the first poll. |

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

**Browser.** Open `/app` on the origin and sign in with the account email and browser password. The server answers every address under `/app` with the reader, so you can bookmark and reload any of its pages. A feed's page says under its title where its polling stands, and so does its Feed settings dialog: waiting for the first fetch, waiting for the next fetch within a few minutes, fetching now, failing with the reason and when it tries again, or when it was last fetched. The sidebar shows no status but `failing`, as a dot beside the feed, and All articles lists every failing feed with a Try again button. Fetch now, in Feed settings, and Try again refresh a feed while you wait, for up to about 10 seconds, and a longer refresh finishes on its own. A feed refreshed or asked for in the last minute, by any account or by the poller, answers with when to try again. Each account gets one in-request refresh a minute, shared by these buttons and subscribing to a new feed. A press beyond that, or one made while another refresh holds the poller's lock, waits for the next fetch.

## Configuration

offprint reads its settings from environment variables, or from a `.env` file in the directory it starts in (see `.env.example`). The image sets the values in the last column.

| Variable | Meaning | Default | Image |
| --- | --- | --- | --- |
| `DATABASE_URL` | PostgreSQL 15 or later, as `postgres://` or `postgresql://`. | required | |
| `APP_KEY` | Encrypts the session cookies: `base64:` and 32 random bytes, as `key:generate --show` or `echo "base64:$(openssl rand -base64 32)"` prints it. Keep it stable: a new key signs every browser out. A server refuses to start with a key it can't use, without printing the key. | required to serve outside `local` | |
| `APP_URL` | The public origin. Outside `local` the server answers only requests for this host and its subdomains, and other hosts get 400. An `https` URL makes the session cookie `Secure`. | required to serve outside `local` | |
| `PORT` | The port a platform such as Railway assigns. Used when `SERVER_PORT` is unset; a value that isn't a port is ignored. | | |
| `SERVER_PORT` | The port to listen on. | `8000` | |
| `SERVER_HOST` | The address to listen on. | `127.0.0.1` | `0.0.0.0` |
| `TRUSTED_PROXIES` | Proxies whose `X-Forwarded-For` to believe: `*`, or addresses and networks such as `10.0.0.0/8`. Set it when a proxy is the only way in, so sign-in limits count each client, not the proxy. Behind Docker's port publishing the proxy's address isn't 127.0.0.1 (see [Reaching it from another machine](#reaching-it-from-another-machine)). Unset trusts none. | none | |
| `APP_NAME` | Names the browser session cookie, `offprint_session`. Changing it ends every browser session, but browsers kept signed in sign straight back in, and it resets the sign-in limits. | `Laravel` | `offprint` |
| `APP_ENV` | `production`, `staging` or `local`. Every environment but `local` (and `testing`) needs `APP_KEY`, `APP_URL` and `DATABASE_URL` to serve. | `production` | `production` |
| `APP_DEBUG` | Detailed error pages. Never enable it on a server others can reach. | `false` | `false` |
| `SESSION_DRIVER` | Where browser sessions live. | `cookie` | `database` |
| `CACHE_STORE` | Where sign-in rate limits live; `database` shares them between containers. | `memory` | `database` |
| `SESSION_LIFETIME` | Minutes an idle browser session lasts. "Keep me signed in" outlasts it. | `120` | |
| `LOG_LEVEL`, `LOG_FORMAT` | Log level, such as `info` or `info,app=debug`, and `text` or `json`. Logs go to standard error. | `info`, `text` | |
| `SERVER_SHUTDOWN_TIMEOUT` | Seconds in-flight requests get to finish after `SIGTERM`. | `20` | |
| `MIMALLOC_ALLOW_THP`, `MIMALLOC_ARENA_RESERVE` | The memory allocator's transparent huge pages and the 1 GiB of address space it reserves up front. Set them in the process environment, since the allocator reads them before `main` runs and a `.env` file is read too late. At `0` a polled server holds no huge pages, and after five polls it held about a third less memory. The parse children inherit the server's huge-page setting, and get `MIMALLOC_ARENA_RESERVE=0` whatever these say. | on, 1 GiB | `0`, `0` |

## Deploying to Railway

The repository's `railway.json` builds the Dockerfile, runs `/app/offprint migrate --force` before each deploy, checks `/up`, keeps one replica with App Sleeping off, and gives a replaced deployment up to 30 seconds after `SIGTERM` before Railway kills it. In that time the server takes no new connections and gives in-flight requests `SERVER_SHUTDOWN_TIMEOUT` (20 seconds by default) to finish, then answers 503 to any still running; it exits as soon as they're done.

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
6. Check that sign-in limits tell clients apart. Railway promises no fixed number of `X-Forwarded-For` entries, so check which address offprint counts sign-ins against. Sign in at `/app`. Run `railway connect` on the PostgreSQL service, which opens `psql` over Railway's tunnel and needs `psql` installed locally. Each row in `sessions` holds a live session in its `id`, so never show or share an `id`. Right after signing in, read only your own session's address, naming the email you signed in with: `SELECT s.ip_address, s.user_agent FROM sessions s JOIN users u ON u.id = s.user_id WHERE u.email = lower('you@example.org') ORDER BY s.last_activity DESC LIMIT 1`. offprint stores your email in lower case, so `lower` matches it however you capitalized it. Other readers' sessions and visitors who aren't signed in add rows too, so a query that doesn't name your account can return a stranger's address. Check that `user_agent` names the browser you just signed in with; if it names another device of yours, close the reader there and run the query again. Compare the address with the one that a what's-my-IP page shows on the same device, IPv4 with IPv4 or IPv6 with IPv6. The two should match. A private address means offprint is counting a Railway proxy's address, so clients share sign-in limits, and anyone who knows an account's email can block its new sign-ins. Any other address that isn't your device's means offprint isn't counting your own address. A VPN, iCloud Private Relay or several Railway edge hops can also cause it. Either way, report it at https://github.com/hongyilyu/offprint/issues, and don't change `TRUSTED_PROXIES` in response. The tracker is public, so post the address itself only when it's a private one. Otherwise say whose it is, such as your VPN's, or that you don't recognize it, rather than posting it.

Clients must use the `https://` URL. Railway redirects plain HTTP to HTTPS, and a redirected POST arrives as a GET, so a native client's sign-in over `http://` fails.

Keep exactly one replica running, and leave Serverless (App Sleeping) off. The server polls feeds every minute, and a sleeping service stops polling until someone visits it. During a rollout the old and new deployments overlap briefly. They take turns through a PostgreSQL advisory lock, so only one polls at a time, and accounts, sessions, articles and reading state all live in PostgreSQL, so they survive every redeploy.

If you set PostgreSQL's `idle_in_transaction_session_timeout`, keep it above 5 minutes. The poller holds its advisory lock in a transaction that stays open while it refreshes a batch, which can take nearly 5 minutes in the worst case, and a shorter timeout would end the lock mid-batch and let another deployment poll the same feeds.

Each minute that refreshes at least one feed logs one `info` line, such as `Polled due feeds feeds=3 failed=1 duration_ms=812`. It names no feed, because a feed's URL can carry its subscriber's credentials. The web reader shows why a feed failed on the feed's page, in its Feed settings, and in the failing feeds listed on All articles.

`/up` answers 200 once the server has booted, for any `Host`, including Railway's `healthcheck.railway.app`. It doesn't query the database, so a database outage shows up as errors on other pages, not as a failed health check.

## Security

- App passwords are 32 random characters, and offprint stores only their SHA-256 hashes. Browser passwords are hashed with bcrypt. Failed sign-ins are limited per account and client address: 10 a minute for native clients (ClientLogin) and 5 a minute in the browser.
- Each account sees and changes only the articles of feeds it subscribes to.
- The server fetches only public HTTP and HTTPS addresses, checked again after every redirect and DNS lookup, and it reads at most 10 MiB per feed with a 30-second limit. It never fetches private, loopback or link-local addresses, so a subscription can't reach your internal network.
- Feed HTML is sanitized when it's stored, so native clients receive only sanitized HTML. The web reader's API sends no article HTML, only titles, authors and links, and the reader's page may run only its own scripts.
- The image runs as an unprivileged user and holds no secrets. Pass them as environment variables.

## Known client limitations

- Newsboat never marks a cached article unread again when another client does, and it doesn't show server-side stars in its flags. Starred articles appear in its Starred feed.
- Newsboat reads only the first page of each feed (`freshrss-min-items`, 20 by default), so older unread articles may be missing there.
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

`npm run dev` runs the Rust server on `127.0.0.1`, on port `SERVER_PORT`, else a `PORT` that is a port, else 8000, and Vite's dev server on `127.0.0.1:5173`. Open <http://127.0.0.1:5173/app> to work on the web reader with hot reloading: Vite serves the reader and forwards `/web-api`, the Reader API and `/up` to the Rust server, on the same port.

Polling works only on Linux. On macOS a native server serves every page, but every feed refresh fails, so run the server in Docker to poll.

The binary embeds the reader's production build from `dist/`, which `npm run build` writes. Run it before `cargo build` or `cargo test`; without it a development build answers `/app` with a message saying so and the shell tests fail, and a release build stops with an error.

## Checks

```shell
npm run build && cargo test
cargo fmt --check && cargo clippy --all-targets -- -D warnings
npm run types:check && npm run check && npm test
docker build -t offprint . && OFFPRINT_IMAGE=offprint python3 scripts/container_acceptance.py
```

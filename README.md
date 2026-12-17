# offprint

offprint is a self-hosted, multi-user feed reader. NetNewsWire and Newsboat sync with it through the Google Reader API. Its web reader in the browser manages subscriptions and folders, and lists articles by title to mark read, star or open on the publisher's site. Each feed URL is fetched once and its articles are stored once. Every account keeps its own subscriptions, folders, read state and stars, so marking an article read on your phone shows up in Newsboat and in the browser.

It ships as one binary, or one container image, with the web reader and the database migrations compiled in. Its only dependency is PostgreSQL 15 or later. The server polls feeds itself, so it needs no queue, cron job or cache server. Polling works only on Linux, so on macOS or Windows run the Docker image.

Give offprint 512 MiB for ordinary feeds and 1.25 GiB to be safe from hostile ones. That covers the server, its two feed parser children, each stopped at 256 MiB more than it maps at start, and its one icon child, stopped at 128 MiB more.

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
    --cap-drop ALL -p 127.0.0.1:8000:8000 offprint
```

Both containers start again after a reboot. `docker logs offprint` shows the server's log.

Create an account, then open <http://127.0.0.1:8000/app>:

```shell
docker exec offprint /app/offprint user:create alice@example.org
docker exec offprint /app/offprint app-password:create alice@example.org "laptop newsboat"
```

Open the server at the host in `APP_URL`. Outside `local`, the server answers only requests for that host, so with `APP_URL=http://127.0.0.1:8000`, <http://localhost:8000/app> gets a bare 400 page.

### Reaching it from another machine

The database stays on the private `offprint` network, and the app is published on 127.0.0.1 only. The web reader needs HTTPS or a loopback address, such as an SSH tunnel's, because over plain HTTP on any other host name its pages stop changing after the first one. To use it from another machine, open an SSH tunnel (`ssh -L 8000:127.0.0.1:8000 your-server`), or put an HTTPS reverse proxy on the same host in front of it:

- Have the proxy pass on the original `Host`, the client's address in `X-Forwarded-For` and the scheme in `X-Forwarded-Proto`. Caddy's `reverse_proxy 127.0.0.1:8000` does all three. In nginx, put `proxy_set_header Host $host;`, `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;` and `proxy_set_header X-Forwarded-Proto $scheme;` beside `proxy_pass http://127.0.0.1:8000;`. A proxy that sends its upstream's host instead gets 400 for every page but `/up`.
- In `offprint.env`, set `APP_URL` to the proxy's origin, such as `https://reader.example.org`.
- In `offprint.env`, set `TRUSTED_PROXIES`, or the server ignores the proxy's `X-Forwarded-For` and `X-Forwarded-Proto`: the web reader's redirects then point at `http://`, which the browser refuses, so signing in appears to do nothing, and the sign-in limits count every client as one. Docker's port publishing hides the proxy's 127.0.0.1, so the container sees each connection to the published port come from another address. On Linux that address is the `offprint` network's gateway, which `docker network inspect offprint --format '{{(index .IPAM.Config 0).Gateway}}'` prints; set `TRUSTED_PROXIES` to it. On Docker Desktop, set `*`, which trusts every container on the `offprint` network that connects to offprint directly, and such a container can choose the address its sign-ins count against, so attach only containers you trust.

Then replace the container (`docker stop offprint && docker rm offprint`, and the `docker run` above), since a container keeps the environment it started with.

### Upgrading

Accounts, sessions, articles and reading state all live in PostgreSQL. From the updated checkout, build the image again, run `migrate --force` as above, then replace the container.

## Accounts

Each account has one browser password, which signs the web reader in, and one app password for each native client. NetNewsWire and Newsboat sign in with an app password, never with the browser password, so revoking one client's app password signs out only that client. Signed-in users can also generate and revoke app passwords from **Set up a reader** in the web reader, or operators can run these commands with the binary, inside the container as above, or with `railway ssh` on Railway.

| Command | What it does and prints |
| --- | --- |
| `user:create <email>` | Creates an account with a generated browser password, which it prints once as `Browser password: …`. |
| `user:password <email>` | Generates a new browser password, prints it once, and signs every browser out of the account. App passwords keep working. |
| `app-password:create <email> <label>` | Issues an app password for one native client and prints it once, with the server URL and username to enter. |
| `app-password:list <email>` | Lists an account's app passwords by label, with when each was created. It never shows the passwords. |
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

**Browser.** Open `/app` on the origin and sign in with the account email and browser password. A feed's page and its Feed settings dialog say where its polling stands, and the sidebar marks a failing feed. The sidebar shows a feed's icon beside its name when offprint has found one. The browser loads offprint's own small re-encoded copy, never an image from the publisher. Refresh, on a feed's or a folder's page, refreshes its feeds while you wait, and the button beside Subscribe to a feed refreshes every feed.

## Configuration

offprint reads its settings from environment variables, or from a `.env` file in the directory it starts in (see `.env.example`). The image sets the values in the last column.

| Variable | Meaning | Default | Image |
| --- | --- | --- | --- |
| `DATABASE_URL` | PostgreSQL 15 or later, as `postgres://` or `postgresql://`. | required | |
| `APP_KEY` | Encrypts the session cookies: `base64:` and 32 random bytes, as `key:generate --show` or `echo "base64:$(openssl rand -base64 32)"` prints it. Keep it stable: a new key signs every browser out. | required | |
| `APP_URL` | The public origin. Outside `local` the server answers only requests for this host and its subdomains, and other hosts get 400. An `https` URL makes the session cookie `Secure`. | `http://localhost` | |
| `SERVER_PORT` | The port to listen on. Falls back to `PORT` when unset. | `8000` | |
| `SERVER_HOST` | The address to listen on. | `127.0.0.1` | `0.0.0.0` |
| `TRUSTED_PROXIES` | Proxies whose `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host` to believe: `*`, or a comma-separated list of addresses and networks such as `10.0.0.0/8`. Set it when a proxy is the only way in, so the web reader's redirects keep the proxy's `https` and sign-in limits count each client, not the proxy. Behind Docker's port publishing the proxy's address isn't 127.0.0.1 (see [Reaching it from another machine](#reaching-it-from-another-machine)). Unset trusts none. | none | |
| `APP_ENV` | `production`, `staging` or `local`. | `production` | |
| `APP_DEBUG` | Detailed error pages. Never enable it on a server others can reach. | `false` | |
| `APP_NAME` | The name the web reader's page titles end with, as in `Starred · offprint`. It also names the session cookie and the cache prefix, so renaming it signs out every browser not kept signed in and starts the sign-in attempt counts over. `.env.example` sets `offprint`. | `Laravel` | `offprint` |
| `SESSION_LIFETIME` | Minutes an idle browser session lasts. "Keep me signed in" outlasts it, until the account signs out in any browser. | `120` | |
| `LOG_LEVEL`, `LOG_FORMAT` | Log level, such as `info` or `info,app=debug`, and `text` or `json`. Logs go to standard error. | `info`, `json` (`text` in `local`) | |

## Deploying to Railway

Railway builds the repository's Dockerfile, and the rest is set on the service: Railway no longer reads a `railway.json` for a new service.

1. Create a project with a PostgreSQL service (version 15 or later) and a service deployed from this repository.
2. Generate a public domain for the offprint service (leaving the target port on its default, or `8000`). offprint listens on the `PORT` Railway injects.
3. In the offprint service's settings, set the pre-deploy command to `/app/offprint migrate --force` and the healthcheck path to `/up`, and turn on Wait for CI, so Railway skips a commit whose checks fail. Revert such a commit before merging anything else, because CI checks the next commit as an upgrade from it, not from what is deployed. The revert's own checks can fail too, because they compare it with that commit. Merge it anyway, since it restores what is deployed, and make the change again in a new pull request. Keep one replica and leave Serverless off, as they are by default: the server polls feeds every minute, and a sleeping service stops polling.
4. Set these variables on the offprint service:
    - `DATABASE_URL` to `${{Postgres.DATABASE_URL}}`, the database's private URL.
    - `APP_KEY` to the output of `echo "base64:$(openssl rand -base64 32)"`, or of `docker run --rm offprint /app/offprint key:generate --show`.
    - `APP_URL` to `https://${{RAILWAY_PUBLIC_DOMAIN}}`, or to `https://` and your own domain.
    - `TRUSTED_PROXIES` to `*`. Railway's edge is the only public way in, and it replaces any `X-Forwarded-For` a client sends rather than appending to it ([Railway staff, October 2026](https://station.railway.com/questions/supported-client-ip-trust-boundary-for-f-0e4c52d9)), so a client can't choose the address its sign-ins count against. Other services in the same project reach the port privately, without the edge, and can send any `X-Forwarded-For`, so keep only services you trust in the project.
    - `RAILWAY_DEPLOYMENT_DRAINING_SECONDS` to `30`. Railway otherwise kills the old deployment the moment it tells it to stop, and offprint takes up to 20 seconds to finish the requests it's answering.
5. Deploy. Railway runs the migrations, waits for `/up` to answer 200, then switches traffic to the new deployment.
6. Create your account with `railway ssh`, then `/app/offprint user:create you@example.org`.

Clients must use the `https://` URL. Railway redirects plain HTTP to HTTPS, and a redirected POST arrives as a GET, so a native client's sign-in over `http://` fails.

## Security

- App passwords are 32 random characters, and offprint stores only their SHA-256 hashes. Browser passwords are hashed with bcrypt. Failed sign-ins are limited per account and client address: 10 a minute for native clients (ClientLogin) and 5 a minute in the browser.
- Each account sees and changes only the articles of feeds it subscribes to.
- The server fetches only public HTTP and HTTPS addresses, checked again after every redirect and DNS lookup, and it reads at most 10 MiB per feed with a 30-second limit. It never fetches private, loopback or link-local addresses, so a subscription can't reach a host on your network that has only such an address.
- Feed HTML is sanitized when it's stored, so native clients receive only sanitized HTML, unless a feed takes over the parser, as described below. The web reader's pages carry no article HTML, only titles and links, and may run only their own scripts.
- The image runs as an unprivileged user and holds no secrets. Pass them as environment variables.
- On Linux, every offprint process makes itself non-dumpable as soon as its `main()` runs, so from then on a process of its user without `CAP_SYS_PTRACE` gets no new access to its environment, memory or open files. The child that parses each fetched feed, and the one that re-encodes each fetched icon and reads each fetched site page's icon links, can also open no file or socket. The cost is that a crash writes no core dump, that a panic's backtrace from an execute-only binary names no frames, and that a debugger or `strace` needs `CAP_SYS_PTRACE` to attach to an offprint process.
- Linux hides an offprint process this way from its first instruction, and not only from its `main()` on, when the process that starts it can't read the binary, unless the host's `fs.suid_dumpable` is 1, a debugging setting. In the image, the binary is root's and execute-only, under directories only root can write. Docker's default capabilities can let the process that starts the server, or a command you run with `docker exec`, read any file, so the quick start starts the server's container with `--cap-drop ALL`. Outside the image, run offprint as a user of its own, with the binary execute-only (`chmod 0111`), owned by another user, at a path none of whose directories that user owns or can write, such as `/usr/local/bin`.
- A feed that took over the parser would choose what offprint stores for that feed, unsanitized HTML included, and an icon or a site page that took over the icon child would choose that feed's icon. Either would also keep every power of offprint's user except opening a file or socket, and could leave a process running to use them later. It could signal any process of that user, or lower its priority or its limits, which can stop the server. It could create, rename, remove, truncate or `chmod` files wherever that user's permissions allow. The image ships no file owned by that user, and the only shipped directories that user can write are scratch directories such as `/tmp`. Where `kernel.yama.ptrace_scope` is 0 or Yama is absent, it could also read or take over any dumpable process of that user, such as a shell opened in the container, which holds the container's environment, or an offprint process not yet hidden. That could be the next child, before it limits itself, or a command you run, such as `user:create`, with the environment it holds.

## Known limitations

- A feed encoded in UTF-16 fails with "the response isn't a feed", whatever its declaration says, and one in ISO-2022-JP can fail even when its declaration names it. UTF-8 reads, except a JSON Feed that starts with a byte order mark, which fails the same way. The encodings that keep ASCII as is, such as Shift_JIS, EUC-JP and windows-1252, read when the feed's XML declaration names them. When only its `Content-Type` does, the feed is read as UTF-8, so a character outside ASCII can fail it with "the response isn't a feed" or leave some of its text and links missing or wrong.
- On a host with no IPv4 address of its own, whose resolver answers for IPv4-only sites inside a prefix outside `2000::/3`, such as NAT64's well-known `64:ff9b::/96`, a feed served only over IPv4 can't be fetched.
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

The binary embeds the reader's production build from `dist/`, which `npm run build` writes, so run it before `cargo build` or `cargo test`.

## Checks

```shell
npm run build && cargo test
cargo fmt --check && cargo clippy --all-targets -- -D warnings
npm run types:check && npm run check && npm test
docker build -t offprint .
```

CI also deploys the built image against PostgreSQL, on a database that the commit before built and filled: it migrates, serves, signs a native client in and lets the server poll. The upgraded database must end with the schema an empty one gets. A pull request that edits or renames a migration the base branch already has is refused, because a deployed database runs each migration once, by its file name. One whose only changes under `database/migrations` are removals is not refused. Remove only a migration that no deployed database still needs to run, since one that hasn't run it never will.

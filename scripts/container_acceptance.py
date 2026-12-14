#!/usr/bin/env python3
"""Deploy the offprint image against PostgreSQL in Docker and check what a deployment must keep (AC7).

  1. `key:generate --show`, then the pre-deploy `migrate --force`, from the image itself.
  2. Serve on the `PORT` a platform injects; `/up` answers 200, also for Railway's health-check host;
     other hosts get 400; the embedded reader's assets are served.
  3. `user:create` and `app-password:create`; sign in through the browser API and the Reader API;
     subscribe to a public feed, which the production server parses in its `feeds:parse` child, and check
     the feed stored entries without an error; serve a feed from a container on the private network and
     check the outbound guard refuses it, by address and by name; mark one article read and starred
     natively and star another in the browser.
  4. Replace the app container: the browser session, the native token, the articles and their state survive.
  5. Start two app containers at once with every feed overdue and one feed slow to answer: pg_locks shows
     one container holding the poller lock, and the PostgreSQL statement log shows it held across the other's
     attempt and across its own refresh, with every due-feeds query and feed write its own; only it logs a poll.
  6. Stop the database: `/up` still answers 200, because it checks only that the application booted, while
     the browser session, which lives in PostgreSQL, answers a bare 500.

Everything runs on a private network. Only the app port is published, on 127.0.0.1, and neither the
database nor the private feed's server is published. The run removes the containers, the network and the
volume it created, and nothing else, when it ends, fails, or stops on SIGTERM, SIGHUP or SIGINT, also when
SIGHUP comes from a terminal that has gone; a signal after teardown's first line is ignored. The database's
volume is unnamed, so a run never mounts or removes an existing one. Each container, the network and the
volume carry the label `offprint.acceptance=<prefix>`, and the run prints its prefix first, so what a run
killed with SIGKILL left behind is listed by `docker ps -a --filter label=offprint.acceptance=<prefix>` and
the same filter on `docker volume ls` and `docker network ls`.

  OFFPRINT_IMAGE     image to test (default offprint:latest, from `docker build -t offprint .`)
  OFFPRINT_PREFIX    prefix of every container and network name (default offprint-acceptance- and six
                     random hex digits, so concurrent runs never share a name)
  OFFPRINT_PORT      host port on 127.0.0.1 (default 18400); concurrent runs each need their own
  OFFPRINT_FEED      public feed to subscribe to (default https://xkcd.com/atom.xml)
  OFFPRINT_SLOW_URL  public URL that takes seconds to answer, so a poll holds the lock (default
                     https://httpbin.org/delay/10)
"""

import email.message
import json
import os
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime

IMAGE = os.environ.get("OFFPRINT_IMAGE", "offprint:latest")
PREFIX = os.environ.get("OFFPRINT_PREFIX") or f"offprint-acceptance-{secrets.token_hex(3)}-"
PORT = int(os.environ.get("OFFPRINT_PORT", "18400"))
FEED = os.environ.get("OFFPRINT_FEED", "https://xkcd.com/atom.xml")
SLOW_URL = os.environ.get("OFFPRINT_SLOW_URL", "https://httpbin.org/delay/10")

BASE = f"http://127.0.0.1:{PORT}"
CONTAINER_PORT = 8080
NETWORK, DB, FIXTURE = f"{PREFIX}net", f"{PREFIX}db", f"{PREFIX}fixture"
READ = "user/-/state/com.google/read"
STARRED = "user/-/state/com.google/starred"
SOURCE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src", "actions", "feeds", "mod.rs")
with open(SOURCE) as source:
    POLLER_LOCK = int(re.search(r"pub const POLLER_LOCK: i64 = (0x[0-9a-fA-F_]+);", source.read()).group(1), 0)
LABEL = f"offprint.acceptance={PREFIX}"
TEMPORARY = []
# What this run created, as (kind, id), so teardown removes those and never another run's resources.
CREATED = []
STOPS = (signal.SIGTERM, signal.SIGHUP, signal.SIGINT)
# The standard streams that are a terminal, which a hangup takes away. A stream sent to a file keeps working,
# and one that is closed, as with `>&-`, is None.
TERMINALS = [stream.fileno() for stream in (sys.stdout, sys.stderr) if stream is not None and stream.isatty()]
POSTGRES, NGINX = "postgres:18-alpine", "nginx:alpine"


def main():
    # Python ends on SIGTERM and SIGHUP without unwinding, so `finally` wouldn't tear down.
    for stop in STOPS:
        signal.signal(stop, stopped)
    try:
        step(f"run {PREFIX}: what it creates carries the label {LABEL}")
        run()
    finally:
        teardown()


def stopped(number, _):
    if number == signal.SIGHUP:
        # A SIGHUP usually means the terminal has gone, and a write to it would raise before teardown.
        devnull = os.open(os.devnull, os.O_WRONLY)
        for stream in TERMINALS:
            os.dup2(devnull, stream)
    sys.exit(f"stopped by {signal.Signals(number).name}")


def run():
    # create() holds off a stop until Docker answers, which waits out a pull, so a missing image is pulled
    # first, where a stop ends the pull. An image that can't be pulled fails the run here, before anything
    # is created.
    for image in (IMAGE, POSTGRES, NGINX):
        if subprocess.run(["docker", "image", "inspect", image], capture_output=True).returncode != 0:
            step(f"pull {image}")
            docker("pull", image)
    db_password = secrets.token_urlsafe(24)
    step("generate APP_KEY with the image")
    key = one_off("key-generate", IMAGE, "/app/offprint", "key:generate", "--show").strip()
    check(key.startswith("base64:"), "key:generate --show prints a base64 key")
    env = {
        "APP_KEY": key,
        "APP_URL": BASE,
        "DATABASE_URL": f"postgres://postgres:{db_password}@{DB}:5432/offprint",
        "PORT": str(CONTAINER_PORT),
    }

    step("start PostgreSQL 18 on a private network, unpublished")
    create("network", NETWORK)
    # `docker volume create NAME` succeeds when NAME already exists, so a named volume could be someone else's...
    volume = create("volume")
    run_container(
        "--name", DB, "--network", NETWORK, "-v", f"{volume}:/var/lib/postgresql",
        "-e", f"POSTGRES_PASSWORD={db_password}", "-e", "POSTGRES_DB=offprint",
        POSTGRES, "postgres", "-c", "log_line_prefix=%m [%p] %h ",
    )
    wait_for(lambda: subprocess.run(
        ["docker", "exec", DB, "pg_isready", "-h", "127.0.0.1", "-U", "postgres", "-d", "offprint"], capture_output=True
    ).returncode == 0, "PostgreSQL to accept connections")
    print(f"  ports of {DB}: {docker('port', DB).strip() or 'none published'}")

    step("pre-deploy: migrate --force from the image")
    print(indent(app_command(env, "migrate", "--force")))

    step("serve")
    serve(env, "app-1")
    check(http("GET", "/up")[0] == 200, "/up answers 200")
    check(http("GET", "/up", headers={"Host": "healthcheck.railway.app"})[0] == 200,
          "/up answers 200 for Railway's health-check host")
    check(http("GET", "/app", headers={"Host": "attacker.example"})[0] == 400, "another Host gets 400")
    status, _, shell = http("GET", "/app")
    assets = re.findall(r'(?:src|href)="(/vendor/reader/[^"]+)"', shell.decode())
    check(status == 200 and len(assets) >= 2, f"/app serves the reader shell referencing {assets}")
    for asset in assets:
        status, headers, body = http("GET", asset)
        check(status == 200 and len(body) > 0, f"{asset} answers 200 ({len(body)} bytes, {headers.get('content-type')})")
    print(f"  published: {docker('port', name('app-1')).strip()}")

    step("create an account and an app password")
    # Without a terminal the password prompt takes its default, so the command generates one and prints it once.
    created = app_command(env, "user:create", "Alice", "alice@example.org")
    password = re.search(r"^Browser password: (\S+)$", created, re.M).group(1)
    print(indent(created.replace(password, "<generated>")))
    issued = app_command(env, "app-password:create", "alice@example.org", "acceptance")
    app_password = next(line for line in issued.splitlines() if re.fullmatch(r"[A-Za-z0-9]{32}", line.strip()))

    step("sign in from the browser and from a native client")
    browser = Browser()
    status, guest = browser.json("GET", "/web-api/session")
    check(status == 401 and guest == {"message": "Unauthenticated."}, f"a guest's session answers 401: {guest}")
    status, session = browser.json("POST", "/web-api/session",
                                   {"email": "alice@example.org", "password": password, "remember": True})
    check(status == 200 and session["user"]["email"] == "alice@example.org", "the browser signs in")
    check("offprint_session" in browser.cookies, f"the session cookie is offprint_session: {sorted(browser.cookies)}")
    status, session = browser.json("GET", "/web-api/session")
    check(status == 200 and session["user"]["email"] == "alice@example.org", "the signed-in session answers 200")
    native = Native(app_password)

    step("subscribe to a public feed, which its first subscription fetches at once")
    feed = native.subscribe(FEED)
    items = wait_for(lambda: ids if len(ids := native.item_ids(f"feed/{feed}")) >= 2 else None,
                     f"{FEED}'s entries", timeout=150)
    first, second = items[:2]
    print(f"  feed/{feed} has items {items}")
    fetched, last_error, entries = psql(
        f"SELECT last_fetched_at IS NOT NULL, last_error, (SELECT count(*) FROM entries WHERE feed_id = {feed}) "
        f"FROM feeds WHERE id = {feed}"
    ).strip().split("|")
    check(fetched == "t" and last_error == "" and int(entries) >= 2,
          f"{FEED} was fetched and parsed in the child: {entries} entries, no last_error")
    psql(f"UPDATE feeds SET next_fetch_at = now() - interval '1 minute' WHERE id = {feed}")
    lines = wait_for(lambda: polled(name("app-1")), "app-1 to poll the feed, now due, and log it", timeout=90)
    check("://" not in "".join(lines), f"app-1 logs its poll without a URL: {lines[-1]}")

    step("serve a feed on the private network: the outbound guard never fetches it")
    private_feed(native)

    step("mark one article read and starred natively, star another in the browser")
    check(native.edit(first, a=[READ, STARRED]) == "OK", f"edit-tag on {first} answers OK")
    status, entry = browser.json("PATCH", f"/web-api/entries/{second}/state", {"starred": True})
    check(status == 200 and entry["is_starred"], f"the browser stars {second}")
    entry = browser.entry(feed, first)
    check(entry["is_read"] and entry["is_starred"], f"the browser sees {first} read and starred")
    check(set(native.item_ids(STARRED)) == {first, second}, "the native client sees both stars")
    before = database_counts()
    print(f"  database: {before}")

    step("replace the app container")
    started = time.monotonic()
    docker("stop", name("app-1"))
    exit_code = docker("inspect", "-f", "{{.State.ExitCode}}", name("app-1")).strip()
    print(f"  app-1 stopped in {time.monotonic() - started:.1f}s with exit code {exit_code}")
    docker("rm", name("app-1"))
    serve(env, "app-2")
    status, session = browser.json("GET", "/web-api/session")
    check(status == 200 and session["user"]["email"] == "alice@example.org", "the browser session survives")
    check(set(native.item_ids(STARRED)) == {first, second}, "the native token and both stars survive")
    entry = browser.entry(feed, first)
    check(entry["is_read"] and entry["is_starred"], f"{first} is still read and starred")
    after = database_counts()
    check(after == before, f"accounts, sessions, articles and states are unchanged: {after}")

    step("two app containers at once: one polls, the other skips")
    native.subscribe(SLOW_URL)
    docker("stop", name("app-2"))
    psql("UPDATE feeds SET next_fetch_at = now() - interval '1 minute'")
    psql("ALTER SYSTEM SET log_statement = 'all'")
    psql("SELECT pg_reload_conf()")
    since = docker("exec", DB, "date", "-u", "+%Y-%m-%dT%H:%M:%SZ").strip()
    app_3 = create("container", *app_args(env, "app-3"))
    # A thread starts with its creator's signal mask, so blocking the stops while the pool creates its
    # workers keeps them blocked in the workers from their first instruction. A stop then always reaches
    # the main thread, during teardown too.
    with ThreadPoolExecutor(2) as pool:
        unblocked = signal.pthread_sigmask(signal.SIG_BLOCK, STOPS)
        try:
            starts = [pool.submit(docker, "start", container) for container in (name("app-2"), app_3)]
        finally:
            signal.pthread_sigmask(signal.SIG_SETMASK, unblocked)
    for started in starts:
        started.result()
    holders = sample_lock_holders(seconds=15)
    psql("ALTER SYSTEM RESET log_statement")
    psql("SELECT pg_reload_conf()")
    report_pollers(since, holders)
    check_fixture_untouched()

    step("stop the database: /up does not depend on it")
    docker("stop", DB)
    check(http("GET", "/up")[0] == 200, "/up still answers 200 without the database")
    status, error = Browser().json("GET", "/web-api/session")
    check(status == 500 and error == {"message": "Server Error"},
          f"without the database the session store fails and /web-api/session answers 500: {error}")


def private_feed(native):
    """Serve a feed from nginx on the private network, unpublished, and subscribe to it by address and by
    its Docker DNS name. The outbound guard refuses both before any request, so this proves the guard, not
    what the parser would make of the feed."""
    directory = tempfile.mkdtemp(prefix=PREFIX)
    TEMPORARY.append(directory)
    os.chmod(directory, 0o755)
    with open(os.path.join(directory, "feed.xml"), "w") as body:
        body.write('<rss version="2.0"><channel><title>Private</title><item><guid>private</guid>'
                   "<title>Private</title></item></channel></rss>")
    os.chmod(os.path.join(directory, "feed.xml"), 0o644)
    run_container("--name", FIXTURE, "--network", NETWORK, "-v", f"{directory}:/usr/share/nginx/html:ro",
                  NGINX)
    address = container_ip(FIXTURE)
    print(f"  ports of {FIXTURE}: {docker('port', FIXTURE).strip() or 'none published'}")
    reachable = wait_for(lambda: subprocess.run(
        ["docker", "exec", DB, "wget", "-qO-", f"http://{FIXTURE}/feed.xml"], capture_output=True
    ).stdout[:60], f"{FIXTURE} to serve the feed on the network")
    print(f"  {DB} fetches http://{FIXTURE}/feed.xml over the network: {reachable!r}...")

    by_address = f"http://{address}/feed.xml"
    refused = native.quickadd(by_address)
    check(refused.get("numResults") == 0 and "streamId" not in refused, f"quickadd refuses {by_address}: {refused}")

    by_name = f"http://{FIXTURE}/feed.xml"
    feed = native.subscribe(by_name)
    last_error = wait_for(lambda: (psql(f"SELECT last_error FROM feeds WHERE id = {feed} "
                                        "AND last_error <> 'the last refresh didn''t finish'").strip() or None),
                          f"the poller to try {by_name}", timeout=150)
    entries = psql(f"SELECT count(*) FROM entries WHERE feed_id = {feed}").strip()
    check(entries == "0", f"{by_name} stored no entries and failed with: {last_error}")
    check_fixture_untouched()


def check_fixture_untouched():
    app_addresses = {container_ip(name(suffix)) for suffix in ("app-1", "app-2", "app-3") if exists(name(suffix))}
    requests = [line for line in docker_logs(FIXTURE).splitlines() if "GET /feed.xml" in line]
    from_app = [line for line in requests if line.split()[0] in app_addresses]
    print(f"  {FIXTURE} access log: {len(requests)} request(s), from {sorted({line.split()[0] for line in requests})}")
    check(not from_app, f"no app container ({sorted(app_addresses)}) ever reached {FIXTURE}")


def serve(env, suffix):
    run_container(*app_args(env, suffix, publish=True))
    wait_for(lambda: http("GET", "/up")[0] == 200, f"{suffix} to answer /up")


def app_args(env, suffix, publish=False):
    ports = ["-p", f"127.0.0.1:{PORT}:{CONTAINER_PORT}"] if publish else []
    return ["--name", name(suffix), "--network", NETWORK, *env_args(env), *ports, IMAGE]


def app_command(env, *args):
    """Run the binary in a one-off container, as an operator does, and return all it printed."""
    return one_off(args[0].replace(":", "-"), "--network", NETWORK, *env_args(env), IMAGE, "/app/offprint", *args,
                   stderr=True)


def sample_lock_holders(seconds):
    """Which client address held the poller's advisory lock, sampled every quarter second."""
    query = (
        "SELECT a.client_addr FROM pg_locks l JOIN pg_stat_activity a USING (pid) "
        f"WHERE l.locktype = 'advisory' AND l.granted AND (l.classid::bigint << 32 | l.objid::bigint) = {POLLER_LOCK}"
    )
    holders = []
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        rows = [row for row in psql(query).splitlines() if row]
        holders.append((time.strftime("%H:%M:%S"), rows))
        time.sleep(0.25)
    return holders


def report_pollers(since, holders):
    addresses = {container_ip(name(suffix)): name(suffix) for suffix in ("app-2", "app-3")}
    log = docker_logs(DB, since)
    # A multi-line statement continues on lines without the log prefix.
    records = re.split(r"\n(?=\d{4}-\d\d-\d\d )", log)
    attempts, due_queries, feed_writes, ends = [], [], [], {}
    for record in records:
        match = re.match(r"(\S+ \S+) UTC \[(\d+)\] (\S+) LOG:\s+(?:statement|execute [^:]*): (.*)", record, re.S)
        if not match:
            continue
        at, pid, host, statement = match.groups()
        who = addresses.get(host, host)
        if "pg_try_advisory_xact_lock" in statement:
            attempts.append((at, who, pid))
        elif re.search(r'\bfrom "?feeds"?\s.*next_fetch_at"?\s*<=', statement, re.I | re.S):
            due_queries.append((at, who, pid))
        elif re.match(r'\s*update "?feeds"?\s', statement, re.I):
            feed_writes.append((at, who, pid))
        elif statement.strip() in ("ROLLBACK", "COMMIT") and any(pid == tried for _, _, tried in attempts):
            ends.setdefault(pid, at)
    lasted = {pid: f"{seconds_between(at, ends[pid]):.3f}s" if pid in ends else "still open" for at, _, pid in attempts}
    for at, who, pid in attempts:
        print(f"  {at} {who} tries the poller lock (backend {pid}); its lock transaction ends at {ends.get(pid)}, "
              f"after {lasted[pid]}")
    for at, who, pid in due_queries:
        print(f"  {at} {who} selects the due feeds (backend {pid})")
    print(f"  feed writes: {[(at, who) for at, who, _ in feed_writes]}")
    span = [at for at, rows in holders if rows]
    held = {addresses.get(row, row) for _, rows in holders for row in rows}
    print(f"  pg_locks samples: lock {POLLER_LOCK:#x} held in {len(span)} of {len(holders)} samples, by {sorted(held)}")

    # A lock held for less than the sampling interval can slip between samples...
    check(span and len(held) == 1, f"pg_locks shows one container holding the poller lock: {sorted(held)} "
          f"(lock transactions: {[(who, lasted[pid]) for _, who, pid in attempts]})")
    winner = held.pop()
    check({who for _, who, _ in attempts} == set(addresses.values()), "both containers tried the lock")
    loser = (set(addresses.values()) - {winner}).pop()
    won_at, _, won_pid = next(attempt for attempt in attempts if attempt[1] == winner)
    lost_at = next(at for at, who, _ in attempts if who == loser)
    # No end in the log yet means the lock is still held, which outlasts everything the log shows. The log
    # counts milliseconds, and both containers often try within the same one, so equal times are in order...
    held_until = ends.get(won_pid, "9999")
    check(won_at <= lost_at <= held_until,
          f"{winner} held the lock from {won_at} to {ends.get(won_pid)}, across {loser}'s attempt at {lost_at}")
    check(due_queries and {who for _, who, _ in due_queries} == {winner},
          f"every due-feeds query came from {winner}: {[(at, who) for at, who, _ in due_queries]}")
    check(feed_writes and all(who == winner and won_at <= at <= held_until for at, who, _ in feed_writes),
          f"every feed write came from {winner} while it held the lock ({len(feed_writes)} writes)")
    logged = wait_for(lambda: {who: lines for who in addresses.values() if (lines := polled(who, since))} or None,
                      "the polling container to log its poll", timeout=90)
    for who, lines in logged.items():
        print(f"  {who} logs: {lines[-1]}")
    check(list(logged) == [winner], f"only {winner} logs a poll")


def seconds_between(start, end):
    """Seconds between two of PostgreSQL's log timestamps."""
    return (datetime.fromisoformat(end) - datetime.fromisoformat(start)).total_seconds()


def database_counts():
    row = psql(
        "SELECT (SELECT count(*) FROM users), (SELECT count(*) FROM app_passwords), (SELECT count(*) FROM sessions), "
        "(SELECT count(*) FROM entries), (SELECT count(*) FROM entry_states WHERE is_read), "
        "(SELECT count(*) FROM entry_states WHERE is_starred)"
    ).strip()
    return dict(zip(["users", "app_passwords", "sessions", "entries", "read", "starred"], row.split("|")))


class Browser:
    """The requests the web reader makes, with its cookies and its CSRF header."""

    def __init__(self):
        self.cookies = {}

    def request(self, method, path, body=None):
        headers = {"Accept": "application/json"}
        if self.cookies:
            headers["Cookie"] = "; ".join(f"{k}={v}" for k, v in self.cookies.items())
        if "XSRF-TOKEN" in self.cookies:
            headers["X-XSRF-TOKEN"] = urllib.parse.unquote(self.cookies["XSRF-TOKEN"])
        if body is not None:
            headers["Content-Type"] = "application/json"
            body = json.dumps(body).encode()
        status, response_headers, content = http(method, path, headers=headers, body=body)
        for cookie in response_headers.get_all("set-cookie") or []:
            pair, _, attributes = cookie.partition(";")
            key, _, value = pair.strip().partition("=")
            if "max-age=0" in attributes.lower() or not value:
                self.cookies.pop(key, None)
            else:
                self.cookies[key] = value
        return status, response_headers, content

    def json(self, method, path, body=None):
        status, _, content = self.request(method, path, body)
        return status, json.loads(content) if content else None

    def entry(self, feed, item):
        """An entry as the reader lists it on its feed's page, found by its Reader API item id."""
        status, page = self.json("GET", f"/web-api/entries?feed={feed}")
        check(status == 200, f"the browser lists feed {feed}'s entries (answered {status})")
        return next(entry for entry in page["entries"] if str(entry["id"]) == item)


class Native:
    """A Reader API client signed in with an app password, as NetNewsWire and Newsboat are."""

    def __init__(self, app_password):
        status, _, body = http("POST", "/accounts/ClientLogin",
                               form=[("Email", "alice@example.org"), ("Passwd", app_password)])
        check(status == 200, f"ClientLogin with the app password issues a token (answered {status})")
        self.auth = re.search(r"^Auth=(\S+)$", body.decode(), re.M).group(1)
        self.token = self.call("GET", "/reader/api/0/token").decode().strip()

    def call(self, method, path, form=None):
        status, _, body = http(method, path, headers={"Authorization": f"GoogleLogin auth={self.auth}"}, form=form)
        if status != 200:
            sys.exit(f"FAILED: {method} {path} answered {status}: {body[:200]!r}")
        return body

    def subscribe(self, url):
        added = self.quickadd(url)
        print(f"  quickadd {url}: {added}")
        return added["streamId"].removeprefix("feed/")

    def quickadd(self, url):
        return json.loads(self.call("POST", "/reader/api/0/subscription/quickadd", [("quickadd", url), ("T", self.token)]))

    def item_ids(self, stream):
        query = urllib.parse.urlencode({"s": stream, "n": 50})
        refs = json.loads(self.call("GET", f"/reader/api/0/stream/items/ids?{query}"))["itemRefs"]
        return [ref["id"] for ref in refs]

    def edit(self, item, a):
        form = [("i", item), *(("a", tag) for tag in a), ("T", self.token)]
        return self.call("POST", "/reader/api/0/edit-tag", form).decode()


def http(method, path, headers=None, body=None, form=None):
    headers = dict(headers or {})
    if form is not None:
        headers["Content-Type"] = "application/x-www-form-urlencoded"
        body = urllib.parse.urlencode(form).encode()
    request = urllib.request.Request(BASE + path, data=body, method=method, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return response.status, response.headers, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read()
    except (urllib.error.URLError, ConnectionError):
        return 0, email.message.Message(), b""


def psql(sql):
    return docker("exec", DB, "psql", "-U", "postgres", "-d", "offprint", "-At", "-c", sql)


def container_ip(container):
    return docker("inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", container).strip()


def polled(container, since=None):
    """The poller's log lines, one for each tick that refreshed a feed."""
    return [line.strip() for line in docker_logs(container, since).splitlines() if "Polled due feeds" in line]


def exists(made, kind="container"):
    return subprocess.run(["docker", kind, "inspect", made], capture_output=True, start_new_session=True).returncode == 0


def docker_logs(container, since=None):
    since_args = ["--since", since] if since else []
    result = subprocess.run(["docker", "logs", *since_args, container], capture_output=True, text=True)
    return result.stdout + result.stderr


def env_args(env):
    return [arg for key, value in env.items() for arg in ("-e", f"{key}={value}")]


def name(suffix):
    return f"{PREFIX}{suffix}"


def docker(*args, stderr=False):
    # In a session of its own, a terminal's hangup or a signal to this process group reaches only this script,
    # so a `docker create` it is waiting for finishes rather than dying halfway.
    result = subprocess.run(["docker", *args], capture_output=True, text=True, start_new_session=True)
    if result.returncode != 0:
        sys.exit(f"{shown(args)} failed ({result.returncode}): {result.stderr.strip()}")
    return result.stdout + (result.stderr if stderr else "")


def shown(args):
    """A docker command as it may be printed: each `-e` value is hidden, as those hold the key and the
    database password."""
    hidden = [f"{arg.split('=', 1)[0]}=…" if before == "-e" else arg for before, arg in zip(("",) + args, args)]
    return " ".join(["docker", *hidden])


def create(kind, *args):
    """`docker <kind> create`, remembering what Docker returns for teardown. A container or network name
    that is taken fails the command, so the run never claims what another made. The stop signals wait
    until Docker has answered, after pulling the image if it must, and the id is recorded, so a stopped run
    never leaves what it didn't record. That holds only with no other thread alive: the mask covers only the
    calling thread, so the kernel can hand a stop to another thread, and Python then runs the handler in the
    main thread during the call."""
    assert threading.active_count() == 1, "create() runs with no other thread alive"
    signal.pthread_sigmask(signal.SIG_BLOCK, STOPS)
    try:
        made = docker(kind, "create", "--label", LABEL, *args).strip()
        CREATED.append((kind, made))
    finally:
        signal.pthread_sigmask(signal.SIG_UNBLOCK, STOPS)
    return made


def run_container(*args):
    """`docker run -d` in two steps, so a container that is created but can't start, as when its port is
    taken, is still removed."""
    container = create("container", *args)
    docker("start", container)
    return container


def one_off(suffix, *args, stderr=False):
    """`docker run --rm` as `create --rm` and `start -a`, so the container is recorded before it runs and
    teardown removes it if the run stops first."""
    create("container", "--rm", "--name", name(suffix), *args)
    return docker("start", "-a", name(suffix), stderr=stderr)


def teardown():
    # A second signal must not cut the removals short. The pool's workers are created with the stops blocked,
    # so the block covers every thread from this first line, and the ignore then covers any other. The docker
    # commands run in their own session, so a signal sent to this process group or a terminal's hangup
    # doesn't reach them.
    signal.pthread_sigmask(signal.SIG_BLOCK, STOPS)
    for stop in STOPS:
        signal.signal(stop, signal.SIG_IGN)
    for kind, made in reversed(CREATED):
        remove = ["rm", "-f"] if kind == "container" else [kind, "rm"]
        subprocess.run(["docker", *remove, made], capture_output=True, start_new_session=True)
    for directory in TEMPORARY:
        shutil.rmtree(directory, ignore_errors=True)
    left = [made for kind, made in CREATED if exists(made, kind)]
    try:
        step("tear down")
        print(f"  removed {len(CREATED)} container(s), network(s) and volume(s) this run created; "
              f"left: {left or 'none'}", flush=True)
    except OSError:
        pass


def wait_for(condition, what, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = condition()
        if result:
            return result
        time.sleep(1)
    sys.exit(f"timed out after {timeout}s waiting for {what}")


def check(condition, what):
    if not condition:
        sys.exit(f"FAILED: {what}")
    print(f"  ok: {what}")


def step(what):
    print(f"[{time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())}] {what}", flush=True)


def indent(text):
    return "\n".join(f"  | {line}" for line in text.strip().splitlines())


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Run a release server through N full polls of real feeds and check that its memory stays bounded.

Each poll makes every feed due and clears its validators, so every feed answers 200 and is parsed and
stored again, the most work a poll can do. The script waits for the server's own tick to finish the
poll, sampling the parse children's summed RSS while it runs, then records the server's VmRSS, VmHWM
and CPU time. After the last poll it waits idle, stops the server with SIGTERM and prints one JSON
line per poll and a summary.

It exits 1 when the server's RSS after any poll in the second half of the run is above --bound-mib,
so the first polls' warm-up doesn't count but memory that keeps growing, or settles too high, does.
It also exits 1 when every feed failed in any poll, which then parsed nothing; one feed failing in every
poll, as a publisher answering 429 does, still passes.

It starts the server on 127.0.0.1 only, against a scratch database it empties first:

  OFFPRINT_DATABASE_URL  the scratch database's URL; never the development database `offprint`
  OFFPRINT_PSQL          a psql command for that database, e.g.
                         "docker exec -i offprint-pg psql -U postgres -d offprint_scratch -At"

Usage: python3 scripts/poller_memory.py --binary target/release/offprint --feeds FEEDS [--polls 20]
           [--bound-mib 256] [--idle 120] [--env NAME=VALUE ...] [--log FILE]
FEEDS is a text file with one URL per line or a JSON list of objects with a `url`. Each poll fetches
every feed once, so keep runs few: publishers can block a host that fetches them too often.
"""

import argparse
import base64
import json
import os
import secrets
import shlex
import signal
import socket
import subprocess
import sys
import time
import urllib.parse
import urllib.request

UNFINISHED = "the last refresh didn't finish"
EMAIL = "memory@example.org"


def main():
    args = arguments()
    # The framework also writes through DB_WRITE_URL, so any DB_* name could point the server elsewhere.
    names = [pair.split("=", 1)[0] for pair in args.env]
    if any(name == "DATABASE_URL" or name.startswith("DB_") for name in names):
        sys.exit("refusing --env DATABASE_URL or DB_*: the server uses OFFPRINT_DATABASE_URL, the database this script checks")
    database_url = os.environ["OFFPRINT_DATABASE_URL"]
    parts = urllib.parse.urlsplit(database_url)
    # The server's URL parser, laravel-rust-database's, follows host, port and dbname in the query over the URL's
    # own, so they could point it at a database other than the one psql's guard checks. It ignores hostaddr, a
    # blank host and the PG* variables. hostaddr is refused anyway, because libpq follows it.
    query = urllib.parse.parse_qs(parts.query, keep_blank_values=True)
    overrides = sorted({"dbname", "host", "hostaddr", "port"} & query.keys())
    if overrides:
        sys.exit(f"refusing {', '.join(overrides)} in OFFPRINT_DATABASE_URL's query: name them in the URL itself, "
                 "a socket directory percent-encoded as its host, as in postgres://%2Fvar%2Frun%2Fpostgresql/name")
    database = urllib.parse.unquote(parts.path.strip("/"))
    if database == "offprint":
        sys.exit("refusing to empty the development database `offprint`; use a scratch database")
    psql = shlex.split(os.environ["OFFPRINT_PSQL"])
    urls = feed_urls(args.feeds)

    environment = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "APP_ENV": "production",
        "APP_KEY": "base64:" + base64.b64encode(secrets.token_bytes(32)).decode(),
        "DATABASE_URL": database_url,
        "LOG_LEVEL": "warn",
    }
    environment.update(dict(pair.split("=", 1) for pair in args.env))
    # Before migrate, which writes through the URL first; seed checks again in the transaction that empties it.
    sql(psql, guard(database))
    subprocess.run([args.binary, "migrate", "--force"], env=environment, check=True, capture_output=True)
    seed(psql, database, urls)

    log = open(args.log, "w") if args.log else subprocess.DEVNULL
    # Picked just before the server binds it, so another process has the least time to take it.
    port = free_port()
    server = subprocess.Popen(
        [args.binary, "serve", "--host", "127.0.0.1", "--port", str(port)],
        env={"APP_URL": f"http://127.0.0.1:{port}", **environment},
        stdout=log,
        stderr=log,
    )
    try:
        wait_until_up(port, server)
        started = memory(server.pid)
        print(json.dumps({"poll": 0, **started}), flush=True)
        polls = [poll(n, server.pid, psql) for n in range(1, args.polls + 1)]
        time.sleep(args.idle)
        idle = memory(server.pid)
        print(json.dumps({"idle_seconds": args.idle, **idle}), flush=True)
    finally:
        server.send_signal(signal.SIGTERM)
        server.wait(timeout=30)

    settled = [p["rss_mib"] for p in polls[len(polls) // 2 :]]
    summary = {
        "feeds": len(urls),
        "polls": len(polls),
        "rss_start_mib": started["rss_mib"],
        "rss_after_polls_mib": [p["rss_mib"] for p in polls],
        "rss_idle_mib": idle["rss_mib"],
        "hwm_mib": idle["hwm_mib"],
        "peak_children_mib": max(p["peak_children_mib"] for p in polls),
        "peak_server_and_children_mib": max(p["peak_total_mib"] for p in polls),
        "server_cpu_seconds": idle["cpu_seconds"],
        "bound_mib": args.bound_mib,
        "within_bound": max(settled) <= args.bound_mib,
        "polls_where_every_feed_failed": [p["poll"] for p in polls if p["failed_feeds"] == len(urls)],
    }
    print(json.dumps(summary), flush=True)
    sys.exit(0 if summary["within_bound"] and not summary["polls_where_every_feed_failed"] else 1)


def arguments():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--binary", required=True)
    parser.add_argument("--feeds", required=True)
    parser.add_argument("--polls", type=int, default=20)
    parser.add_argument("--bound-mib", type=int, default=256)
    parser.add_argument("--idle", type=int, default=120, help="seconds to watch after the last poll")
    parser.add_argument("--env", action="append", default=[], help="NAME=VALUE for the server, repeatable")
    parser.add_argument("--log", help="file for the server's output")
    return parser.parse_args()


def feed_urls(path):
    text = open(path).read()
    if text.lstrip().startswith("["):
        return [feed["url"] for feed in json.loads(text)]
    return [line.strip() for line in text.splitlines() if line.strip() and not line.startswith("#")]


def sql(psql, statement):
    done = subprocess.run(psql, input="\\set ON_ERROR_STOP on\n" + statement, text=True, capture_output=True)
    if done.returncode != 0:
        sys.exit(f"psql exited with {done.returncode}:\n{done.stderr.strip()}")
    return done.stdout.strip()


def literal(text):
    return "'" + text.replace("'", "''") + "'"


def guard(database):
    """SQL that stops psql unless it is connected to `database`, the one OFFPRINT_DATABASE_URL names, and
    that database holds no account but the one this script creates. A database not migrated yet has no
    `users` table and passes."""
    return f"""DO $guard$
    DECLARE
        others bigint := 0;
    BEGIN
        IF current_database() <> {literal(database)} THEN
            RAISE EXCEPTION 'OFFPRINT_PSQL is connected to %, but OFFPRINT_DATABASE_URL names %',
                current_database(), {literal(database)};
        END IF;
        IF to_regclass('users') IS NOT NULL THEN
            SELECT count(*) INTO others FROM users WHERE email <> {literal(EMAIL)};
        END IF;
        IF others > 0 THEN
            RAISE EXCEPTION '% holds accounts this script did not create, % in all; use a scratch database',
                current_database(), others;
        END IF;
    END $guard$;"""


def seed(psql, database, urls):
    feeds = ",".join(f"({literal(url)}, '', now() + interval '1 day', now(), now())" for url in urls)
    sql(
        psql,
        f"""BEGIN;
        {guard(database)}
        TRUNCATE users, feeds RESTART IDENTITY CASCADE;
        INSERT INTO users (name, email, password, created_at, updated_at)
            VALUES ('memory', {literal(EMAIL)}, 'not a password hash', now(), now());
        INSERT INTO feeds (url, title, next_fetch_at, created_at, updated_at) VALUES {feeds};
        INSERT INTO subscriptions (user_id, feed_id, created_at, updated_at) SELECT 1, id, now(), now() FROM feeds;
        COMMIT;""",
    )


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def wait_until_up(port, server):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if server.poll() is not None:
            sys.exit(f"the server exited with {server.returncode}")
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{port}/up", timeout=2)
            return
        except OSError:
            time.sleep(0.2)
    sys.exit("the server didn't answer /up within 30 seconds")


def poll(n, pid, psql):
    """Make every feed due with no validators, then sample until the server's tick has refreshed them all."""
    forced = sql(
        psql,
        "UPDATE feeds SET next_fetch_at = now() - interval '1 minute', etag = NULL, last_modified = NULL; SELECT now();",
    ).splitlines()[-1]
    pending = f"""SELECT count(*) FROM feeds
        WHERE updated_at <= {literal(forced)}::timestamptz OR last_error = {literal(UNFINISHED)}"""
    peak_total, peak_children = 0, 0
    while True:
        sample = memory(pid)
        peak_total = max(peak_total, sample["rss_mib"] + sample["children_mib"])
        peak_children = max(peak_children, sample["children_mib"])
        if sql(psql, pending) == "0":
            break
        time.sleep(0.1)
    seconds, failed = sql(
        psql,
        """SELECT round(extract(epoch FROM max(updated_at) - min(updated_at))::numeric, 1),
            count(*) FILTER (WHERE last_error IS NOT NULL) FROM feeds""",
    ).split("|")
    result = {
        "poll": n,
        **memory(pid),
        "peak_children_mib": peak_children,
        "peak_total_mib": peak_total,
        "seconds": float(seconds),
        "failed_feeds": int(failed),
    }
    print(json.dumps(result), flush=True)
    return result


def memory(pid):
    status = {}
    for line in open(f"/proc/{pid}/status"):
        key, _, value = line.partition(":")
        if key in ("VmRSS", "VmHWM", "Threads"):
            status[key] = int(value.split()[0])
    children = sum(rss_kib(child) for child in descendants(pid))
    # utime and stime, the 14th and 15th fields, after the parenthesized command name.
    user, system = open(f"/proc/{pid}/stat").read().rpartition(")")[2].split()[11:13]
    return {
        "rss_mib": status["VmRSS"] // 1024,
        "hwm_mib": status["VmHWM"] // 1024,
        "threads": status["Threads"],
        "children_mib": children // 1024,
        "cpu_seconds": round((int(user) + int(system)) / os.sysconf("SC_CLK_TCK"), 2),
    }


def descendants(pid):
    found = []
    try:
        for task in os.listdir(f"/proc/{pid}/task"):
            for child in open(f"/proc/{pid}/task/{task}/children").read().split():
                found.append(int(child))
                found.extend(descendants(int(child)))
    except OSError:
        pass
    return found


def rss_kib(pid):
    try:
        for line in open(f"/proc/{pid}/status"):
            if line.startswith("VmRSS:"):
                return int(line.split()[1])
    except OSError:
        pass
    return 0


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Race real Reader API writes against a local offprint server and report status codes and deadlocks.

The in-process test client runs every test on one database connection inside one transaction, so it
can't show what concurrent requests do. This script sends them for real:

  A. 20 parallel Newsboat-shaped single-item edit-tags on two items, alternating read and unread.
  B. 10 pairs of parallel 1,000-id edit-tags, one ascending and one descending.
  C. With a second account, 10 rounds of both accounts quickadding one new URL at once, which must
     leave one feed row with two subscriptions each round.

It talks only to a loopback server and reads credentials from the environment:

  OFFPRINT_URL           server base URL, loopback only (default http://127.0.0.1:8000)
  OFFPRINT_EMAIL         account email
  OFFPRINT_APP_PASSWORD  an app password for that account (`app-password:create`)
  OFFPRINT_EMAIL_2, OFFPRINT_APP_PASSWORD_2   optional second account, for run C
  OFFPRINT_PSQL          optional psql command for the server's database, for the deadlock and
                         rollback counts in pg_stat_database before and after, e.g.
                         "docker exec -i offprint-pg psql -U postgres -d offprint_scratch -At"
"""

import ipaddress
import os
import shlex
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

READ = "user/-/state/com.google/read"
KEPT_UNREAD = "user/-/state/com.google/kept-unread"
STARRED = "user/-/state/com.google/starred"
READING_LIST = "user/-/state/com.google/reading-list"


def main():
    base = os.environ.get("OFFPRINT_URL", "http://127.0.0.1:8000").rstrip("/")
    require_loopback(base)
    alice = Client(base, env("OFFPRINT_EMAIL"), env("OFFPRINT_APP_PASSWORD"))
    before = database_stats()

    ids = alice.item_ids(1_000)
    print(f"reading list: {len(ids)} items")
    if len(ids) < 2:
        sys.exit("the account needs at least two items in its reading list")

    single = [alice.single_edit(ids[n % 2], read=n % 4 < 2) for n in range(20)]
    report("A 20 parallel single-item edit-tags", race(single))

    ascending = "&".join(f"i={id}" for id in ids)
    descending = "&".join(f"i={id}" for id in reversed(ids))
    batches = []
    for _ in range(10):
        batches.append(alice.edit(f"{ascending}&a={STARRED}"))
        batches.append(alice.edit(f"{descending}&r={STARRED}&a={READ}"))
    report(f"B 10 pairs of opposite-order {len(ids)}-id edit-tags", race(batches))

    if os.environ.get("OFFPRINT_EMAIL_2"):
        bob = Client(base, env("OFFPRINT_EMAIL_2"), env("OFFPRINT_APP_PASSWORD_2"))
        rounds = []
        for round in range(10):
            url = f"https://feeds.example.org/race-{int(time.time() * 1000)}-{round}.xml"
            rounds.append(race([alice.quickadd(url), bob.quickadd(url)]))
        results = [result for round in rounds for result in round]
        report("C 10 rounds of two accounts quickadding one URL at once", results)
        shared = sum(len({stream_id(body) for _, body in round}) == 1 for round in rounds)
        print(f"  rounds where both got the same feed: {shared}/10")

    after = database_stats()
    if before and after:
        print(f"pg_stat_database deadlocks {before[0]} -> {after[0]}, rollbacks {before[1]} -> {after[1]}")


class Client:
    def __init__(self, base, email, secret):
        self.base = base
        body = urllib.parse.urlencode({"Email": email, "Passwd": secret}).encode()
        status, text = send(f"{base}/accounts/ClientLogin", body)
        if status != 200:
            sys.exit(f"ClientLogin for {email} answered {status}")
        auth = next(line[5:] for line in text.splitlines() if line.startswith("Auth="))
        self.headers = {"Authorization": f"GoogleLogin auth={auth}"}
        self.token = send(f"{base}/reader/api/0/token", headers=self.headers)[1].strip()

    def item_ids(self, n):
        query = urllib.parse.urlencode({"n": n, "output": "json", "s": READING_LIST})
        _, text = send(f"{self.base}/reader/api/0/stream/items/ids?{query}", headers=self.headers)
        return [int(ref.split('"')[0]) for ref in text.split('"id":"')[1:]]

    def single_edit(self, id, read):
        added, removed = (READ, KEPT_UNREAD) if read else (KEPT_UNREAD, READ)
        return self.post("edit-tag", f"i={id}&a={added}&r={removed}&ac=edit&T={self.token}\n")

    def edit(self, body):
        return self.post("edit-tag", f"T={self.token}&{body}")

    def quickadd(self, url):
        return self.post("subscription/quickadd", f"T={self.token}&quickadd={urllib.parse.quote(url, safe='')}")

    def post(self, path, body):
        url = f"{self.base}/reader/api/0/{path}"
        return lambda: send(url, body.encode(), self.headers)


def stream_id(body):
    return body.split('"streamId":"')[1].split('"')[0] if '"streamId":"' in body else None


def send(url, body=None, headers=None):
    request = urllib.request.Request(url, data=body, headers=headers or {})
    if body is not None:
        request.add_header("Content-Type", "application/x-www-form-urlencoded")
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return response.status, response.read().decode()
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode()


def race(requests):
    """Release every request at once, one connection each, and collect (status, body) in order."""
    barrier = threading.Barrier(len(requests))

    def run(request):
        barrier.wait()
        started = time.monotonic()
        status, body = request()
        return status, body, time.monotonic() - started

    with ThreadPoolExecutor(len(requests)) as pool:
        results = list(pool.map(run, requests))
    race.slowest = max(elapsed for *_, elapsed in results)

    return [(status, body) for status, body, _ in results]


def report(name, results):
    statuses = Counter(status for status, _ in results)
    bodies = Counter(body if len(body) <= 40 else body[:37] + "..." for _, body in results)
    print(f"{name}: statuses {dict(statuses)} bodies {dict(bodies)} slowest {race.slowest * 1000:.0f} ms")


def database_stats():
    command = os.environ.get("OFFPRINT_PSQL")
    if not command:
        return None
    sql = "SELECT deadlocks, xact_rollback FROM pg_stat_database WHERE datname = current_database()"
    output = subprocess.run(shlex.split(command), input=sql, capture_output=True, text=True, check=True)

    return tuple(int(value) for value in output.stdout.strip().split("|"))


def require_loopback(base):
    host = urllib.parse.urlsplit(base).hostname or ""
    try:
        loopback = ipaddress.ip_address(host).is_loopback
    except ValueError:
        loopback = host == "localhost"
    if not loopback:
        sys.exit(f"OFFPRINT_URL must point at a loopback server, not {host!r}")


def env(name):
    value = os.environ.get(name)
    if not value:
        sys.exit(f"set {name}")
    return value


if __name__ == "__main__":
    main()

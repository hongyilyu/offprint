#!/usr/bin/env python3
"""Race real Reader API writes against a local offprint server and report status codes and deadlocks.

The in-process test client runs every test on one database connection inside one transaction, so it
can't show what concurrent requests do. This script sends them for real:

  A. 20 parallel Newsboat-shaped single-item edit-tags on two items, alternating read and unread.
  B. 10 pairs of parallel 1,000-id edit-tags, one ascending and one descending.
  C. With a second account, 10 rounds of both accounts quickadding one new URL at once, which must
     leave one feed row with two subscriptions each round.
  D. With OFFPRINT_REFRESH and OFFPRINT_PSQL, every subscribed feed made due and two `feeds:refresh`
     processes started at once, of which exactly one must skip because the other holds the poller lock.
     The server's own tick also takes that lock, so start the script just after a tick: a tick that
     fires during run D makes both processes skip, which reads as FAIL although the lock worked.
  E. 10 rounds of one account quickadding a feed while unsubscribing from it, and re-filing a feed in
     the folder it's already in while deleting that folder, none of which may answer 500.
  F. Two folders, and four loops at once of 250 rename-tags each, two renaming the first onto the
     second and two the second onto the first. Every rename meets an existing name, so each must answer
     400, never 500, even when two renames' unique-index checks wait on each other and PostgreSQL
     aborts one as a deadlock. One loop each way met that deadlock about once in 8,000 renames; two
     each way meet it dozens of times in 1,000.

It talks only to a loopback server and reads credentials from the environment:

  OFFPRINT_URL           server base URL, loopback only (default http://127.0.0.1:8000)
  OFFPRINT_EMAIL         account email
  OFFPRINT_APP_PASSWORD  an app password for that account (`app-password:create`)
  OFFPRINT_EMAIL_2, OFFPRINT_APP_PASSWORD_2   optional second account, for run C
  OFFPRINT_PSQL          optional psql command for the server's database, for the deadlock and
                         rollback counts in pg_stat_database before and after, e.g.
                         "docker exec -i offprint-pg psql -U postgres -d offprint_scratch -At"
  OFFPRINT_REFRESH       optional command that runs `feeds:refresh` against the same database, for
                         run D, e.g. "target/debug/offprint feeds:refresh"
"""

import ipaddress
import json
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
        shared = sum(same_feed(round) for round in rounds)
        print(f"  rounds where both quickadds succeeded with the same feed: {shared}/10")

    races = []
    for round in range(10):
        url = f"https://feeds.example.org/churn-{int(time.time() * 1000)}-{round}.xml"
        stream = json.loads(alice.quickadd(url)()[1])["streamId"]
        races += race([alice.quickadd(url), alice.unsubscribe(stream)])
        alice.quickadd(url)()
        alice.file(stream, f"Race {round}")()
        races += race([alice.file(stream, f"Race {round}"), alice.disable(f"Race {round}")])
    report("E 10 rounds of quickadd against unsubscribe and re-filing against deleting the folder", races)

    opposite_renames(alice)

    after = database_stats()
    if before and after:
        print(f"pg_stat_database deadlocks {before[0]} -> {after[0]}, rollbacks {before[1]} -> {after[1]}")

    if os.environ.get("OFFPRINT_REFRESH"):
        two_pollers(shlex.split(os.environ["OFFPRINT_REFRESH"]))


def opposite_renames(alice):
    """Run F: rename two folders onto each other from loops running at once, and expect only 400s."""
    stamp = int(time.time() * 1000)
    first, second = f"Rename {stamp} A", f"Rename {stamp} B"
    for folder in (first, second):
        url = f"https://feeds.example.org/{folder.replace(' ', '-').lower()}.xml"
        stream = json.loads(alice.quickadd(url)()[1])["streamId"]
        alice.file(stream, folder)()
    before = database_stats()

    loops = [alice.rename(first, second), alice.rename(second, first)] * 2
    results = race(loops, times=250)

    after = database_stats()
    report("F four loops of 250 rename-tags, two each way", results)
    errors = sum(status >= 500 for status, _, _ in results)
    deadlocks = f", pg_stat_database deadlocks {before[0]} -> {after[0]}" if before and after else ""
    print(f"  answers of 500 or more: {errors} ({'PASS' if errors == 0 else 'FAIL'}){deadlocks}")


def two_pollers(command):
    """Run D: make every subscribed feed due, start two refreshes at once, and expect one to skip."""
    if not os.environ.get("OFFPRINT_PSQL"):
        sys.exit("run D needs OFFPRINT_PSQL to make the subscribed feeds due")
    # next_fetch_at is a UTC timestamp without a zone, whatever the psql session's zone is.
    psql("UPDATE feeds SET next_fetch_at = (now() AT TIME ZONE 'UTC') - interval '1 minute' "
         "WHERE EXISTS (SELECT 1 FROM subscriptions s WHERE s.feed_id = feeds.id)")
    before = database_stats()

    started = time.monotonic()
    processes = [subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                 for _ in range(2)]
    outputs = [process.communicate()[0] for process in processes]
    elapsed = time.monotonic() - started

    after = database_stats()
    skipped = sum(skipped_whole_run(process, output) for process, output in zip(processes, outputs))
    for process, output in zip(processes, outputs):
        lines = output.strip().splitlines()
        print(f"D refresh pid {process.pid}: exit {process.returncode}: {lines[-1] if lines else ''}")
    verdict = "PASS" if skipped == 1 else "FAIL"
    print(f"D two feeds:refresh at once: {skipped} of 2 skipped ({verdict}), {elapsed:.1f} s, "
          f"rollbacks {before[1]} -> {after[1]}")


def skipped_whole_run(process, output):
    """Whether a refresh found the lock taken before polling anything. One that polled a batch and lost
    the lock between batches prints the same warning after its Refreshed line."""
    polled = "Refreshed" in output or "No feeds are due" in output
    return process.returncode == 1 and "Another process is polling" in output and not polled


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
        return [int(ref["id"]) for ref in json.loads(text)["itemRefs"]]

    def single_edit(self, id, read):
        added, removed = (READ, KEPT_UNREAD) if read else (KEPT_UNREAD, READ)
        return self.post("edit-tag", f"i={id}&a={added}&r={removed}&ac=edit&T={self.token}\n")

    def edit(self, body):
        return self.post("edit-tag", f"T={self.token}&{body}")

    def quickadd(self, url):
        return self.post("subscription/quickadd", f"T={self.token}&quickadd={urllib.parse.quote(url, safe='')}")

    def unsubscribe(self, stream):
        return self.post("subscription/edit", f"T={self.token}&s={stream}&ac=unsubscribe")

    def file(self, stream, folder):
        label = urllib.parse.quote(f"user/-/label/{folder}", safe="")
        return self.post("subscription/edit", f"T={self.token}&s={stream}&ac=edit&a={label}")

    def rename(self, folder, dest):
        source, dest = (urllib.parse.quote(f"user/-/label/{name}", safe="") for name in (folder, dest))
        return self.post("rename-tag", f"T={self.token}&s={source}&dest={dest}")

    def disable(self, folder):
        return self.post("disable-tag", f"T={self.token}&s={urllib.parse.quote(f'user/-/label/{folder}', safe='')}")

    def post(self, path, body):
        url = f"{self.base}/reader/api/0/{path}"
        return lambda: send(url, body.encode(), self.headers)


def same_feed(round):
    """Whether every quickadd of the round succeeded with one result and they all name the same feed."""
    streams = set()
    for status, body, _ in round:
        answer = json.loads(body) if status == 200 else {}
        if answer.get("numResults") != 1 or not answer.get("streamId"):
            return False
        streams.add(answer["streamId"])
    return len(streams) == 1


def send(url, body=None, headers=None):
    request = urllib.request.Request(url, data=body, headers=headers or {})
    if body is not None:
        request.add_header("Content-Type", "application/x-www-form-urlencoded")
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return response.status, response.read().decode()
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode()


def race(requests, times=1):
    """Release every request at once, one thread each, and collect (status, body, seconds) in order.
    Each thread sends its request `times` times in a row, one connection each."""
    barrier = threading.Barrier(len(requests))

    def run(request):
        barrier.wait()
        results = []
        for _ in range(times):
            started = time.monotonic()
            status, body = request()
            results.append((status, body, time.monotonic() - started))
        return results

    with ThreadPoolExecutor(len(requests)) as pool:
        return [result for results in pool.map(run, requests) for result in results]


def report(name, results):
    statuses = Counter(status for status, _, _ in results)
    bodies = Counter(body if len(body) <= 40 else body[:37] + "..." for _, body, _ in results)
    slowest = max(elapsed for _, _, elapsed in results)
    print(f"{name}: statuses {dict(statuses)} bodies {dict(bodies)} slowest {slowest * 1000:.0f} ms")


def database_stats():
    if not os.environ.get("OFFPRINT_PSQL"):
        return None
    output = psql("SELECT deadlocks, xact_rollback FROM pg_stat_database WHERE datname = current_database()")

    return tuple(int(value) for value in output.strip().split("|"))


def psql(sql):
    command = shlex.split(os.environ["OFFPRINT_PSQL"])
    return subprocess.run(command, input=sql, capture_output=True, text=True, check=True).stdout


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

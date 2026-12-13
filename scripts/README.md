# Scripts

- `live_concurrency.py` races real Reader API writes against a server on 127.0.0.1 and reports status codes and `pg_stat_database` deadlocks, which the single-connection test suite can't show, and with `OFFPRINT_REFRESH` set it starts two `feeds:refresh` processes at once to show that only one polls. Run it against a scratch database: `OFFPRINT_URL=http://127.0.0.1:8000 OFFPRINT_EMAIL=… OFFPRINT_APP_PASSWORD=… python3 scripts/live_concurrency.py` (its docstring lists every variable).

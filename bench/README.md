# Benchmarks: QueryTap vs a direct connection

`bench/run.sh` runs the same pgbench workloads against PostgreSQL directly and through a QueryTap listener, then writes a table of throughput, latency percentiles, proxy CPU, proxy peak memory and dropped events to `bench/out/results.md`.

The listener comes from `crates/proxy/examples/bench_proxy.rs`. It is the same proxy code the app runs, with a task that drains and counts events instead of writing them to SQLite.

## Run it

```sh
# PostgreSQL with a superuser "bench" (password "bench") and three pgbench databases
for s in 10 100 500; do createdb b$s; pgbench -i -q -s $s b$s; done
bench/run.sh                         # everything, about 25 minutes
GROUPS_="concurrency rate" DUR=5 bench/run.sh   # a subset, shorter runs
```

Settings: `DUR` seconds per case (default 10), `THREADS` pgbench threads, `PGHOST_`, `PGPORT_`, `PROXY_PORT`, `OUT`. Groups: `concurrency`, `rate`, `variants`, `dbsize`, `large`.

Variants: `direct`, `direct-tls` (client to database over TLS), `stmt` (statements only, masking off), `params` (default: parameters, masking rules), `resp` (responses), `resp-all` (responses, mask everything), `tls` (default capture, proxy to database over TLS).

## Results from one run

`bench/results.md` holds every row. Machine: 4 vCPU, 16 GB RAM, PostgreSQL 16.15 (`shared_buffers` 2 GB, `fsync` off), pgbench, QueryTap and PostgreSQL all on the same host over loopback. All three programs compete for the same four cores, so throughput numbers show a worst case. They are not what you get when the database runs on its own machine.

Selected rows, select-only, prepared statements, scale 10:

| clients | direct tps | QueryTap tps | direct p99 | QueryTap p99 |
|---|---|---|---|---|
| 1 | 17,328 | 9,395 | 0.13 ms | 0.27 ms |
| 10 | 88,114 | 39,544 | 0.42 ms | 0.76 ms |
| 50 | 75,002 | 43,634 | 6.38 ms | 2.42 ms |
| 200 | 59,859 | 37,984 | 15.01 ms | 10.30 ms |

At a fixed rate (10 clients, 5,000 select-only statements per second) the average latency goes from 0.28 ms direct to 0.34 ms through QueryTap, p99 from 1.09 ms to 1.26 ms.

What the run shows:

- Added latency is about 0.05 ms per round trip on loopback.
- When the CPU is the limit, QueryTap lowers throughput by 35 to 55 percent in this setup, because the proxy needs about one core for 35,000 statements per second.
- Capture level and masking change throughput by less than 10 percent. Statements-only runs at 35.5k tps and responses with masking everything runs at 32.3k tps.
- TLS from QueryTap to the database costs about 1 percent compared with plain TCP through QueryTap.
- Database size does not change the overhead while the working set is cached (scale 100 and 500 give the same ratios as scale 10).
- Large results: 1,000 rows per query runs at 63 percent of direct throughput, 100,000 rows at 76 percent, 1 MB values at 70 percent, 16 MB values at 79 percent.
- Proxy memory stays between 4 and 14 MB. No events were dropped in any case.
- About 70 percent of the proxy CPU is kernel time (reads, writes and wakeups), so the decoder is not the main cost.

## querytapd and the release gate

The groups `server`, `churn`, `slow` and `soak` run querytapd itself (`target/release/querytapd`): its listener, the capture store on disk and `EVENT_CLIENTS` clients (default 5) on the live event stream, from `crates/server/examples/bench_clients.rs`. Variants:

- `core`: querytapd with no event clients. This is the engine the desktop app runs.
- `server`: querytapd with the event clients.
- `server-slow`: one more client that waits `SLOW_MS` (default 50) after each message.

Dropped events come from querytapd's `/metrics`. The `lagged fast/server` column counts the lagged messages the fast clients read, then the lags querytapd counted for all clients (`querytap_event_lagged_total`). querytapd notices that a client lagged when it next reads for it, which happens only after the slow client has drained the backlog in its socket. So for `server-slow` the script waits up to `LAG_WAIT` seconds (default 30) for that count after the run. `rss growth MB` is the memory added after `WARMUP` seconds of the soak.

```sh
GROUPS_="server churn slow soak" bench/run.sh   # about 20 minutes
bench/gate.py bench/out/results.md              # exits 1 when a target is missed
```

Settings: `REPEAT` (default 3) alternating runs per case in `server` and `slow`, `RATE_DUR` seconds for the fixed rate runs (default 60), `SOAK` seconds (default 600), `WARMUP` seconds (default 60), `API_PORT` (default 7420).

A release with server changes passes these targets, checked by `bench/gate.py` on the medians:

| check | target |
|---|---|
| Throughput at 10 and 50 clients, select-only | querytapd reaches 90% of the desktop engine's tps |
| Latency at 5,000 statements per second | p99 within 1 ms of a direct connection |
| Lost captures at 5,000 statements per second for 60 seconds | none dropped |
| Soak, 10 minutes at 2,000 statements per second | under 50 MB memory growth after warm-up, none dropped |
| One slow event client | costs under 5% tps, gets a lagged message, the other clients don't |
| Connection churn | new connections per second reach 70% of direct |

To gate a release, run **Actions > Benchmark gate > Run workflow** on main. It runs these groups on a fresh runner with PostgreSQL 17 as a service, `REPEAT=5` by default, writes the gate table to the job summary and fails when a target is missed. Pick a larger runner label when the organization has one, for steadier numbers.

## QueryTap against a direct connection

The `compare` group runs a direct baseline next to the desktop engine and querytapd, on the same machine, in alternating rounds:

- Workloads: select-only (`-S -M prepared`) and TPC-B like (`-M prepared`), scale 10.
- Clients: 10 and 50.
- Variants: `direct`, `direct-tls`, `core`, `core-tls`, `core-plain`, `server`, `server-tls`, `server-plain`. The `-tls` variants connect QueryTap to the database over TLS and are compared with `direct-tls`. The `-plain` variants run a querytapd built with the `bench-plain-store` feature, the same code with the capture store not encrypted, so the cost of encryption at rest shows on its own. Every other variant uses the encrypted store, as shipped.

### Repeat it

```sh
# PostgreSQL with ssl on, a superuser "bench" (password "bench") and a scale 10 database
createdb b10 && pgbench -i -q -s 10 b10
GROUPS_=compare REPEAT=5 bench/run.sh                   # about 40 minutes
bench/compare.py summary bench/out/results.md --json run.json --runner "my laptop"
```

`summary` prints the medians as a table: throughput, its share of the direct baseline, p50, p99, the p99 added over direct and dropped captures. The JSON holds the same medians and every raw value. The script builds both querytapd binaries when they are missing.

To get numbers from a GitHub runner, run **Actions > Benchmark against direct > Run workflow**. It uses the runner's own PostgreSQL with ssl on, `REPEAT=5`, writes the table to the job summary and uploads `results.md` and `compare.json` as an artifact.

### When numbers get published

Numbers go to `bench/results.md` and the website only after three runs on different days, on the same runner label, agree within 5 percent on throughput and p99 for every case:

```sh
bench/compare.py agree day1.json day2.json day3.json --within 5   # exits 1 and lists the cases that differ
```

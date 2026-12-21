---
title: CI mode
description: Run QueryTap without the desktop app and fail a CI job when detection rules fire.
---

_Added in 0.3.0. Top query groups, the Markdown report, the per-shape baseline and replay were added in 0.6.0._

`querytap-cli` runs QueryTap headless. It starts a listener, runs your test command against it, applies the [detection rules](/docs/detection-rules/) to the captured queries, and exits with a non-zero code when a rule fires. It needs no window and no desktop session.

It can also [replay](#replay) a query log against a database, to check a migration with real queries.

Download `querytap-cli` for your platform from the [releases page](https://github.com/86-88-Solutions/QueryTap/releases), or build it with `cargo build --release -p querytap-cli`.

## Run it

```sh
querytap-cli ci --upstream localhost:5432 -- npm test
```

QueryTap listens on a free local port, starts the command after `--`, and passes the proxy address in these environment variables:

| Variable | Value |
| --- | --- |
| `QUERYTAP_ADDR` | `127.0.0.1:49152`, the proxy address. |
| `QUERYTAP_HOST` | `127.0.0.1` |
| `QUERYTAP_PORT` | `49152` |

Point your tests at that host and port instead of the database. For example, set `DATABASE_URL=postgres://user:pass@$QUERYTAP_HOST:$QUERYTAP_PORT/app` in the test command. When the command ends, QueryTap stops the listener and prints the report. The command's own output goes to stderr, so stdout only holds the report.

## Options

| Option | Meaning |
| --- | --- |
| `--config <file>` | Settings file. Default: `querytap.toml` in the working directory, if it exists. See [Settings file](#settings-file). |
| `--upstream <host:port>` | The real database. Required here or in the settings file. |
| `--engine postgres\|mysql` | The database protocol. Use `mysql` for MySQL and MariaDB. Default `postgres`. |
| `--listen <addr>` | Address to listen on. Default `127.0.0.1:0`, a free port. |
| `--fail-on <rules>` | Comma-separated rules that fail the run. Default: all rules. Other findings are still reported. |
| `--ignore <rules>` | Comma-separated rules to leave out of the report. |
| `--format text\|json\|markdown` | Report format. Default `text`. See [Markdown report](#markdown-report). |
| `--output <file>` | Write the report to a file instead of stdout. |
| `--query-log <file>` | Write every captured query to a file. See [Query log](#query-log). |
| `--query-log-format json\|csv\|markdown` | Format of the query log. Default: from the file extension, else `json`. |
| `--encrypt` | Write the report and query log files as password protected ZIPs. See [Encrypted output](#encrypted-output). |
| `--baseline <file>` | Compare the run with a baseline file. See [Baseline compare](#baseline-compare). |
| `--write-baseline <file>` | Write queries and time per test to a baseline file. |
| `--max-query-growth <percent>` | Percent more queries that fails a test. Default `20`. |
| `--max-time-growth <percent>` | Percent more time that fails a test. Default `50`. |
| `--min-time-ms <ms>` | Time growth under this never fails a test. Default `50`. |
| `--min-shape-calls <n>` | A query shape with fewer extra calls than this never fails on call growth. Default `2`. |
| `--top-groups <n>` | How many query groups the report lists, by total time. `0` leaves them out. Default `10`. |
| `--tls off\|no-verify\|verify` | How to connect to the database. Default `off`. See [Upstream TLS](/docs/upstream-tls/). |
| `--tls-ca <file>` | PEM file with extra trusted CA certificates. |

Rule names are `slow_query`, `n_plus_one`, `select_star`, `long_transaction`, `unbounded_result`, `unknown_traffic`, `write_without_where`, `leading_wildcard_like`, `limit_without_order`, `deep_offset`, `large_in_list`, `order_by_random`, `cartesian_join`, `not_in_subquery`, `inlined_literals`, `repeated_query`, `repeated_prepare`, `repeated_count`, `idle_in_transaction`, `chatty_transaction`, `connection_churn`, `too_many_connections`, `error_spike` and `lock_conflict`.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The test command passed and no failing rule fired. |
| 1 | A failing rule fired, a test grew past the [baseline](#baseline-compare) limits, or the test command failed. |
| 2 | QueryTap could not run, for example a bad option or an unreachable listen address. |

The report always holds the test command's own exit code, so a failing test is never hidden behind a rule finding.

## Settings file

Commit a `querytap.toml` to your repo and the CI step shrinks to `querytap-cli ci`. Every option has a key with the same name in camelCase. Flags override the file. Unknown keys are an error, so a typo does not go unnoticed. Relative paths resolve from the working directory.

```toml
upstream = "localhost:5432"
command = ["npm", "test"]
failOn = ["n_plus_one", "select_star"]
queryLog = "querytap-queries.json"

[rules]
slowQueryMs = 500
selectStar = false

[tuning]
muted = ["select * from audit_log"]

[[tuning.exclusions]]
rule = "select_star"
table = "users"
```

| Key | Same as |
| --- | --- |
| `upstream`, `engine`, `listen`, `failOn`, `ignore`, `format`, `output`, `topGroups` | The option of the same name. |
| `tls`, `tlsCa` | `--tls`, `--tls-ca` |
| `queryLog`, `queryLogFormat` | `--query-log`, `--query-log-format` |
| `[baseline]` | Limits for `--baseline`: `maxQueryGrowth`, `maxTimeGrowth`, `minTimeMs` and `minShapeCalls`. |
| `command` | The test command, as a list. Used when nothing follows `--`. |
| `[rules]`, `[tuning]` | The rule settings and tuning from the app. Anything you leave out keeps its default. |

`tuning.listeners` is not used, since CI mode has one listener.

## Query log

`--query-log queries.json` writes every captured query with its duration, row count, bound parameters, error and issues. The format follows the extension (`.json`, `.csv`, `.md`) and matches the export in the app. Values masked by the capture settings stay masked. Upload the file as a build artifact to look at the queries a failing run made.

### Encrypted output

_Added in 0.7.0._

`--encrypt` writes each file as an AES-256 ZIP (WinZip AES), with `.zip` added to the name, such as `queries.json.zip`. The password comes from the `QUERYTAP_EXPORT_PASSWORD` environment variable and needs at least 12 characters, so it stays out of the command line and CI logs. `--encrypt` needs a file to write: `--output` or `--query-log` for `ci`, `--output` for `replay`. The report on stdout is never encrypted.

```sh
export QUERYTAP_EXPORT_PASSWORD="$EXPORT_PASSWORD"
./querytap-cli ci --upstream localhost:5432 --query-log queries.json --encrypt -- npm test
```

Open the file as you would a [password protected export](/docs/query-log/#protect-an-export-with-a-password) from the app. Replay can't read an encrypted query log, so unzip it first.

## The report

The text report lists each issue group with its rule, how many times it happened, an example query and a hint for the fix. Then it lists the query groups that took the most total time, with their calls, mean and p95, so you can see which statements your tests spend their database time on.

```text
QueryTap: 42 queries captured, test command exit code 0
1 issue groups found:

[FAIL] select_star x3
  Selects every column with no LIMIT or FETCH.
  Query: select * from users where id = 1
  Fix: List only the columns the code uses.

Top 3 query groups by total time:

59.7 ms total, 6 calls, mean 9.95 ms, p95 11.85 ms
  select id, status, total from orders where customer_id = ? order by created_at desc limit ?

16.9 ms total, 1 calls, mean 16.93 ms, p95 16.93 ms
  select status, count(*) from orders group by status

12.1 ms total, 20 calls, mean 0.61 ms, p95 0.72 ms
  select id, name from customers where id = ?
```

With `--format json` the report has this shape. `schemaVersion` changes only when a field is removed or renamed.

```json
{
  "schemaVersion": 1,
  "queries": 42,
  "droppedEvents": 0,
  "testExitCode": 0,
  "findings": [
    {
      "rule": "select_star",
      "fingerprint": "select * from users where id = ?",
      "count": 3,
      "example": "select * from users where id = 1",
      "detail": "Selects every column with no LIMIT or FETCH.",
      "hint": "List only the columns the code uses.",
      "fails": true
    }
  ],
  "groups": [
    {
      "fingerprint": "select id, name from customers where id = ?",
      "calls": 20,
      "totalMs": 12.1,
      "meanMs": 0.61,
      "p95Ms": 0.72,
      "example": "select id, name from customers where id = 1"
    }
  ]
}
```

`droppedEvents` counts events QueryTap lost because the collector fell behind. When it is above 0, the findings can be incomplete. `testExitCode` is `null` when a signal stopped the command. `groups` lists the top query groups by total time.

### Markdown report

`--format markdown` writes the report as GitHub flavored Markdown, with tables for the issues, the top query groups and the baseline compare. Append it to the job summary, or post it as a pull request comment:

```yaml
- name: Test with QueryTap
  run: |
    ./querytap-cli ci --upstream localhost:5432 --format markdown --output querytap.md -- npm test
- name: Job summary
  if: always()
  run: cat querytap.md >> "$GITHUB_STEP_SUMMARY"
```

```md
## Top query groups

| Query | Calls | Total | Mean | p95 |
|---|---|---|---|---|
| `select id, status, total from orders where customer_id = ? order by created_at desc limit ?` | 6 | 56.3 ms | 9.38 ms | 9.79 ms |
| `select id, name from customers where id = ?` | 40 | 23.9 ms | 0.60 ms | 0.69 ms |
```

## Baseline compare

A baseline catches a test that quietly starts running more queries, or running them slower, than it did on your main branch. QueryTap saves the query count and total query time per test to a JSON file. A later run compares itself with that file.

Queries are grouped per test by a `test` key in a SQL comment, in the [sqlcommenter](https://google.github.io/sqlcommenter/) style: `select * from carts /*test='cart totals'*/`. Add it from your test helper or your ORM's query comment hook. Queries without the key are grouped under `(untagged)`.

```sh
# On main: save the baseline
querytap-cli ci --upstream localhost:5432 --write-baseline baseline.json -- npm test

# On a pull request: compare with it
querytap-cli ci --upstream localhost:5432 --baseline baseline.json -- npm test
```

The baseline has a `version`, one entry per test and one entry per query shape, with sorted keys so it diffs cleanly:

```json
{
  "version": 1,
  "tests": {
    "cart totals": { "queries": 3, "total_ms": 0.7 },
    "report export": { "queries": 1, "total_ms": 50.7 }
  },
  "shapes": {
    "select id, name from customers where id = ?": { "queries": 20, "total_ms": 12.1 },
    "select status, count(*) from orders group by status": { "queries": 1, "total_ms": 16.9 }
  }
}
```

Query shapes count every query, tagged or not, so the shape compare works without a `test` comment. Baselines written before 0.6.0 have no `shapes` and skip the shape compare.

A test or a query shape fails when either of these is true:

- It uses more than `maxQueryGrowth` percent more queries. Default 20. A query shape also needs at least `minShapeCalls` more calls (default 2), so a shape that goes from 1 call to 2 does not fail.
- Its time grows by more than `maxTimeGrowth` percent (default 50) and by at least `minTimeMs` milliseconds (default 50). The floor keeps timing noise on fast tests from failing the build.

Tests and query shapes that are new since the baseline are listed and never fail. A baseline file that does not exist is a warning on stderr, and the run goes on without a compare, so the first pull request after you add the step still passes. A file that cannot be read, or has an unknown `version`, exits with code 2. `--write-baseline` writes nothing when the test command failed.

Set the limits in the settings file, or with the flags of the same name. Flags override the file.

```toml
[baseline]
maxQueryGrowth = 10
maxTimeGrowth = 100
minTimeMs = 25
minShapeCalls = 5
```

The report lists each test and query shape that grew with the old and new numbers. Growth that stays inside the limits shows as `note`, growth past a limit as `FAIL`.

```text
QueryTap: 7 queries captured, test command exit code 0
No issues found.

Baseline: 2 tests grew, 2 past a limit (limits: queries +20%, time +50% and 50 ms)

[FAIL] cart totals
  Queries: 3 -> 4 (+33.3%)
  Time: 0.7 ms -> 0.9 ms (+28.6%)

[FAIL] report export
  Queries: 1 -> 1 (+0.0%)
  Time: 50.7 ms -> 301.9 ms (+495.5%)

New since the baseline, not compared: refund flow

Query shapes: 2 grew, 1 past a limit (calls also need +2 or more)

[FAIL] select id, name from customers where id = ?
  Calls: 20 -> 40 (+100.0%)
  Time: 12.1 ms -> 21.3 ms (+76.0%)

[note] select status, count(*) from orders group by status
  Calls: 1 -> 1 (+0.0%)
  Time: 16.9 ms -> 18.6 ms (+10.1%)
```

With `--format json` the report gets a `baseline` object with `file`, `missing`, `limits`, `changes` (`test`, `oldQueries`, `newQueries`, `queryGrowthPercent`, `oldMs`, `newMs`, `timeGrowthPercent`, `fails`) `newTests`, `shapes` (the same fields as `changes`, with `fingerprint` instead of `test`) and `newShapes`, the number of shapes not in the baseline. A growth percent is `null` when the baseline value was 0.

### Baseline in GitHub Actions

Save the baseline as an artifact on `main`, and download the latest one on pull requests.

```yaml
name: tests
on:
  push:
    branches: [main]
  pull_request:

jobs:
  test:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      actions: read
    services:
      postgres:
        image: postgres:17
        env:
          POSTGRES_PASSWORD: postgres
        ports: ["5432:5432"]
        options: >-
          --health-cmd pg_isready --health-interval 5s --health-retries 10
    steps:
      - uses: actions/checkout@v7
      - name: Download QueryTap
        run: |
          gh release download --repo 86-88-Solutions/QueryTap --pattern 'querytap-cli-*-x86_64-unknown-linux-gnu.tar.gz'
          tar -xzf querytap-cli-*.tar.gz
        env:
          GH_TOKEN: ${{ github.token }}
      - name: Get the baseline from main
        if: github.event_name == 'pull_request'
        run: |
          run_id=$(gh run list --workflow tests --branch main --status success --limit 1 --json databaseId --jq '.[0].databaseId')
          if [ -n "$run_id" ]; then gh run download "$run_id" --name querytap-baseline || true; fi
        env:
          GH_TOKEN: ${{ github.token }}
      - name: Test with QueryTap
        run: |
          if [ "${{ github.event_name }}" = "push" ]; then
            flags="--write-baseline baseline.json"
          else
            flags="--baseline baseline.json"
          fi
          ./querytap-cli ci --upstream localhost:5432 $flags -- \
            sh -c 'DATABASE_URL=postgres://postgres:postgres@$QUERYTAP_HOST:$QUERYTAP_PORT/postgres npm test'
      - uses: actions/upload-artifact@v7
        if: github.event_name == 'push'
        with:
          name: querytap-baseline
          path: baseline.json
```

If no run on `main` has saved a baseline yet, the download step finds nothing and the compare is skipped with a warning.

## GitHub Actions

```yaml
jobs:
  test:
    runs-on: ubuntu-latest
    services:
      postgres:
        image: postgres:17
        env:
          POSTGRES_PASSWORD: postgres
        ports: ["5432:5432"]
        options: >-
          --health-cmd pg_isready --health-interval 5s --health-retries 10
    steps:
      - uses: actions/checkout@v7
      - name: Download QueryTap
        run: |
          gh release download --repo 86-88-Solutions/QueryTap --pattern 'querytap-cli-*-x86_64-unknown-linux-gnu.tar.gz'
          tar -xzf querytap-cli-*.tar.gz
        env:
          GH_TOKEN: ${{ github.token }}
      - name: Test with QueryTap
        run: |
          ./querytap-cli ci --upstream localhost:5432 --format json --output querytap.json \
            --query-log queries.json -- \
            sh -c 'DATABASE_URL=postgres://postgres:postgres@$QUERYTAP_HOST:$QUERYTAP_PORT/postgres npm test'
      - uses: actions/upload-artifact@v7
        if: always()
        with:
          name: querytap-report
          path: |
            querytap.json
            queries.json
```

## Replay

_Added in 0.6.0._

`querytap-cli replay` sends the queries from a query log export to a database again and compares the time per call of each query shape. Use it to check a migration or a new index with the queries your app or your tests really run. It follows the same rules as [replay in the app](/docs/replay/).

```sh
querytap-cli replay queries.json --target postgres://app@localhost:5432/shop
```

The input is a JSON export, from **Export** in the [query log](/docs/query-log/#export-the-log) or from `ci --query-log queries.json`. CSV and Markdown exports don't work as input.

```text
QueryTap replay: 40 of 41 statements sent, 1 skipped, 447 ms. Compared with the capture.
Reads only. Pass --disposable to send writes too.
  skipped 1: writes (target not disposable)

Shapes (ms per call, before -> after):
        30 calls      10.52 ->     10.03     -5%  select id, amount, issued_at from invoices where account_id = ? order by issued_at desc limit ?
        10 calls      12.48 ->     13.83    +11%  select status, sum(amount) from invoices where issued_at > now() - ? * interval ? group by status

Result: passed.
```

| Option | Meaning |
| --- | --- |
| `--target <url>` | The database to send the queries to: `postgres://user@host:port/database` or `mysql://user@host:port/database`. Required. |
| `--disposable` | Send statements that write too. Only use it on a database you can throw away. |
| `--pace fast\|original` | `fast` sends each connection's statements back to back. `original` keeps the captured gaps. Default `fast`. |
| `--compare <file>` | An earlier replay report, written with `--format json`, to compare with instead of the captured times. |
| `--max-slowdown <percent>` | Fail when a shape gets this many percent slower per call. Without it, time never fails the run. |
| `--min-time-ms <ms>` | A shape that gets slower by less than this per call never fails. Default `1`. |
| `--fail-on-errors` | Fail when a shape returns errors it did not return before. |
| `--format text\|json\|markdown` | Report format. Default `text`. |
| `--output <file>` | Write the report to a file instead of stdout. |
| `--encrypt` | Write the report file as a password protected ZIP. See [Encrypted output](#encrypted-output). |
| `--tls`, `--tls-ca` | How to connect to the database, as for `ci`. |

The password comes from the URL or from the `QUERYTAP_TARGET_PASSWORD` environment variable. Prefer the variable, so the password stays out of your shell history and CI logs.

Reads only, unless you pass `--disposable`: statements that could write are skipped and each session is read only. Statements with masked values, placeholders without captured parameters, and `COPY` or `LOAD DATA LOCAL` are skipped too. The report counts the skips per reason.

Exit codes: 0 when the run passed, 1 when a shape got slower than `--max-slowdown` or, with `--fail-on-errors`, returned new errors, and 2 when the replay could not run.

### Before and after a migration

Captured times include the network between your app and the database, and the load at the time. For a fair compare, replay twice against the same database: once before the migration and once after it, then compare the two reports.

```sh
export QUERYTAP_TARGET_PASSWORD=…
querytap-cli replay queries.json --target postgres://app@db:5432/shop --format json --output before.json
# run the migration
querytap-cli replay queries.json --target postgres://app@db:5432/shop --compare before.json --max-slowdown 50
```

```text
QueryTap replay: 40 of 41 statements sent, 1 skipped, 138 ms. Compared with before.json.
Reads only. Pass --disposable to send writes too.
  skipped 1: writes (target not disposable)

Shapes (ms per call, before -> after):
        30 calls       9.50 ->      0.17    -98%  select id, amount, issued_at from invoices where account_id = ? order by issued_at desc limit ?
        10 calls      11.60 ->     12.53     +8%  select status, sum(amount) from invoices where issued_at > now() - ? * interval ? group by status

Result: passed.
```

### Replay in GitHub Actions

Capture the queries your tests run with `ci --query-log`, run the migration, then replay them before and after:

```yaml
- name: Test with QueryTap
  run: |
    ./querytap-cli ci --upstream localhost:5432 --query-log queries.json -- \
      sh -c 'DATABASE_URL=postgres://postgres:postgres@$QUERYTAP_HOST:$QUERYTAP_PORT/postgres npm test'
- name: Replay before the migration
  run: ./querytap-cli replay queries.json --target postgres://postgres@localhost:5432/postgres --format json --output before.json
  env:
    QUERYTAP_TARGET_PASSWORD: postgres
- name: Run the migration
  run: npm run migrate
- name: Replay after the migration
  run: |
    ./querytap-cli replay queries.json --target postgres://postgres@localhost:5432/postgres \
      --compare before.json --max-slowdown 50 --format markdown --output replay.md
  env:
    QUERYTAP_TARGET_PASSWORD: postgres
- name: Job summary
  if: always()
  run: cat replay.md >> "$GITHUB_STEP_SUMMARY"
```

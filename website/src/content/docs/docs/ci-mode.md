---
title: CI mode
description: Run QueryTap without the desktop app and fail a CI job when detection rules fire.
---

_Added in 0.3.0._

`querytap-cli` runs QueryTap headless. It starts a listener, runs your test command against it, applies the [detection rules](/docs/detection-rules/) to the captured queries, and exits with a non-zero code when a rule fires. It needs no window and no desktop session.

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
| `--format text\|json` | Report format. Default `text`. |
| `--output <file>` | Write the report to a file instead of stdout. |
| `--query-log <file>` | Write every captured query to a file. See [Query log](#query-log). |
| `--query-log-format json\|csv\|markdown` | Format of the query log. Default: from the file extension, else `json`. |
| `--baseline <file>` | Compare the run with a baseline file. See [Baseline compare](#baseline-compare). |
| `--write-baseline <file>` | Write queries and time per test to a baseline file. |
| `--max-query-growth <percent>` | Percent more queries that fails a test. Default `20`. |
| `--max-time-growth <percent>` | Percent more time that fails a test. Default `50`. |
| `--min-time-ms <ms>` | Time growth under this never fails a test. Default `50`. |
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
| `upstream`, `engine`, `listen`, `failOn`, `ignore`, `format`, `output` | The option of the same name. |
| `tls`, `tlsCa` | `--tls`, `--tls-ca` |
| `queryLog`, `queryLogFormat` | `--query-log`, `--query-log-format` |
| `[baseline]` | Limits for `--baseline`: `maxQueryGrowth`, `maxTimeGrowth` and `minTimeMs`. |
| `command` | The test command, as a list. Used when nothing follows `--`. |
| `[rules]`, `[tuning]` | The rule settings and tuning from the app. Anything you leave out keeps its default. |

`tuning.listeners` is not used, since CI mode has one listener.

## Query log

`--query-log queries.json` writes every captured query with its duration, row count, bound parameters, error and issues. The format follows the extension (`.json`, `.csv`, `.md`) and matches the export in the app. Values masked by the capture settings stay masked. Upload the file as a build artifact to look at the queries a failing run made.

## The report

The text report lists each issue group with its rule, how many times it happened, an example query and a hint for the fix.

```text
QueryTap: 42 queries captured, test command exit code 0
1 issue groups found:

[FAIL] select_star x3
  Selects every column with no LIMIT or FETCH.
  Query: select * from users where id = 1
  Fix: List only the columns the code uses.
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
  ]
}
```

`droppedEvents` counts events QueryTap lost because the collector fell behind. When it is above 0, the findings can be incomplete. `testExitCode` is `null` when a signal stopped the command.

## Baseline compare

A baseline catches a test that quietly starts running more queries, or running them slower, than it did on your main branch. QueryTap saves the query count and total query time per test to a JSON file. A later run compares itself with that file.

Queries are grouped per test by a `test` key in a SQL comment, in the [sqlcommenter](https://google.github.io/sqlcommenter/) style: `select * from carts /*test='cart totals'*/`. Add it from your test helper or your ORM's query comment hook. Queries without the key are grouped under `(untagged)`.

```sh
# On main: save the baseline
querytap-cli ci --upstream localhost:5432 --write-baseline baseline.json -- npm test

# On a pull request: compare with it
querytap-cli ci --upstream localhost:5432 --baseline baseline.json -- npm test
```

The baseline has a `version` and one entry per test, with sorted keys so it diffs cleanly:

```json
{
  "version": 1,
  "tests": {
    "cart totals": { "queries": 3, "total_ms": 0.7 },
    "report export": { "queries": 1, "total_ms": 50.7 }
  }
}
```

A test fails when either of these is true:

- It uses more than `maxQueryGrowth` percent more queries. Default 20.
- Its time grows by more than `maxTimeGrowth` percent (default 50) and by at least `minTimeMs` milliseconds (default 50). The floor keeps timing noise on fast tests from failing the build.

Tests that are new since the baseline are listed and never fail. A baseline file that does not exist is a warning on stderr, and the run goes on without a compare, so the first pull request after you add the step still passes. A file that cannot be read, or has an unknown `version`, exits with code 2. `--write-baseline` writes nothing when the test command failed.

Set the limits in the settings file, or with the flags of the same name. Flags override the file.

```toml
[baseline]
maxQueryGrowth = 10
maxTimeGrowth = 100
minTimeMs = 25
```

The report lists each test that grew with the old and new numbers. Growth that stays inside the limits shows as `note`, growth past a limit as `FAIL`.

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
```

With `--format json` the report gets a `baseline` object with `file`, `missing`, `limits`, `changes` (`test`, `oldQueries`, `newQueries`, `queryGrowthPercent`, `oldMs`, `newMs`, `timeGrowthPercent`, `fails`) and `newTests`. A growth percent is `null` when the baseline value was 0.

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

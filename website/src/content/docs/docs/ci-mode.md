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
| `--listen <addr>` | Address to listen on. Default `127.0.0.1:0`, a free port. |
| `--fail-on <rules>` | Comma-separated rules that fail the run. Default: all rules. Other findings are still reported. |
| `--ignore <rules>` | Comma-separated rules to leave out of the report. |
| `--format text\|json` | Report format. Default `text`. |
| `--output <file>` | Write the report to a file instead of stdout. |
| `--query-log <file>` | Write every captured query to a file. See [Query log](#query-log). |
| `--query-log-format json\|csv\|markdown` | Format of the query log. Default: from the file extension, else `json`. |
| `--tls off\|no-verify\|verify` | How to connect to the database. Default `off`. See [Upstream TLS](/docs/upstream-tls/). |
| `--tls-ca <file>` | PEM file with extra trusted CA certificates. |

Rule names are `slow_query`, `n_plus_one`, `select_star`, `long_transaction`, `unbounded_result`, `unknown_traffic`, `write_without_where`, `leading_wildcard_like`, `limit_without_order`, `deep_offset`, `large_in_list`, `order_by_random`, `cartesian_join`, `not_in_subquery`, `inlined_literals`, `repeated_query`, `repeated_prepare`, `repeated_count`, `idle_in_transaction`, `chatty_transaction`, `connection_churn`, `too_many_connections`, `error_spike` and `lock_conflict`.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The test command passed and no failing rule fired. |
| 1 | A failing rule fired, or the test command failed. |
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
| `upstream`, `listen`, `failOn`, `ignore`, `format`, `output` | The option of the same name. |
| `tls`, `tlsCa` | `--tls`, `--tls-ca` |
| `queryLog`, `queryLogFormat` | `--query-log`, `--query-log-format` |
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

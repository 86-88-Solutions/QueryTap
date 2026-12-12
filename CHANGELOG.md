# Changelog

All notable changes to QueryTap are listed here. Each release lists its feature and bug fix highlights, with links to the docs at [querytap.app](https://querytap.app/docs/).

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and QueryTap uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

<!--
How to add an entry

Feature and fix pull requests don't edit this file, so they don't conflict. A maintainer adds the
entries under "Unreleased" when preparing a release, in the right group:
Added, Changed, Deprecated, Removed, Fixed or Security.

Write for users, not for reviewers. Say what they can now do or what no longer breaks,
and link to the docs page for the feature. Link the pull request at the end.

  - Group similar queries in the query log so you can spot costly patterns. See [Query groups](https://querytap.app/docs/query-groups/). (#123)

If there is no "Unreleased" section, add one above the latest release.
At release time, rename "Unreleased" to the version and date, for example
"## [0.2.0] - 2027-01-15". Don't leave an empty "Unreleased" section behind.
The release workflow uses that section as the GitHub release notes.
-->

## [0.3.0] - 2026-12-12

This release adds a headless CI mode, N+1 burst detection, 17 more detection rules, Explain with auto-EXPLAIN, index suggestions and plan history, query log export, and Ask AI. See [CI mode](https://querytap.app/docs/ci-mode/) and [Explain a query](https://querytap.app/docs/explain/) to start.

### Added

- CI mode: run `querytap-cli` in your pipeline to capture a test run's database traffic and fail the job when detection rules fire, with a text or JSON report. See [CI mode](https://querytap.app/docs/ci-mode/). (#62)
- CI mode reads its settings from a `querytap.toml` you commit to your repo, and `--query-log` writes every captured query to a JSON, CSV or Markdown file. See [CI mode](https://querytap.app/docs/ci-mode/#settings-file). (#67)
- Compare a CI run with a baseline saved from main. `querytap-cli ci` fails when a test makes more queries or takes longer than before, with limits you set. See [Baseline compare](https://querytap.app/docs/ci-mode/#baseline-compare). (#87)
- N+1 detection reports one issue per burst with the repeat count, total time and links to the first and last query. See [N+1 bursts](https://querytap.app/docs/detection-rules/#n1-bursts). (#64)
- Detection rules for deep `OFFSET`, huge `IN` lists and too many bind parameters, `ORDER BY random()`, joins without a condition, `NOT IN` with a subquery, literals instead of parameters, repeated identical queries, statements prepared again and again, and repeated `COUNT(*)`. See [Detection rules](https://querytap.app/docs/detection-rules/#query-shape-and-repetition-rules). (#79)
- Detection rules for idle in transaction, chatty transactions, connection churn, too many connections, error spikes, and deadlocks or lock conflicts. See [Detection rules](https://querytap.app/docs/detection-rules/#transaction-connection-and-error-rules). (#78)
- Explain a query: edit any logged query and run `EXPLAIN` or `EXPLAIN ANALYZE` on the listener's database, with the plan shown as a tree. `ANALYZE` always rolls back, and statements that write ask first. See [Explain a query](https://querytap.app/docs/explain/). (#70)
- Auto-EXPLAIN runs `EXPLAIN` on slow queries for listeners you opt in, keeps the plan with the query and flags full scans of big tables and bad row estimates. See [Auto-EXPLAIN](https://querytap.app/docs/explain/#auto-explain). (#80)
- The full scan issue from auto-EXPLAIN suggests a `CREATE INDEX` statement when the scan filters on plain columns. QueryTap only shows it and never creates the index. See [Index suggestions](https://querytap.app/docs/explain/#index-suggestions). (#89)
- Auto-EXPLAIN keeps up to 20 plans per query shape. When a new plan is worse than the last one, QueryTap raises a Plan got worse issue, and the query detail lists past plans and shows two of them side by side. See [Plan history](https://querytap.app/docs/explain/#plan-history). (#92)
- When a query waits on a lock for longer than the slow threshold, QueryTap shows which session blocked it: the waiting and blocking queries, the lock mode, the table and how long it waited. This uses the same opt-in login as auto-EXPLAIN. See [Blocked by another session](https://querytap.app/docs/explain/#blocked-by-another-session). (#93)
- Query groups shows every query shape with call count, total time, mean, p95, rows, errors and last seen. Filter by listener and time range, and jump to the matching queries or to Explain. See [Query groups](https://querytap.app/docs/query-groups/). (#73)
- Request context from SQL comments: QueryTap reads `key='value'` tags that apps append to SQL as comments, shows them in the query details and lets you filter the query log by tag. See [Query log](https://querytap.app/docs/query-log/#request-context-from-sql-comments). (#74)
- Export the query log as JSON, CSV or Markdown, for the whole filtered view or one query, with masked values staying masked. Copy a query with its parameters written in so it runs in a SQL console. See [Export the log](https://querytap.app/docs/query-log/#export-the-log). (#63)
- Ask AI explains a query, a plan or an issue with a language model of your choice (Anthropic, an OpenAI-compatible host or a local runner) and suggests a fix. API keys stay in the OS keychain, and only masked values leave the app. See [Ask AI](https://querytap.app/docs/ask-ai/). (#88)
- Listeners can use your own CA or your own server certificate for client TLS, next to QueryTap's local CA. QueryTap checks the files when you save the listener. See [Use your own CA or certificate](https://querytap.app/docs/tls/#use-your-own-ca-or-certificate). (#69)

### Changed

- The N+1 rule's default window is now 500 ms. See [Detection rules](https://querytap.app/docs/detection-rules/). (#64)

## [0.2.0] - 2026-12-11

This release adds TLS in both directions, more detection rules with tuning, and control over what QueryTap captures and masks. See [Upstream TLS](https://querytap.app/docs/upstream-tls/) for the first and [Client TLS](https://querytap.app/docs/tls/) for the second.

### Added

- Connect to PostgreSQL servers over TLS, such as Amazon RDS, Supabase and Neon, which refuse plain connections. Each listener has a TLS mode (verify, no verify or off), an optional CA bundle and an optional client certificate for mutual TLS. New listeners verify the server certificate by default; existing listeners keep their plain connection. SCRAM-SHA-256 logins keep working. See [Upstream TLS](https://querytap.app/docs/upstream-tls/). (#50)
- Accept TLS from your apps. Turn on Client TLS per listener, trust QueryTap's local CA, and connect with `sslmode=require` or `verify-full`, including direct TLS from libpq 17. Manage the CA under Settings > TLS and local CA. See [Client TLS and the local CA](https://querytap.app/docs/tls/). (#53)
- Three more detection rules flag risky query shapes: `UPDATE` or `DELETE` without `WHERE`, `LIKE` with a leading wildcard, and `LIMIT` without `ORDER BY`. Turn each on or off in Settings. See [Detection rules](https://querytap.app/docs/detection-rules/). (#48)
- Detection rules for long open transactions, idle connections inside a transaction, unbounded `SELECT` results and traffic QueryTap cannot decode or only forwards, with limits you can edit in Settings. See [Detection rules](https://querytap.app/docs/detection-rules/). (#49)
- Tune detection rules per listener, mute a query shape from Issues, exclude tables from a rule, and check stored queries again over a time range. See [Detection rules](https://querytap.app/docs/detection-rules/#tuning). (#52)
- Choose what each listener keeps: statements only, statements and parameters, or statements, parameters and the first rows of each result. Values you list, such as `password` or `email` columns and card numbers, are masked before anything is stored. See [Settings](https://querytap.app/docs/settings/#capture-and-masking) and [Listeners](https://querytap.app/docs/listeners/#capture-levels). (#51)
- QueryTap tells you when a newer release is available. It checks GitHub at startup, shows a notice with a link to the release page, and never downloads or installs anything. Turn off the startup check or check by hand in Settings > Updates. See [Settings](https://querytap.app/docs/settings/#updates). (#55)

## [0.1.0] - 2026-12-10

The first release: a PostgreSQL proxy with a query log and detection rules, for Windows, macOS and Linux. Installers are not code signed yet. See [Getting started](https://querytap.app/docs/getting-started/) for the first-launch steps.

### Added

- Project website and documentation at [querytap.app](https://querytap.app/docs/).
- PostgreSQL proxy: point your app at a local port and QueryTap forwards every message to your server unchanged while it records the queries. Works with the simple and extended protocols, including psql, node-postgres, psycopg and pgJDBC. See [Listeners](https://querytap.app/docs/listeners/). (#25)
- Set up, start and stop listeners in the app, and from the system tray or menu bar. QueryTap keeps running when you close the window. See [Listeners](https://querytap.app/docs/listeners/). (#26)
- Query log with live updates, search, filters, and a detail panel with formatted SQL, parameters and errors. See [Query log](https://querytap.app/docs/query-log/). (#28)
- Detection rules for slow queries, N+1 patterns and `SELECT *` without `LIMIT`, with an Issues screen that groups them by query shape. See [Detection rules](https://querytap.app/docs/detection-rules/). (#28)
- Local capture storage with a retention period and size cap. See [Settings](https://querytap.app/docs/settings/). (#26)

[0.3.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.3.0
[0.2.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.2.0
[0.1.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.1.0

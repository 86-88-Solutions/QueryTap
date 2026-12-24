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

## [0.7.0] - 2026-12-24

This release protects what QueryTap captures. The capture store is encrypted on disk, masking follows rules you write, an audit log records sensitive actions, and you can delete captures for good, lock the app and password protect exports. Servers get token expiry and rotation, and client certificates. See [Encryption and deletion](https://querytap.app/docs/data-protection/) to start.

**Before you upgrade**

- The first start encrypts your existing store. It needs free disk space for a second copy of the store while it runs. After that, 0.6.0 and older can't open it, and backups and exports you made before stay unencrypted. See [Upgrading from 0.6.0](https://querytap.app/docs/data-protection/#upgrading-from-060). (#204)
- The desktop app needs your operating system's keychain to start, because the store key lives there. On Linux, that means a running Secret Service such as GNOME Keyring or KWallet. See [Encryption at rest](https://querytap.app/docs/data-protection/#encryption-at-rest). (#204)
- `querytapd` writes a store key file, `store.key` in `data_dir`, unless you give it a key. Back it up apart from your store backups. Without the key, neither the store nor its backups can be read. See [Store encryption](https://querytap.app/docs/server/#store-encryption). (#204)
- If your server uses its own CA and sets `[api.tls] names` or `QUERYTAP_API_TLS_NAMES` to anything beyond loopback names, or listens on one specific address that isn't loopback, it replaces that CA on the first start, so **its CA fingerprint changes**. Compare the new fingerprint with the one in the server's log and trust it again in the app. Other servers, and servers with your own certificate, keep theirs. See [Add a server](https://querytap.app/docs/remote-mode/#add-a-server). (#215)

### Added

- The capture store is encrypted with AES-256, in the desktop app and on servers. Change the key in Settings > Storage and retention, or with `querytapd store rekey`. See [Encryption at rest](https://querytap.app/docs/data-protection/#encryption-at-rest). (#204)
- An audit log in the desktop app for listener, masking and retention changes, deletes, exports, replays, Ask AI requests, MCP calls and Remote mode. Entries are hash chained, here and on servers, and Verify finds the first one that was changed or removed. See [Audit log](https://querytap.app/docs/audit-log/). (#205)
- Masking rules, checked in order, that mask a value, keep its last 4 characters, hash it or drop the query, for all listeners or the ones you choose. They come with presets for emails, card numbers, IBANs, tokens and more, a test box, and Apply to stored captures. Your current masking settings convert to rules. See [Capture and masking](https://querytap.app/docs/settings/#capture-and-masking). (#206, #216)
- Delete captures by time range, listener, query log view or single query. Deleted data is overwritten. See [Delete captures](https://querytap.app/docs/data-protection/#delete-captures). (#213)
- Daily compaction, at 03:00 unless you change it, returns the space of deleted captures to the disk, and Compact now does it straight away. It works in short steps, so capture goes on while it runs. See [Compaction](https://querytap.app/docs/data-protection/#compaction). (#213, #227)
- Wipe all data removes captures, listeners, settings and the audit log, and replaces the store key. See [Wipe all data](https://querytap.app/docs/data-protection/#wipe-all-data). (#213)
- App lock: a passphrase that locks QueryTap's windows at start, after idle time and when the computer wakes, while listeners keep running. See [App lock](https://querytap.app/docs/app-lock/). (#207)
- Password-protected query log and audit log exports, saved as an AES-256 ZIP. In CI mode, use `--encrypt` with `QUERYTAP_EXPORT_PASSWORD`. See [Protect an export with a password](https://querytap.app/docs/query-log/#protect-an-export-with-a-password) and [Encrypted output](https://querytap.app/docs/ci-mode/#encrypted-output). (#208)
- API token rotation with a grace period for the old secret, a limit on how long tokens last, last used time and address, a warning before tokens expire, and an API tokens screen for admins. See [Token expiry and rotation](https://querytap.app/docs/server/#token-expiry-and-rotation). (#209)
- Mutual TLS: a server can ask each client for a certificate. Issue, list and revoke them with `querytapd cert`, and add the `.p12` file in the app. See [Client certificates](https://querytap.app/docs/server/#client-certificates). (#210)
- Ask AI about an index suggestion, a timeline window, a lock wait or a replay result. The preview shows the exact request body. See [Ask about indexes, the timeline and replay](https://querytap.app/docs/ask-ai/#ask-about-indexes-the-timeline-and-replay). (#211)

### Changed

- New API tokens last 90 days when you don't give an expiry. Before, they never expired. Set `default_days` under `[api.tokens]` to change it. See [Token expiry and rotation](https://querytap.app/docs/server/#token-expiry-and-rotation). (#209)
- A server's audit log has its own retention, 1 year by default, and no longer follows the capture retention. See [How long entries stay](https://querytap.app/docs/audit-log/#how-long-entries-stay). (#205)

### Fixed

- On a store with many captures, an app that repeats a query in a loop no longer makes QueryTap fall behind, drop captures and stall queries. The cleanup that runs every minute is faster too. See [Storage and retention](https://querytap.app/docs/settings/#storage-and-retention). (#225)
- Removing a large number of captures no longer holds up capture, whether they expired or you delete them. QueryTap deletes them in short steps, and queries captured after a delete starts stay, also with Delete all captures. See [Delete captures](https://querytap.app/docs/data-protection/#delete-captures). (#227, #228)
- Queries through a listener no longer wait when lookups or API requests are waiting for a busy store. See [Listeners](https://querytap.app/docs/listeners/). (#225)
- The desktop app can connect to a server that sets `[api.tls] names` and uses its own CA. See [TLS](https://querytap.app/docs/server/#tls). (#215)
- The address, name and token fields in Settings > Server use the full width. See [Remote mode](https://querytap.app/docs/remote-mode/#add-a-server). (#217)

## [0.6.0] - 2026-12-19

This release helps you find out why a query got slow and check a fix before it ships. Compare query groups before and after a deploy, follow each connection on a timeline, see where a plan spends its time, get index suggestions checked against the indexes you have, and replay captured queries against a database. See [Query groups](https://querytap.app/docs/query-groups/) and [Replay](https://querytap.app/docs/replay/) to start.

### Added

- Hourly totals per query shape, so Query groups opens fast on a large capture file and keeps its totals for 90 days after the queries are removed. Change how long in Settings > Storage with "Keep hourly stats for". See [Storage and retention](https://querytap.app/docs/settings/#storage-and-retention). (#173)
- Query group trends, a compare of two time ranges with the extra time each shape cost, and totals per request tag. See [Query groups](https://querytap.app/docs/query-groups/). (#174)
- The plan view shows each step's self time, the slowest step and the path to it, how far off each estimate was, and on PostgreSQL buffers and I/O timing. Copy a plan as text or JSON, or compare it with a past plan. See [Where the time goes](https://querytap.app/docs/explain/#where-the-time-goes). (#175)
- A Timeline view with one lane per connection, transactions, idle time, lock waits, and plan and issue markers. See [Timeline](https://querytap.app/docs/timeline/). (#176)
- CI mode lists the top query groups, writes a Markdown report for job summaries, and compares calls and time per query shape with the baseline. See [CI mode](https://querytap.app/docs/ci-mode/#markdown-report). (#177)
- More plan findings, such as sorts that spill to disk, hash batches, nested loops that run many times, filesorts and joins without an index, each linked to its plan step and filed under the new Wasteful plan step rule. See [Plan findings](https://querytap.app/docs/explain/#plan-findings). (#178)
- Replay: send captured statements to a database again and compare the timings per query shape. Reads only unless you mark the target as disposable. See [Replay](https://querytap.app/docs/replay/). (#179)
- An Indexes view with suggestions per table, merged across query shapes, checked against your existing indexes, and with joins, `ORDER BY` and `GROUP BY` columns taken into account. See [Indexes](https://querytap.app/docs/indexes/). (#180)
- `querytap-cli replay`, to replay a query log export before and after a migration and fail the job when a query shape gets slower. See [Replay in CI mode](https://querytap.app/docs/ci-mode/#replay). (#181)
- Replay on a server from Remote mode for operators and admins, one run at a time, in the audit log. See [Remote mode](https://querytap.app/docs/remote-mode/#replay). (#182)
- A what-if check for index suggestions on PostgreSQL with the HypoPG extension, showing the planner cost before and after each index without creating it. See [What-if check](https://querytap.app/docs/indexes/#what-if-check-with-hypopg). (#183)
- Four new MCP tools: query trends, range compare, index suggestions and replay results. See [MCP server](https://querytap.app/docs/mcp/#tools). (#184)

### Fixed

- Long query shapes in Query groups wrap again instead of pushing columns off screen, and the Replay and Indexes views have proper spacing. (#185)
- Query groups and Compare no longer count calls from after the end of the range when it ends in the hour capture started. (#189)
- The Timeline draws lock wait arrows. (#190)
- The replay Markdown report shows query shapes without extra quotes. (#186)
- "Blocked by another session" flags each lock wait on a connection that waits again and again, not only the first one. (#191)

## [0.5.0] - 2026-12-15

This release adds a server for teams. Run `querytapd` next to a shared or staging database, and connect the desktop app to it in Remote mode with an API token or single sign-on. See [Run a server](https://querytap.app/docs/server/) to start.

### Added

- `querytapd`, QueryTap as a server: it runs listeners from `querytapd.toml`, keeps the captures, applies the detection rules and serves everything over an HTTP API with TLS, with live events over WebSocket. See [Run a server](https://querytap.app/docs/server/). (#143, #144)
- API tokens with three roles, viewer, operator and admin, checked on every command. Viewers always see masked values. Changes, sign-ins and token changes go to an audit log. See [Tokens and roles](https://querytap.app/docs/server/#tokens-and-roles). (#145, #147)
- Single sign-on with presets for Microsoft Entra ID, Google Workspace, Okta, Auth0, Keycloak, authentik, GitLab, GitHub and any OpenID Connect provider, with groups, teams, emails and domains mapped to roles. See [Single sign-on](https://querytap.app/docs/sso/). (#146)
- Remote mode in the desktop app: add a server in Settings > Server, compare its CA fingerprint, sign in, and see its query log, issues, stats and plans live. Your own captures stay on your computer. See [Remote mode](https://querytap.app/docs/remote-mode/). (#148)
- A shared Ask AI team key on the server, with a daily limit per person, for people who haven't set up their own provider. See [Ask AI](https://querytap.app/docs/ask-ai/#team-key-on-a-server). (#149)
- A read-only MCP server, so AI assistants can read issues, query stats and plans, always masked. It runs on every server and, opt-in, in the desktop app. See [MCP server](https://querytap.app/docs/mcp/). (#150)
- Prometheus metrics at `/metrics` on the server. See [Metrics](https://querytap.app/docs/server/#metrics). (#151)
- `querytapd` archives for macOS, Linux and Windows, a Docker image at `ghcr.io/86-88-solutions/querytapd` and a systemd unit. See [Install](https://querytap.app/docs/server/#install). (#152)

## [0.4.0] - 2026-12-12

This release adds MySQL and MariaDB. Pick the engine per listener, and the query log, detection rules, CI mode, Explain, blocked sessions and Ask AI work on MySQL 8 and MariaDB the same way as on PostgreSQL. See [MySQL and MariaDB](https://querytap.app/docs/mysql/) to start.

### Added

- Proxy MySQL and MariaDB. Set a listener's database engine to MySQL or MariaDB, point your app at its port, and QueryTap records every query, prepared statement, parameter and transaction. `caching_sha2_password` and `mysql_native_password` logins pass through unchanged. See [MySQL and MariaDB](https://querytap.app/docs/mysql/). (#105, #108)
- Client TLS and upstream TLS work on MySQL listeners, on each side on its own, including `caching_sha2_password` logins when only one side uses TLS. See [TLS](https://querytap.app/docs/mysql/#tls). (#107)
- Detection rules read MySQL syntax on MySQL listeners, MySQL deadlocks and lock wait timeouts show up as lock conflicts, and Copy with values fills `?` placeholders. See [Detection rules](https://querytap.app/docs/mysql/#detection-rules). (#110)
- CI mode takes `--engine mysql`, or `engine = "mysql"` in `querytap.toml`, to test against MySQL or MariaDB. See [CI mode](https://querytap.app/docs/ci-mode/). (#109)
- Explain, auto-EXPLAIN, index suggestions and plan history work on MySQL and MariaDB, with `EXPLAIN ANALYZE` on MySQL 8.3 or newer and `ANALYZE` on MariaDB. See [MySQL and MariaDB](https://querytap.app/docs/explain/#mysql-and-mariadb). (#112)
- The Blocked by another session issue works on MySQL and MariaDB and shows the blocking session and its query. See [Blocked by another session](https://querytap.app/docs/explain/#blocked-by-another-session). (#113)
- Ask AI tells the model which database and version a plan comes from, so its SQL and index advice use MySQL or MariaDB syntax. See [Ask AI](https://querytap.app/docs/ask-ai/). (#114)
- Every change is tested against MySQL 8.4 and MariaDB 11 with the mysql client, mysql2, PyMySQL and Connector/J. See [Tested clients](https://querytap.app/docs/mysql/#tested-clients). (#111)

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

[0.7.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.7.0
[0.6.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.6.0
[0.5.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.5.0
[0.4.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.4.0
[0.3.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.3.0
[0.2.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.2.0
[0.1.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.1.0

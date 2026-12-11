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

[0.2.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.2.0
[0.1.0]: https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.1.0

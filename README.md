<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/readme-header-dark.png">
  <img alt="QueryTap. See every query your app sends." src="assets/brand/readme-header-light.png" width="100%">
</picture>

# QueryTap

QueryTap is an open source desktop app, with an optional team server, that sits between your application and your PostgreSQL, MySQL or MariaDB database. It runs a transparent proxy, records every query your app sends, and points out slow queries, N+1 patterns, risky query shapes and long transactions while you develop.

You point your app at a QueryTap listener instead of the database. QueryTap forwards the traffic unchanged and shows you what happened.

**[Website](https://querytap.app)** · **[Documentation](https://querytap.app/docs/)** · **[Changelog](CHANGELOG.md)** · **[Releases](https://github.com/86-88-Solutions/QueryTap/releases)** · **[Discussions](https://github.com/86-88-Solutions/QueryTap/discussions)**

![The QueryTap query log with a slow query selected and its details beside the list](website/src/assets/screenshots/query-log/query-log.png)

## Features

- **Transparent proxy** for PostgreSQL, MySQL and MariaDB. Add a listener, point your app at its local port, and QueryTap forwards every message unchanged. See [Listeners](https://querytap.app/docs/listeners/) and [MySQL and MariaDB](https://querytap.app/docs/mysql/).
- **Listeners configured in the app.** Add, start and stop listeners from the UI. No config files to edit.
- **Query log** with timings, parameters, row counts and errors, live as your app runs, with search and filters. Copy a query with its parameters, export the log, and see request context from SQL comments. See [Query log](https://querytap.app/docs/query-log/).
- **Query groups** show each query shape with its calls, total time, mean, p95, rows and errors. See [Query groups](https://querytap.app/docs/query-groups/).
- **Explain a query.** Edit a captured query and run `EXPLAIN` on it, or let Auto-EXPLAIN check slow queries for full scans, bad estimates, plans that got worse and lock waits, with index suggestions. See [Explain a query](https://querytap.app/docs/explain/).
- **Ask AI** about a query, a plan or an issue, with the provider you pick. See [Ask AI](https://querytap.app/docs/ask-ai/).
- **Detection rules** for slow queries, N+1 bursts, `SELECT *` without `LIMIT`, writes without `WHERE`, leading wildcard `LIKE`, `LIMIT` without `ORDER BY`, long open transactions, unbounded results, unknown traffic, query shape, repetition, transaction, connection and error problems, grouped by query shape on the Issues screen. Tune rules per listener, mute queries and exclude tables. See [Detection rules](https://querytap.app/docs/detection-rules/).
- **TLS to your database** with certificate checks, CA bundles and client certificates, for servers such as Amazon RDS, Supabase and Neon. See [Upstream TLS](https://querytap.app/docs/upstream-tls/).
- **TLS from your apps** with a local certificate authority that you trust once, or your own CA or certificate. See [Client TLS](https://querytap.app/docs/tls/).
- **Capture and masking.** Choose what each listener keeps, and mask sensitive values such as passwords, emails and card numbers before anything is stored. See [Settings](https://querytap.app/docs/settings/#capture-and-masking).
- **Local storage** with a retention period and size cap. Passwords and sign-in messages are never stored. See [Settings](https://querytap.app/docs/settings/).
- **Update notice.** QueryTap tells you when a newer release exists. It never downloads or installs anything. See [Settings](https://querytap.app/docs/settings/#updates).
- **CI mode.** Run QueryTap headless in CI with a `querytap.toml`, write the query log to a file, fail the build when a rule fires, and compare queries and time per test with a baseline. See [CI mode](https://querytap.app/docs/ci-mode/).
- **System tray / menu bar app** that keeps listeners running when the window is closed.
- **Team server.** Run `querytapd` on a server, from a release archive, the `ghcr.io/86-88-solutions/querytapd` Docker image or the systemd unit, and connect the desktop app to it in Remote mode. API tokens, three roles, single sign-on with presets for common providers, an audit log and Prometheus metrics. See [Run a server](https://querytap.app/docs/server/), [Remote mode](https://querytap.app/docs/remote-mode/) and [Single sign-on](https://querytap.app/docs/sso/).
- **MCP server.** Let AI assistants read issues, query stats and plans, read-only and masked, from the desktop app or a server. See [MCP server](https://querytap.app/docs/mcp/).

## Platforms

| Platform | Status    |
| -------- | --------- |
| Windows  | Available |
| macOS    | Available |
| Linux    | Available |

QueryTap is built with [Rust](https://www.rust-lang.org/) and [Tauri](https://tauri.app/).

## Install

Download the installer for your platform from the [Releases page](https://github.com/86-88-Solutions/QueryTap/releases). Each release lists SHA256 checksums. The server, `querytapd`, comes as an archive per platform on the same page and as a Docker image, `ghcr.io/86-88-solutions/querytapd`. The [Getting started](https://querytap.app/docs/getting-started/) guide walks you through setup, including the first-launch warning that macOS and Windows show for the unsigned builds.

## What's new

[CHANGELOG.md](CHANGELOG.md) lists the feature and bug fix highlights in each release, with links to the docs. The same list is on the [changelog page](https://querytap.app/docs/changelog/) of the website.

## Repository layout

| Path            | What it holds                                           |
| --------------- | ------------------------------------------------------- |
| `src/`          | The app frontend (Svelte)                               |
| `src-tauri/`    | The Tauri app: window, tray and commands                |
| `crates/proxy`  | The PostgreSQL and MySQL proxy and wire protocol decoders |
| `crates/store`  | Local storage for captures and settings (SQLite)        |
| `crates/detect` | Query fingerprints and detection rules                  |
| `crates/core`   | The capture engine shared by the app and the server     |
| `crates/server` | `querytapd`, the team server and its HTTP API           |
| `crates/mcp`    | The read-only MCP server                                |
| `packaging/`    | Server Docker image, systemd unit and sample config     |
| `website/`      | The querytap.app website and docs (Astro and Starlight) |
| `.github/`      | Issue forms, labels and GitHub Actions workflows        |
| `CHANGELOG.md`  | Release history                                         |
| `RELEASING.md`  | How releases are built, signed and published            |

## Getting help

- Documentation: [querytap.app/docs](https://querytap.app/docs/)
- Questions and ideas: [GitHub Discussions](https://github.com/86-88-Solutions/QueryTap/discussions)
- Bugs and feature requests: [GitHub Issues](https://github.com/86-88-Solutions/QueryTap/issues/new/choose)
- General contact: [hello@querytap.app](mailto:hello@querytap.app)
- Security problems: see [SECURITY.md](SECURITY.md). Do not open a public issue.

## Brand

The logo, app icons, tray icons and colours live in [assets/brand](assets/brand). Read its README before you use the mark.

## Contributing

Contributions are welcome, from code to docs to bug reports. Read [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request, and follow our [Code of Conduct](CODE_OF_CONDUCT.md). Issues labelled [`good first issue`](https://github.com/86-88-Solutions/QueryTap/labels/good%20first%20issue) are a good place to start.

## Licence

QueryTap is dual licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in QueryTap, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.

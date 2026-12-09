<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/readme-header-dark.png">
  <img alt="QueryTap. See every query your app sends." src="assets/brand/readme-header-light.png" width="100%">
</picture>

# QueryTap

QueryTap is an open source desktop app that sits between your application and your database. It runs a transparent proxy in front of PostgreSQL and MySQL/MariaDB, records every query and response, and points out slow queries, N+1 patterns and other bad practices while you develop.

You point your app at a QueryTap listener instead of the database. QueryTap forwards the traffic unchanged and shows you what happened.

Website and documentation: [querytap.app](https://querytap.app) (coming soon)

> **Status: early development.** QueryTap is not ready for use yet. There are no releases, and the features below are plans, not promises. Watch or star the repository to follow progress.

## Planned features

- **Transparent proxy** for PostgreSQL and MySQL/MariaDB wire protocols, with TLS support and an optional local CA.
- **Listeners configured in the app.** Add, start and stop listeners from the UI. No config files to edit.
- **Query log** with timings, parameters, row counts and errors, grouped by session and connection.
- **Issue detection** for slow queries, N+1 patterns, missing indexes (via `EXPLAIN`), `SELECT *`, unbounded queries and more, with rules you can tune.
- **Query groups** that normalise similar queries so you see the costly patterns, not single calls.
- **Sessions timeline** to follow what one request or job did against the database.
- **Export and replay** of captured traffic.
- **Masking and retention** controls so sensitive values stay out of captures.
- **Optional AI explain.** Off by default. Ask Anthropic, OpenAI or a local OpenAI-compatible model (such as Ollama) to explain a query plan. QueryTap sends query text with literals masked, the plan and the table schema. It never sends result rows, and it shows you the exact payload before the first send.
- **System tray / menu bar app** that keeps listeners running when the window is closed.

## Platforms

QueryTap targets:

| Platform | Status  |
| -------- | ------- |
| Windows  | Planned |
| macOS    | Planned |
| Linux    | Planned |

It is built with [Rust](https://www.rust-lang.org/) and [Tauri](https://tauri.app/).

## Getting help

- Documentation: [querytap.app](https://querytap.app) (coming soon)
- Questions and ideas: [GitHub Discussions](https://github.com/86-88-Solutions/QueryTap/discussions)
- Bugs and feature requests: [GitHub Issues](https://github.com/86-88-Solutions/QueryTap/issues/new/choose)
- Security problems: see [SECURITY.md](SECURITY.md). Do not open a public issue.

## Brand

The logo, app icons, tray icons and colours live in [assets/brand](assets/brand). Read its README before you use the mark.

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request, and follow our [Code of Conduct](CODE_OF_CONDUCT.md).

## Licence

QueryTap is dual licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in QueryTap, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.

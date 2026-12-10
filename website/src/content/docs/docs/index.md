---
title: Introduction
description: What QueryTap is, who it is for and where the project stands.
---

QueryTap is a free, open source desktop app for Windows, macOS and Linux. It runs as a transparent proxy between your application and a PostgreSQL database. MySQL and MariaDB support is planned. Every query and response passes through it, so you get a full log of what your app sends and gets back, with problems flagged as they happen.

:::note[QueryTap 0.1.0]
QueryTap 0.1 supports PostgreSQL over plain TCP, with the query log and three detection rules. Pages marked 0.1.0 in the sidebar describe what ships today. Pages marked Planned describe features that come later. Follow the [GitHub repository](https://github.com/86-88-Solutions/QueryTap) for progress.
:::

## What you get

| Feature | Version |
| --- | --- |
| **[Query log.](/docs/query-log/)** Every query with its parameters, timing, row count and errors, live as your app runs. | 0.1.0 |
| **[Detection rules.](/docs/detection-rules/)** Flags for slow queries, N+1 patterns and `SELECT *` without `LIMIT`. | 0.1.0 |
| **[Listeners and tray app.](/docs/listeners/)** Runs in the background from the system tray or menu bar. | 0.1.0 |
| **Query groups.** Statements fingerprinted so you see which shapes of query run most and cost most. | Planned |
| **More detection rules.** Writes without a `WHERE` clause, long open transactions, unbounded results and more. | Planned |
| **[TLS support.](/docs/tls/)** TLS to the upstream database, and TLS from your app through a local certificate authority. | Planned |
| **[AI explain.](/docs/ai-explain/)** Optional plain-language notes on a query plan from a provider you choose. Off by default. | Planned |
| **MySQL and MariaDB.** The same proxy and log for MySQL and MariaDB. | Planned |

## Who it is for

Developers who want to see the SQL their ORM or service generates, catch performance problems before they reach production, and debug what a request did against the database.

## Next steps

- [Getting started](/docs/getting-started/) walks through your first capture.
- [Listeners](/docs/listeners/) explains how traffic flows through QueryTap.

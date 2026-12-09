---
title: Introduction
description: What QueryTap is, who it is for and where the project stands.
---

QueryTap is a free, open source desktop app for Windows, macOS and Linux. It runs as a transparent proxy between your application and a Postgres, MySQL or MariaDB database. Every query and response passes through it, so you get a full log of what your app sends and gets back, with problems flagged as they happen.

:::caution[Early development]
QueryTap 0.1 supports PostgreSQL over plain TCP, with the query log and three detection rules. Pages marked Planned describe features that come later. Follow the [GitHub repository](https://github.com/86-88-Solutions/QueryTap) for progress.
:::

## What you get

- **Query log.** Each statement with its parameters, timing, row count and response, grouped by connection and session.
- **Detection rules.** Flags for slow queries, N+1 bursts, writes without a `WHERE` clause, long open transactions, unbounded results and more.
- **Query groups.** Statements fingerprinted so you see which shapes of query run most and cost most.
- **TLS support.** TLS to the upstream database, and TLS from your app through a local certificate authority.
- **Optional AI explain.** Plain-language notes on a query plan from a provider you choose. Off by default.
- **Tray app.** Runs in the background from the system tray or menu bar.

## Who it is for

Developers who want to see the SQL their ORM or service generates, catch performance problems before they reach production, and debug what a request did against the database.

## Next steps

- [Getting started](/docs/getting-started/) walks through your first capture.
- [Listeners](/docs/listeners/) explains how traffic flows through QueryTap.

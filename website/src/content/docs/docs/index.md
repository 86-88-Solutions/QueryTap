---
title: Introduction
description: What QueryTap is, who it is for and what it does.
---

QueryTap is a free, open source desktop app for Windows, macOS and Linux. It runs as a transparent proxy between your application and a PostgreSQL database. Every query passes through it, so you get a full log of what your app sends, with problems flagged as they happen.

![The QueryTap query log with a slow query selected](../../../assets/screenshots/query-log/query-log.png)

## What you get

- **[Listeners](/docs/listeners/).** A local port in front of each database. Point your app at it and QueryTap forwards the traffic unchanged.
- **[Query log](/docs/query-log/).** Every query with its parameters, timing, row count and errors, live as your app runs.
- **[Detection rules](/docs/detection-rules/).** Flags for slow queries, N+1 patterns and `SELECT *` without `LIMIT`, grouped by query shape in **Issues**.
- **[Local storage](/docs/settings/).** Captures stay on your computer, with a retention period and size cap you set.
- **Tray app.** Runs in the background from the system tray or menu bar.

## Who it is for

Developers who want to see the SQL their ORM or service generates, catch performance problems before they reach production, and debug what a request did against the database.

## Next steps

- [Getting started](/docs/getting-started/) walks through your first capture.
- [Listeners](/docs/listeners/) explains how traffic flows through QueryTap.

---
title: Introduction
description: What QueryTap is, who it is for and what it does.
---

QueryTap is a free, open source desktop app for Windows, macOS and Linux, with an optional server for teams. It runs as a transparent proxy between your application and a PostgreSQL, MySQL or MariaDB database. Every query passes through it, so you get a full log of what your app sends, with problems flagged as they happen.

![The QueryTap query log with a slow query selected](../../../assets/screenshots/query-log/query-log.png)

## What you get

- **[Listeners](/docs/listeners/).** A local port in front of each database. Point your app at it and QueryTap forwards the traffic unchanged.
- **[Upstream TLS](/docs/upstream-tls/) and [Client TLS](/docs/tls/).** Encrypt the connection to your database, and accept TLS from your app with a local certificate authority.
- **[Query log](/docs/query-log/).** Every query with its parameters, timing, row count and errors, live as your app runs.
- **[Query groups](/docs/query-groups/) and [Timeline](/docs/timeline/).** Time per query shape with trends and before-and-after compares, and a timeline of what each connection did.
- **[Explain](/docs/explain/) and [Indexes](/docs/indexes/).** Plans with self time and findings, and index suggestions checked against the indexes you have.
- **[Replay](/docs/replay/).** Send captured statements to a database again and compare the timings.
- **[Detection rules](/docs/detection-rules/).** Flags for slow queries, N+1 patterns, risky query shapes, long transactions and more, grouped by query shape in **Issues**. Tune rules per listener, mute queries and exclude tables.
- **[Capture and masking](/docs/settings/#capture-and-masking).** Choose what each listener keeps, and mask, hash or drop sensitive values with ordered rules and presets before anything is stored.
- **[Encrypted local storage](/docs/data-protection/).** Captures stay on your computer in an AES-256 encrypted store, with a retention period and size cap you set. Deletes overwrite the data, and one step wipes it all.
- **[App lock](/docs/app-lock/) and [audit log](/docs/audit-log/).** Lock the app behind a passphrase, and keep a hash-chained record of exports, deletes, setting changes and AI requests.
- **Tray app.** Runs in the background from the system tray or menu bar.
- **[Server](/docs/server/) and [Remote mode](/docs/remote-mode/).** Run QueryTap on a server with `querytapd` and let your team see the same captures from the desktop app, with API tokens that expire and rotate, roles, [single sign-on](/docs/sso/) and client certificates.
- **[MCP server](/docs/mcp/).** Let AI assistants read issues, query stats, trends, plans, index suggestions and replay results, read-only and masked.

## Who it is for

Developers who want to see the SQL their ORM or service generates, catch performance problems before they reach production, and debug what a request did against the database. Teams can share one QueryTap server for a staging or shared database.

## Next steps

- [Getting started](/docs/getting-started/) walks through your first capture.
- [Listeners](/docs/listeners/) explains how traffic flows through QueryTap.

---
title: Getting started
description: Install QueryTap and capture your first queries.
---

:::note[Planned]
QueryTap has no release yet. This page describes the planned first-run flow.
:::

## Install

Installers for Windows, macOS and Linux will be published on the [GitHub releases page](https://github.com/86-88-Solutions/QueryTap/releases). Supported versions and package formats will be listed here with the first release.

## Add your first listener

1. Open QueryTap and choose **Add listener**.
2. Pick the engine: Postgres, or MySQL and MariaDB.
3. Enter the upstream host and port of your real database.
4. Pick a free local port for QueryTap to listen on, such as `6543`.
5. Start the listener.

## Point your app at QueryTap

Change only the host and port in your connection string:

```diff
- postgres://app@db.internal:5432/orders
+ postgres://app@localhost:6543/orders
```

Your app authenticates against the real database as before. QueryTap forwards the traffic and records it.

## Watch the log

Open **Query log**. Statements appear as your app runs them. Anything a [detection rule](/docs/detection-rules/) flags shows up in **Issues**.

## Next steps

- Set up [TLS](/docs/tls/) if your database requires it.
- Tune the [detection rules](/docs/detection-rules/) for your workload.

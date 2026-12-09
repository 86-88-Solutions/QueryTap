---
title: Getting started
description: Install QueryTap and capture your first queries.
---

QueryTap 0.1 supports PostgreSQL over plain TCP. TLS and MySQL come in later releases.

## Install

Download the installer for Windows, macOS or Linux from the [GitHub releases page](https://github.com/86-88-Solutions/QueryTap/releases) and run it. QueryTap starts in the system tray or menu bar and opens its main window.

## Add your first listener

1. Open **Listeners** and choose **Add listener**.
2. Give it a name, such as `orders-api`.
3. Keep the bind address at `127.0.0.1` and pick a free local port, such as `6543`.
4. Enter the host and port of your PostgreSQL server.
5. Choose **Save and start**.

![The Add listener form with a local port of 6543 and an upstream server on localhost:5432](../../../assets/screenshots/listeners/add-listener.png)

## Point your app at QueryTap

Change only the host and port in your connection string:

```diff
- postgres://app@db.internal:5432/orders
+ postgres://app@127.0.0.1:6543/orders
```

Your app signs in to the real database as before. QueryTap forwards the traffic unchanged and never stores sign-in messages.

## Watch the log

Open **Query log**. Queries appear as your app runs them. Anything a [detection rule](/docs/detection-rules/) flags shows an amber flag and appears in **Issues**.

## Next steps

- Read how to filter and inspect queries in the [Query log](/docs/query-log/).
- Tune the [detection rules](/docs/detection-rules/) for your workload.

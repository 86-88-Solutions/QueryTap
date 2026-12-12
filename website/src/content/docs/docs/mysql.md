---
title: MySQL and MariaDB
description: Capture MySQL and MariaDB queries with QueryTap.
---

_Added in 0.4.0._

QueryTap proxies MySQL 8 and MariaDB 10.6 and later. Point a listener at your server, connect your app to the listener, and every query shows up in the query log, the same as for PostgreSQL.

## What QueryTap captures

- Plain queries, prepared statements and their parameters
- Multi-statement queries, shown as one entry
- Errors, shown with the MySQL error number, such as `1213` for a deadlock
- Row counts: rows returned or rows changed
- Transactions and time spent idle inside a transaction
- Response rows, when the listener captures responses

## How it works

QueryTap forwards every byte between your app and the server. It turns off protocol compression during the handshake so it can read the traffic. Logins with `caching_sha2_password` and `mysql_native_password` pass through unchanged. Replication connections pass through without being decoded.

---
title: MySQL and MariaDB
description: Capture MySQL and MariaDB queries with QueryTap.
---

_Added in 0.4.0._

QueryTap proxies MySQL 8 and MariaDB 10.6 and later. Point a listener at your server, connect your app to the listener, and every query shows up in the query log, the same as for PostgreSQL.

## Set up a listener

Choose **Add listener** and set **Database engine** to **MySQL or MariaDB**. The ports change to MySQL defaults: the listener on `3307` and the server on `3306`. Point **Upstream host and port** at your server, save, and connect your app to the listener:

```text
mysql://USER:PASSWORD@127.0.0.1:3307/DATABASE
```

![The Edit listener form for a MySQL listener on port 3307 with the database engine set to MySQL or MariaDB and the upstream server on localhost:3306](../../../assets/screenshots/mysql/edit-listener.png)

Each listener speaks one protocol. To watch PostgreSQL and MySQL at the same time, add one listener for each.

## What QueryTap captures

- Plain queries, prepared statements and their parameters
- Multi-statement queries, shown as one entry
- Errors, shown with the MySQL error number, such as `1213` for a deadlock
- Row counts: rows returned or rows changed
- Transactions and time spent idle inside a transaction
- Response rows, when the listener captures responses

## How it works

QueryTap forwards every byte between your app and the server. It turns off protocol compression during the handshake so it can read the traffic. Logins with `caching_sha2_password` and `mysql_native_password` pass through unchanged. Replication connections pass through without being decoded.

## TLS

MySQL listeners take the same TLS settings as PostgreSQL listeners, on each side on its own:

- [Client TLS](/docs/tls/): your app connects with `ssl-mode=REQUIRED`, or `ssl-mode=VERIFY_CA` with the local CA file. With **Require**, plain connections fail with "QueryTap requires TLS on this listener."
- [Upstream TLS](/docs/upstream-tls/): QueryTap encrypts the connection to your server and checks its certificate. If the server refuses TLS or its certificate fails the check, your app gets an error that says why.

Logins with `caching_sha2_password` work when only one side uses TLS. When the app connects without TLS, it asks for an RSA key to encrypt the password. Turn on that option in your client, for example `--get-server-public-key` for the mysql command-line client or `allowPublicKeyRetrieval=true` for Connector/J.

## Detection rules

The [detection rules](/docs/detection-rules/) read MySQL syntax on MySQL listeners: backtick names, `#` comments, double-quoted strings and `?` placeholders. Queries group into the same shapes as on PostgreSQL.

MySQL deadlocks (error `1213`) and lock wait timeouts (`1205` and `3572`) show up under the lock conflict rule.

**Copy with values** in the query log fills `?` placeholders with the captured values.

## Explain, blocked sessions and Ask AI

[Explain a query](/docs/explain/#mysql-and-mariadb), Auto-EXPLAIN, index suggestions, plan history and the **Blocked by another session** check work on MySQL listeners. **Explain analyze** works on MariaDB and on MySQL 8.3 or newer. The blocked session check needs a login with the `PROCESS` privilege.

[Ask AI](/docs/ask-ai/) tells the model which database and version it is looking at, so its SQL and index advice use MySQL or MariaDB syntax.

## CI mode

Add `--engine mysql` to run [CI mode](/docs/ci-mode/) against MySQL or MariaDB:

```sh
querytap-cli ci --engine mysql --upstream localhost:3306 -- npm test
```

## Tested clients

Every change is tested against MySQL 8.4 and MariaDB 11, with and without TLS between the client and QueryTap, using:

- the `mysql` command-line client
- mysql2 for Node.js
- PyMySQL for Python
- Connector/J for Java

---
title: Listeners
description: How QueryTap listeners accept connections and forward them to your database.
---

_Added in 0.1.0. Capture levels were added in 0.2.0. The database engine choice was added in 0.4.0._

A listener is one local port that QueryTap accepts connections on, tied to one PostgreSQL, MySQL or MariaDB server. Run several at once, for example one per service or one per database.

![The Listeners screen with two PostgreSQL listeners and one MySQL listener, their engine, local and upstream addresses](../../../assets/screenshots/listeners/listeners.png)

## Add or edit a listener

Choose **Add listener**, or **Edit** on an existing one. You set up listeners in the app. There are no config files to edit.

![The Edit listener form with client TLS, upstream TLS and capture settings](../../../assets/screenshots/listeners/edit-listener.png)

| Setting | What it does |
| --- | --- |
| Name | A label you see in the query log and the tray menu. |
| Database engine | **PostgreSQL**, or **MySQL or MariaDB**. Switching it changes the default ports. See [MySQL and MariaDB](/docs/mysql/). |
| Bind address | Where your app connects. `127.0.0.1` or `::1` accept connections from this computer only. `0.0.0.0` accepts them from your network too. The default is `127.0.0.1`. |
| Local port | The port your app connects to, such as `6543`. |
| Client TLS | Whether apps may or must use TLS to reach this listener. See [Client TLS](/docs/tls/). Off by default. |
| Upstream host and port | Your database server. |
| Upstream TLS | Whether QueryTap encrypts the connection to your server and checks its certificate. See [Upstream TLS](/docs/upstream-tls/). New listeners verify the certificate. |
| What to keep | How much of each query the listener captures. See [Capture levels](#capture-levels). |
| Start when QueryTap opens | Starts the listener each time QueryTap launches. On by default. |

The panel on the right shows the connection string your app needs. Saving a running listener restarts it with the new settings.

If the local port is already in use, the listener shows an error with the reason. Pick another port and save again.

## Capture levels

Each listener has its own capture level. Choose it under **What to keep**.

| Level | Stored for each query |
| --- | --- |
| Statements only | The SQL, timing, row count and any error. |
| Statements and parameters | Everything above, plus the bound parameters. This is the default. |
| Statements, parameters and responses | Everything above, plus the first 100 rows of the result. |

[Masking](/docs/settings/#capture-and-masking) runs before anything is stored, whatever the level. A response keeps at most 100 rows and 4,096 characters per value. The query log marks a cut-off result.

## How traffic flows

```text
your app  ──▶  QueryTap listener (127.0.0.1:6543)  ──▶  PostgreSQL (db.internal:5432)
                     │
                     └──▶ local capture store ──▶ query log and issues
```

QueryTap reads the wire protocol as it forwards each message unchanged. It never stores sign-in messages or passwords. If the capture store falls behind, QueryTap drops captures rather than slow down your traffic.

QueryTap can connect to your server over TLS with [upstream TLS](/docs/upstream-tls/). Apps can connect to a listener over TLS when you turn on [client TLS](/docs/tls/). By default a listener declines TLS requests and apps carry on in plain text.

## Start, stop and the tray

Use **Stop** and **Start** on each row, or **Start all** and **Stop all**. The tray or menu bar icon lists every listener with its port and state, and has the same Start all and Stop all actions.

Closing the main window keeps listeners running. Choose **Quit** from the tray menu to stop QueryTap.

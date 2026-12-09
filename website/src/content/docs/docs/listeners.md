---
title: Listeners
description: How QueryTap listeners accept connections and forward them to your database.
---

:::note[Planned]
This page describes planned behaviour and will change as the code lands.
:::

A listener is one local port that QueryTap accepts connections on, tied to one upstream database. You can run several listeners at once, for example one per service or one per database.

## Settings for a listener

| Setting | What it does |
| --- | --- |
| Name | A label you see in the log and the tray menu. |
| Engine | Postgres, or MySQL and MariaDB. Decides which wire protocol QueryTap decodes. |
| Local address and port | Where your app connects. Defaults to `127.0.0.1`. |
| Upstream host and port | Your real database. |
| Client TLS | Whether your app can connect to QueryTap over TLS. See [TLS](/docs/tls/). |
| Upstream TLS | Whether QueryTap connects to the database over TLS, and whether it verifies the certificate. |
| Capture | What to store: statements only, or statements and responses, and which literals to mask. |
| AI explain | Off by default. See [AI explain](/docs/ai-explain/). |

You set up listeners in the app. There are no config files to edit.

## How traffic flows

```text
your app  ──▶  QueryTap listener (localhost:6543)  ──▶  database (db.internal:5432)
                     │
                     └──▶ local capture store ──▶ query log, issues, sessions
```

QueryTap decodes the wire protocol, records each message, then forwards it unchanged. If the capture store falls behind, QueryTap drops captures rather than slow down your traffic.

## Running in the background

Listeners keep running when you close the main window. Use the tray or menu bar icon to see status, pause capture, or quit.

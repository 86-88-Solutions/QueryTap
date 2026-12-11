---
title: Query log
description: Search, filter and inspect every query that went through a listener.
---

_Added in 0.1.0._

The query log lists every query that went through a listener, newest first. New queries appear as your app runs them.

![The Query log with a slow pg_sleep query selected and its details on the right](../../../assets/screenshots/query-log/query-log.png)

## Columns

| Column | What it shows |
| --- | --- |
| Time | When the query started. |
| Listener / conn | The listener and the client connection it came in on. |
| Query | The SQL text. |
| Duration | Time from the query to its last response. Queries over the slow limit show in amber. |
| Rows | Rows returned or changed. |
| Flags | `OK`, the error code in red, and any [detection rule](/docs/detection-rules/) flags in amber. |

## Inspect a query

Select a row to open its details:

- The SQL, formatted for reading.
- Duration, rows, command tag and protocol (simple or extended).
- Bound parameters, with `NULL` shown as such. Listeners set to keep statements only leave these out.
- The first 100 rows of the result, for listeners set to keep responses.
- The error severity, code and message, if the query failed.
- The issues it raised, with the reason.

![The details of a query on a listener that keeps responses, with the email column masked](../../../assets/screenshots/query-log/response.png)

Values hidden by [masking](/docs/settings/#capture-and-masking) show as `***`. **Copy SQL** copies the stored text. **Only this connection** filters the log to the queries from the same connection.

## Search and filter

- **Search SQL** matches text anywhere in the query, ignoring case.
- Filter by listener, by status (OK or errors), and by minimum duration (10 ms, 100 ms or 1 s).
- **Issues only** shows queries that a rule flagged.

## Pause and clear

**Pause** stops live updates so the list holds still. Resume to load what arrived in the meantime. If you scroll down, new queries wait behind a button at the top instead of moving the list.

**Clear** empties the view and keeps showing new queries. Stored captures stay on disk. To delete them, use [Settings](/docs/settings/).

The log handles hundreds of thousands of queries. It renders only the rows on screen and loads older ones as you scroll.

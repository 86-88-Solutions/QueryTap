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

Values hidden by [masking](/docs/settings/#capture-and-masking) show as `***`. **Copy SQL** copies the stored text. **Only this connection** filters the log to the queries from the same connection. **Explain** opens the query in an editor where you can [run EXPLAIN on it](/docs/explain/).

## Search and filter

- **Search SQL** matches text anywhere in the query, ignoring case.
- Filter by listener, by status (OK or errors), and by minimum duration (10 ms, 100 ms or 1 s).
- **Issues only** shows queries that a rule flagged.

## Copy a query with its parameters

A query sent with bound parameters shows `$1`, `$2` and so on in its SQL. **Copy with parameters** in the details, or **Copy query with parameters** in the menu you get by right-clicking a row, copies the statement with the values written in as SQL literals, so it runs as is in a SQL console.

![The row menu with Copy query with parameters and Export this query](../../../assets/screenshots/query-log/copy-with-parameters.png)

- `NULL` stays `NULL`. Plain numbers are written as numbers. Everything else is a string in single quotes, with quotes inside doubled (`'O''Brien'`).
- Placeholders inside strings, quoted names, comments and dollar-quoted text are left alone.
- Masked values are copied as `'***'`.

## Export the log

_Added in 0.3.0._

**Export** in the toolbar saves queries to a file in your Downloads folder. Choose what to export:

- **The current view**, with the search and filters you have set. Every matching query is written, not only the rows loaded on screen. Large logs are written in pages, so they never need to fit in memory.
- **The selected query**, also in the row menu as **Export this query**.

![The Export queries dialog with the current view, JSON format and a file name](../../../assets/screenshots/query-log/export-dialog.png)

Each query has these fields: time (UTC, ISO 8601), duration in microseconds, connection, listener, statement, parameters, row count, error and issues. Result rows are not exported. Values masked when captured are masked in the file too.

| Format | Layout |
| --- | --- |
| JSON | One array with an object per query. Parameters are an array, with `null` for `NULL`. Error and issues are objects. |
| CSV | A header row and one line per query, quoted as in RFC 4180, so newlines and commas in SQL are safe. Parameters are a JSON array in one column. |
| Markdown | A section per query with the SQL in a code block, the parameters as a list, and any error or issue. Fits a bug report. |

## Pause and clear

**Pause** stops live updates so the list holds still. Resume to load what arrived in the meantime. If you scroll down, new queries wait behind a button at the top instead of moving the list.

**Clear** empties the view and keeps showing new queries. Stored captures stay on disk. To delete them, use [Settings](/docs/settings/).

The log handles hundreds of thousands of queries. It renders only the rows on screen and loads older ones as you scroll.

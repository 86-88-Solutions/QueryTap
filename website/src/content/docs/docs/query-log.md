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
- The request context, when the SQL carries [tags in a comment](#request-context-from-sql-comments).

![The details of a query on a listener that keeps responses, with the email column masked](../../../assets/screenshots/query-log/response.png)

Values hidden by [masking](/docs/settings/#capture-and-masking) show as `***`. **Copy SQL** copies the stored text. **Only this connection** filters the log to the queries from the same connection. **Explain** opens the query in an editor where you can [run EXPLAIN on it](/docs/explain/).

## Search and filter

- **Search SQL** matches text anywhere in the query, ignoring case.
- Filter by listener, by status (OK or errors), and by minimum duration (10 ms, 100 ms or 1 s).
- **Filter by tag** shows queries with a [request tag](#request-context-from-sql-comments). Type `key` for every query that has the tag, or `key=value` for an exact value.
- **Issues only** shows queries that a rule flagged.

## Request context from SQL comments

_Added in 0.3.0._

Many apps and database drivers append tags to each statement as a trailing block comment, so the database log shows which request ran it. QueryTap reads these tags and shows them under **Request context** in the details. Click a value to filter the log to queries with the same tag.

![The details of a query with its request context: route, action, controller and traceparent](../../../assets/screenshots/query-log/request-context.png)

The format is a list of `key='value'` pairs separated by commas, inside one `/* */` comment. Keys and values are URL-encoded, so a `/` becomes `%2F`, a space `%20` and a quote `%27`:

```sql
SELECT * FROM orders WHERE id = $1
/*controller='orders',action='show',route='%2Forders%2F%3Aid',traceparent='00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01'*/
```

To add tags in your own code, build the list from the current request, encode each key and value, and append the comment to the statement before you send it. Any keys work. These are common:

| Key | Holds |
| --- | --- |
| `route`, `controller`, `action` | Where in the app the request was handled. |
| `framework`, `db_driver` | The framework and driver that built the query. |
| `file`, `line` | The code location that ran the query. |
| `traceparent` | The trace context of the request, to find it in your tracing system. |

Tags do not change how queries are grouped: two queries that differ only in their tags have the same query shape, and [detection rules](/docs/detection-rules/) ignore the comment. [Masking](/docs/settings/#capture-and-masking) applies to tag values. With masking set to all values, they show as `***`, and a value that matches a masking pattern is hidden. Comments in any other format are left alone.

## Copy a query with its parameters

A query sent with bound parameters shows `$1`, `$2` and so on in its SQL. **Copy with parameters** in the details, or **Copy query with parameters** in the menu you get by right-clicking a row, copies the statement with the values written in as SQL literals, so it runs as is in a SQL console.

![The row menu with Copy query with parameters, Explain, Export and Delete this query](../../../assets/screenshots/query-log/copy-with-parameters.png)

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

### Protect an export with a password

_Added in 0.7.0._

Tick **Protect with a password** to save the export as an AES-256 ZIP (WinZip AES) with `.zip` added to the file name. Type a password of at least 12 characters, or choose **Generate** for a random one of 20 characters with no look-alike letters or digits. QueryTap doesn't keep the password, so store it somewhere safe before you close the dialog.

![The Export queries dialog with Protect with a password ticked and a generated password](../../../assets/screenshots/query-log/export-password.png)

To open the file, use an archive tool that reads AES ZIPs: 7-Zip on Windows and Linux, Keka or The Unarchiver on macOS, or `7z x queries.json.zip` on the command line. The Archive Utility built into macOS can't open it.

Each export, with or without a password, writes an entry to the [audit log](/docs/audit-log/) that names the file and says whether it was encrypted. The same option is in the audit log's own export, and the CLI has [`--encrypt`](/docs/ci-mode/#encrypted-output).

## Pause and clear

**Pause** stops live updates so the list holds still. Resume to load what arrived in the meantime. If you scroll down, new queries wait behind a button at the top instead of moving the list.

**Clear** empties the view and keeps showing new queries. Stored captures stay on disk.

## Delete queries

_Added in 0.7.0._

**Delete…** in the toolbar deletes every stored query the current view matches, with its search and filters. **Delete this query** in the row menu deletes one. In Remote mode both are for admins only. A dialog counts the matching queries first and deletes only after you confirm. Their issues, plans and hourly stats go too, and the deleted rows are overwritten on disk. See [Encryption and deletion](/docs/data-protection/#delete-captures) for deleting by time range or listener.

The log handles hundreds of thousands of queries. It renders only the rows on screen and loads older ones as you scroll.

---
title: Detection rules
description: The checks QueryTap runs on captured queries and how to tune them.
---

_Added in 0.1.0. N+1 bursts, transaction, connection and error rules added in 0.3.0._

QueryTap checks every query against a set of rules as it stores it. Matches show as amber flags in the [query log](/docs/query-log/) and are grouped in **Issues**.

## Built-in rules

| Rule | Flags | Default |
| --- | --- | --- |
| Slow query | Queries that take longer than a limit. | 200 ms |
| N+1 pattern | The same `SELECT`, with only its values changed, run many times in a row on one connection. Usually a loop that should be one query. One issue per burst. | 10 repeats within 500 ms |
| `SELECT *` without `LIMIT` | `SELECT *` with no `LIMIT` or `FETCH`. It reads every column of every matching row. | Always |
| Long open transaction | A transaction open past a limit. Flagged once per transaction. | 10 s |
| Unbounded result | A `SELECT` with no `LIMIT` or `FETCH` that returns many rows or a lot of data. | Over 5,000 rows or 4 MB |
| Unknown traffic | Protocol errors QueryTap cannot decode, and traffic it only forwards, such as `COPY` and replication. Flagged once per connection. | Always |
| `UPDATE` or `DELETE` without `WHERE` | A write with no `WHERE`, or a `WHERE` that is always true such as `1 = 1`. It changes every row. | Always |
| `LIKE` with a leading wildcard | A `LIKE` or `ILIKE` pattern that starts with `%` or `_`. An index cannot serve it, so the database scans the table. Patterns passed as bound parameters are not checked. | Always |
| `LIMIT` without `ORDER BY` | A `LIMIT` with no `ORDER BY`. The database returns an arbitrary set of rows. | Always |
| Full scan of a big table | A sequential scan over a big table in the plan of a slow query. Needs [Auto-EXPLAIN](/docs/explain/#auto-explain). | Cost of 500 or more |
| Row estimate far off | A plan step that returned ten times more rows than the database estimated. Needs Auto-EXPLAIN with `EXPLAIN ANALYZE`. | 10 times |
| Idle in transaction | A statement that arrives after the connection sat idle inside a transaction. The transaction held its locks the whole time. | Idle over 5 s |
| Chatty transaction | A transaction that runs many statements. Flagged once per transaction. | 100 statements |
| Connection churn | A client address that opens and closes many short connections. A connection that runs only a few queries before it closes counts as short. | 20 connections of 5 queries or fewer within 10 s |
| Too many connections | A client address that holds many connections open at once. Flagged once until the count drops back under the limit. | 50 per client |
| Error spike | A query that fails again and again, or a listener where many statements fail in a short time. | 10 errors within 10 s |
| Deadlock or lock conflict | Deadlocks (`40P01`), lock timeouts (`55P03`) and serialization failures (`40001`), read from the error code the server returns. | Always |

### Transaction, connection and error rules

These rules use what the proxy sees on each connection, not only the SQL text.

- **Idle in transaction** is flagged on the next statement after the pause, including the `COMMIT` or `ROLLBACK`. A connection that never sends another statement is not flagged.
- **Connection churn** and **Too many connections** count connections per client address, without the port, on each listener. Their issues appear in **Issues** and the query log on a `/* connection */` entry.
- **Error spike** counts failed statements. Counting starts over after each flag, so a long run of failures gives one issue for every group of failures.
- **Deadlock or lock conflict** is flagged on the failed statement.

![The Detection rules settings with the transaction, connection and error rules](../../../assets/screenshots/detection-rules/runtime-rules.png)

![Issues showing connection churn, a chatty and an idle transaction, a deadlock and repeated errors](../../../assets/screenshots/detection-rules/runtime-issues.png)

## Issues

**Issues** groups flagged queries by rule and query shape. A query shape is the query with its values replaced by `?`, so `where id = 7` and `where id = 9` count as one shape.

![The Issues screen with flagged groups, Mute buttons, the re-check range and a muted query](../../../assets/screenshots/detection-rules/issues.png)

Each group shows how many queries matched, when it last happened, and why the latest one was flagged. Pick a rule at the top to see only its groups. **Show queries** opens the query log filtered to that rule and shape.

### N+1 bursts

QueryTap counts queries per connection and query shape. When the same `SELECT` shape starts at least the set number of times, each within the window of the one before, it raises one issue for the whole burst. The issue grows as the burst continues, so it shows how many times the query ran, over how long, and the total time the database spent on it. A pause longer than the window ends the burst, and the next one raises a new issue. Queries on other connections never count toward it, and the rule works the same for every database engine QueryTap supports.

On **Issues**, **Show burst** opens the query log with only the queries from the first to the last of the latest burst. A join, an `IN` list or a batch load replaces the loop with one query.

![The query log showing the 14 queries of one N+1 burst, with the N+1 flag on the query that crossed the threshold](../../../assets/screenshots/detection-rules/n-plus-one-burst.png)

Set **Repeats** and **Within (ms)** under **Settings** and **Detection rules**. They can differ per listener. Muting a query shape and excluding a table stop its bursts from being flagged. A re-check rebuilds bursts from stored queries.

## Tuning

Open **Settings** and choose **Detection rules**. Turn each rule on or off and set its limits. Changes apply to new queries.

![The Detection rules settings with the slow query limit, N+1 repeats and window](../../../assets/screenshots/detection-rules/rules-settings.png)

### Tune rules for one listener

Under **Per listener**, choose a listener and set a rule to **On** or **Off** for it, or give it its own limits. Anything left on **Same as above** follows the global settings, including later changes to them. This suits a staging database where 500 ms is normal but production should flag anything over 100 ms.

![The Per listener settings with a Staging listener and its own slow query limit](../../../assets/screenshots/detection-rules/listener-overrides.png)

### Exclude tables

Under **Excluded tables**, pick a rule and a table name, then choose **Exclude**. The rule skips every query that touches that table, even when the query joins other tables. A name such as `schema_migrations` matches that table in every schema. Use `public.schema_migrations` to match one schema. Excluding only hides one rule, so other rules still check the same query.

### Mute a query

In **Issues**, choose **Mute** on a group to stop flagging that query shape for every rule. It leaves Issues and the query log badges, and new matches are not recorded. The **Muted queries** list at the bottom of Issues shows each muted shape. Choose **Unmute** to bring it back, along with the issues stored before it was muted.

### Check stored queries again

Rule changes apply to new queries. To apply them to queries you already captured, open **Issues**, set a **From** and **To** time under **Check stored queries again**, and choose **Check again**. QueryTap runs the slow query, N+1, `SELECT *`, `UPDATE` or `DELETE` without `WHERE`, `LIKE` and `LIMIT` rules on the queries in that range and replaces their issues. Error spike and deadlock or lock conflict also run again, using the error code stored with each query. Long open transaction, idle in transaction, chatty transaction, connection churn, too many connections, unbounded result and unknown traffic need live connection data that QueryTap does not store, so a re-check keeps what they found.

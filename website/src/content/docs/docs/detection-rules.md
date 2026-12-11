---
title: Detection rules
description: The checks QueryTap runs on captured queries and how to tune them.
---

_Added in 0.1.0._

QueryTap checks every query against a set of rules as it stores it. Matches show as amber flags in the [query log](/docs/query-log/) and are grouped in **Issues**.

## Built-in rules

| Rule | Flags | Default |
| --- | --- | --- |
| Slow query | Queries that take longer than a limit. | 200 ms |
| N+1 pattern | The same `SELECT`, with only its values changed, run many times in a row on one connection. Usually a loop that should be one query. | 10 repeats within 1 s |
| `SELECT *` without `LIMIT` | `SELECT *` with no `LIMIT` or `FETCH`. It reads every column of every matching row. | Always |
| Long open transaction | A transaction open past a limit, or a connection idle inside one past a shorter limit. Flagged once per transaction. | 10 s open, 5 s idle |
| Unbounded result | A `SELECT` with no `LIMIT` or `FETCH` that returns many rows or a lot of data. | Over 5,000 rows or 4 MB |
| Unknown traffic | Protocol errors QueryTap cannot decode, and traffic it only forwards, such as `COPY` and replication. Flagged once per connection. | Always |
| `UPDATE` or `DELETE` without `WHERE` | A write with no `WHERE`, or a `WHERE` that is always true such as `1 = 1`. It changes every row. | Always |
| `LIKE` with a leading wildcard | A `LIKE` or `ILIKE` pattern that starts with `%` or `_`. An index cannot serve it, so the database scans the table. Patterns passed as bound parameters are not checked. | Always |
| `LIMIT` without `ORDER BY` | A `LIMIT` with no `ORDER BY`. The database returns an arbitrary set of rows. | Always |

## Issues

**Issues** groups flagged queries by rule and query shape. A query shape is the query with its values replaced by `?`, so `where id = 7` and `where id = 9` count as one shape.

![The Issues screen with slow query, N+1 and SELECT * groups](../../../assets/screenshots/detection-rules/issues.png)

Each group shows how many queries matched, when it last happened, and why the latest one was flagged. Pick a rule at the top to see only its groups. **Show queries** opens the query log filtered to that rule and shape.

## Tuning

Open **Settings** and choose **Detection rules**. Turn each rule on or off and set its limits. Changes apply to new queries.

![The Detection rules settings with the slow query limit, N+1 repeats and window](../../../assets/screenshots/detection-rules/rules-settings.png)

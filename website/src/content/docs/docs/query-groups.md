---
title: Query groups
description: See every query shape with its call count, total time, mean, p95, rows and errors.
---

_Added in 0.3.0._

**Query groups** adds up the [query log](/docs/query-log/) by query shape. Queries that differ only in their values, such as `select * from orders where id = 1` and `... where id = 2`, count as one shape. Use it to find which statements cost your app the most time, not which single call was slow.

![The Query groups view with one row per query shape, sorted by total time](../../../assets/screenshots/query-groups/query-groups.png)

## Columns

| Column    | Meaning                                                           |
| --------- | ----------------------------------------------------------------- |
| Calls     | How many times the shape ran.                                     |
| Total     | The time all calls took together.                                 |
| Mean      | Total time divided by calls.                                      |
| p95       | The time 95% of calls stayed under. One slow call does not move it. |
| Rows      | Rows returned or affected, summed over all calls.                 |
| Errors    | Calls the database answered with an error.                        |
| Last seen | When the shape last ran.                                          |

Select a column heading to sort by it. Select it again to reverse the order. The list starts with the shapes that took the most total time and shows up to 1,000 of them.

## Filter

Pick a listener to count only its queries. Pick a time range, such as the last hour, to leave out older queries. The list updates as new queries arrive.

## Open the queries

- **Show queries** opens the query log with that shape selected, and the same listener if you picked one.
- **Explain** opens the most recent call of the shape in the [Explain editor](/docs/explain/), where you can change it and run `EXPLAIN` or `EXPLAIN ANALYZE`.

Query groups reads the stored queries, so it works the same for every database engine QueryTap supports, and clearing the log or pruning it with the [storage settings](/docs/settings/#storage-and-retention) empties it too.

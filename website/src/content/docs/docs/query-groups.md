---
title: Query groups
description: See every query shape with its call count, total time, mean, p95, rows and errors.
---

_Added in 0.3.0. Trends, Compare and Group by tag were added in 0.6.0._

**Query groups** adds up the [query log](/docs/query-log/) by query shape. Queries that differ only in their values, such as `select * from orders where id = 1` and `... where id = 2`, count as one shape. Use it to find which statements cost your app the most time, not which single call was slow.

![The Query groups view with one row per query shape, sorted by total time](../../../assets/screenshots/query-groups/query-groups.png)

## Columns

| Column    | Meaning                                                           |
| --------- | ----------------------------------------------------------------- |
| Trend     | Calls as bars and p95 as a line, over the chosen range.           |
| Calls     | How many times the shape ran.                                     |
| Total     | The time all calls took together.                                 |
| Mean      | Total time divided by calls.                                      |
| p95       | The time 95% of calls stayed under. One slow call does not move it. It is within about 3% of the exact value. |
| Rows      | Rows returned or affected, summed over all calls.                 |
| Errors    | Calls the database answered with an error.                        |
| Last seen | When the shape last ran.                                          |

Select a column heading to sort by it. Select it again to reverse the order. The list starts with the shapes that took the most total time and shows up to 1,000 of them.

## Filter

Pick a listener to count only its queries. Pick a time range, such as the last hour, to leave out older queries. The list updates as new queries arrive.

## Trends

The **Trend** column shows each shape over the chosen range in 24 buckets: calls as bars and p95 as a line. Select a shape to open a larger chart with 96 buckets under its row. Hover a bucket to read its time, calls, p95 and total.

![A query shape opened to show its trend chart, with calls as bars and p95 as a line](../../../assets/screenshots/query-groups/trend.png)

## Compare two ranges

Use **Compare** to see which shapes changed, for example after a deploy. The time range you picked becomes the later range, and **All time** switches to the last 24 hours. **Compare with** picks the earlier one:

| Compare with | Earlier range |
| --- | --- |
| Previous period | The same length of time just before the later range. |
| Same time a day before | The later range moved back 24 hours. |
| Same time a week before | The later range moved back 7 days. |
| Before and after a time | Pick a time with **Split at**, such as a deploy. The earlier range ends there and the later range starts there, each as long as the time range you picked. |

Each shape shows its calls, mean, p95 and total in both ranges, with the change in percent. The list starts with the shapes that cost the most **Extra time**: the later mean minus the earlier mean, times the later calls. A shape that only ran in the later range is marked **New** and counts all its time. A shape that only ran in the earlier range is marked **Gone** and counts its old time as negative.

![Compare before and after a deploy time, with new shapes, a slower report query and gone shapes](../../../assets/screenshots/query-groups/compare.png)

## Group by tag

When your queries carry [request tags](/docs/query-log/#request-context-from-sql-comments), **Group by** lists the tag keys seen in the latest 100,000 tagged queries. Pick a key, such as `route`, to see calls, total, mean, p95, errors and the number of shapes for each value of that tag. Use it to find which route, job or service costs the most database time.

![Query groups by the route tag, with one row per route](../../../assets/screenshots/query-groups/group-by-tag.png)

## Open the queries

- **Show queries** opens the query log with that shape selected, and the same listener if you picked one.
- **Explain** opens the most recent call of the shape in the [Explain editor](/docs/explain/), where you can change it and run `EXPLAIN` or `EXPLAIN ANALYZE`.

## Where the numbers come from

QueryTap keeps hourly totals for each shape, next to the stored queries. Query groups, trends and Compare read whole hours from those totals and the part hours at either end of the range from the stored queries. That keeps the view fast on a large capture file, and the totals stay after [retention](/docs/settings/#storage-and-retention) removes the queries. **All time** covers as far back as **Keep hourly stats for** in the storage settings, 90 days by default. Group by tag reads the stored queries, so it only reaches back as far as **Keep queries for**.

**Delete all captures** clears the hourly totals too. Query groups works the same for every database engine QueryTap supports.

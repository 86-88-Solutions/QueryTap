---
title: Timeline
description: See what each connection did and when, with transactions, lock waits and plan changes on one time axis.
---

_Added in 0.6.0._

**Timeline** draws the captured queries on a time axis, one lane per connection. Use it to see how a request's queries line up, where a transaction sat idle, and which session held a lock that another one waited on.

![The Timeline with one lane per connection, read and write bars, transaction bands and a lock wait arrow](../../../assets/screenshots/timeline/timeline.png)

## What it shows

- **Lanes.** One lane for each connection open in the range, labelled with its id, user and application name.
- **Bars.** Each query is a bar that starts when the query started and is as wide as its duration. Reads are green, writes amber, transaction control (`BEGIN`, `COMMIT`, `ROLLBACK`) grey, and errors red. A red triangle marks a query that raised an [issue](/docs/detection-rules/).
- **Transactions.** An amber band runs from `BEGIN` or `START TRANSACTION` to `COMMIT`, and a red band ends in `ROLLBACK`. The gaps between bars inside a band are time the connection spent idle in a transaction. A transaction that is still open at the end of the range runs to the edge.
- **Lock waits.** A red arrow points from a waiting query to the lane of the session that blocked it. These come from [Blocked by another session](/docs/explain/#blocked-by-another-session) issues, so they need Auto-EXPLAIN on the listener, and the blocking session has to be a captured connection.
- **Top track.** A diamond for each plan that [Auto-EXPLAIN](/docs/explain/#auto-explain) recorded, red when the plan got worse, and a tick for each issue.

Hover a bar or marker to see its details. Click it to open the query beside the timeline, with **Explain** and links to the connection's queries and its request tags.

## Move around

| Action | How |
| --- | --- |
| Zoom in or out | Ctrl or ⌘ and scroll, the + and − keys, or **Zoom in** and **Zoom out** |
| Pan | Drag, scroll, or the arrow keys |
| Show the whole range | **Fit range** |
| Load new queries | **Reload** |

You can zoom from 24 hours down to 1 ms.

## Filter

Pick a listener and a range from the last 5 minutes to the last 24 hours. Narrow the lanes by **User**, **Application** or **Tag**. A tag filter takes `key` or `key=value`, as in the [query log](/docs/query-log/#request-context-from-sql-comments).

The timeline holds up to 200,000 queries. When a range has more, it shows the newest and says so above the chart.

## Remote mode

The timeline works in [Remote mode](/docs/remote-mode/) for every role. Viewers see marker details masked with the server's rules.

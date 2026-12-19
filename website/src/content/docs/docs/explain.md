---
title: Explain a query
description: Edit a query from the log and see how the database runs it with EXPLAIN and EXPLAIN ANALYZE.
---

_Added in 0.3.0. Self time, buffers, plan compare and more plan findings were added in 0.6.0._

Open any query in the [query log](/docs/query-log/), change it, and ask the database for its plan. QueryTap runs `EXPLAIN` or `EXPLAIN ANALYZE` on the listener's upstream database and shows the plan as a tree.

## Open the editor

Select a query and choose **Explain** in its details, or right-click the row and choose **Explain this query**. The editor opens with the statement as the database ran it. Bound parameters are filled in, the same way as in **Copy with parameters**. Values hidden by [masking](/docs/settings/#capture-and-masking) stay masked, so unmask them before you read the plan if the values matter.

![The explain editor with a query, the login fields and the plan tree](../../../assets/screenshots/explain/explain.png)

Edit the statement freely. Each run takes one statement.

## Log in

QueryTap does not keep database passwords, so the editor asks for a user, a database and a password. The user and database come from the captured connection. The password stays in memory until you close the app and is never written to disk. The editor connects straight to the listener's upstream host and uses the listener's [upstream TLS](/docs/upstream-tls/) settings.

## Explain and Explain analyze

- **Explain** shows the plan the database would use. The statement does not run.
- **Explain analyze** runs the statement and adds the real row counts and timings to each step, plus the planning and execution time. It stops after 30 seconds.

Each step shows its estimated cost and rows. With **Explain analyze** it also shows the actual rows, loops and time. QueryTap marks a sequential scan that reads a big table, and a step that returned ten times more rows than the database estimated. A scan counts as big at a planner cost of 500, which is roughly 25,000 rows, or when it returns 10,000 rows or more.

## Where the time goes

_Added in 0.6.0._

With **Explain analyze**, each step shows its self time: its own time without the time of the steps under it. A bar and a percent show its share of the execution time. The step with the most self time gets a **Slowest node** pill, and the path from the top of the plan down to it is drawn in amber, so you can follow it through a deep plan.

![An analyzed plan with self time per step, the slowest node and the path to it in amber](../../../assets/screenshots/explain/self-time.png)

Next to the actual rows, each step shows how far off the estimate was, such as `120× under` or `4.0× over`. A big miss often means stale statistics.

Self time works for PostgreSQL, MySQL and MariaDB plans, and for plans stored before 0.6.0.

### Buffers and I/O timing

On PostgreSQL listeners, tick **Buffers and I/O timing** before **Explain analyze** to add `BUFFERS` to the run. Each step then shows the blocks it found in the cache (hit), read from disk (read), dirtied and wrote, its temp blocks, and the time spent reading and writing. I/O times only show when the server has `track_io_timing` on.

### Plan findings

Above the tree, QueryTap lists what looks wasteful in the plan. Select a finding to jump to its step, which carries a pill with the same name. Hover the pill to read the details.

| Finding | Engine | Flags |
| --- | --- | --- |
| Full scan of a big table | All | A sequential scan over a big table. |
| Rows underestimated | All | A step that returned ten times more rows than estimated. |
| Sort spilled to disk | PostgreSQL | A sort that did not fit in `work_mem` and wrote to disk. |
| Hash split into batches | PostgreSQL | A hash that did not fit in `work_mem` and wrote batches to temp files. |
| Inner side ran many times | PostgreSQL | A nested loop whose inner side ran 10,000 times or more. |
| Filter drops most rows | PostgreSQL | An index scan that reads 1,000 rows or more and whose filter drops 90% or more of them. Adding the filter columns to the index helps. |
| Workers not launched | PostgreSQL | Parallel workers that were planned but not started because the server ran out of worker slots. |
| Subquery runs per row | PostgreSQL | A subquery that ran 1,000 times or more, once per outer row. |
| Filesort | MySQL, MariaDB | A sort of 1,000 rows or more that an index in the right order would avoid. |
| Temporary table | MySQL, MariaDB | An internal temporary table for 1,000 rows or more, often from `GROUP BY` or `DISTINCT`. |
| Join without an index | MySQL, MariaDB | A join that reads a table in full for its matches. |

When auto-EXPLAIN is on with a login, a full scan finding can say instead which existing index already covers the filter columns. See [Indexes](/docs/indexes/).

### Copy and compare

**Copy as text** copies the plan as an indented tree with cost, rows, times, self time, buffers and findings, ready to paste into a ticket. **Copy as JSON** copies the plan as QueryTap stores it.

When the query shape has [plan history](#plan-history), **Compare with a past plan…** lists its past plans. Pick one to see it next to the plan you ran, each with its execution time and cost.

![The plan you ran next to a past plan of the same query shape](../../../assets/screenshots/explain/compare.png)

## Statements that write

**Explain analyze** executes the statement. For `INSERT`, `UPDATE`, `DELETE`, `MERGE`, `SELECT ... INTO` and queries with a data-changing `WITH`, the editor shows a warning and keeps **Explain analyze** disabled until you tick the confirmation. The statement then runs inside a transaction that QueryTap always rolls back, so your rows stay as they were. A rollback does not undo everything. Sequence values stay used, locks last until the rollback, and functions with outside effects, such as sending a notification, still act.

Plain **Explain** never runs the statement, so it needs no confirmation. Read-only statements run in a read-only transaction.

## Auto-EXPLAIN

QueryTap can run `EXPLAIN` for you when the [slow query rule](/docs/detection-rules/) flags a query. It is off until you turn it on for a listener, because it logs in to your database and runs extra statements.

Open **Settings > Auto-EXPLAIN**, pick a listener and tick **Run EXPLAIN on slow queries**. Enter the user, the database and the password to log in with. The password goes into your OS keychain, not into the capture file. Leave the password empty on a later save to keep the one in the keychain.

![The Auto-EXPLAIN settings for a listener](../../../assets/screenshots/explain/auto-explain-settings.png)

When a slow query is captured, QueryTap:

- Runs `EXPLAIN` once per query shape and listener every ten minutes, one at a time, so a slow query that repeats does not flood the database. Parameters are filled in the way **Copy with parameters** does.
- Keeps the plan with the query. Open the query in the [query log](/docs/query-log/) to see it under **Plan**.
- Adds an issue for each finding. **Full scan of a big table** flags a sequential scan over a big table, even when its filter keeps few rows. **Row estimate far off** flags a step that returned ten times more rows than the database estimated. Estimates only show up in `EXPLAIN ANALYZE`, so without it only full scans are found.

![A slow query with its plan and two findings](../../../assets/screenshots/explain/auto-explain-plan.png)

Auto-EXPLAIN never changes your data. Statements that write get the estimated plan only, and never run. **Also run EXPLAIN ANALYZE on SELECT statements** is off by default. It adds real timings and row counts, runs the query a second time in a read-only transaction, and stops after 30 seconds. On PostgreSQL, **Record buffers and I/O timing** under it adds [buffers](#buffers-and-io-timing) to each recorded plan.

The [plan findings](#plan-findings) other than full scans and row estimates are filed under the **Wasteful plan step** rule. Muting a query or excluding a table in [tuning](/docs/detection-rules/#tuning) hides its findings like any other issue.

### Index suggestions

When the big sequential scan has a filter on plain columns of the scanned table, the **Full scan of a big table** issue ends with a suggested statement such as `CREATE INDEX ON orders (status, customer_id);`. Copy it from the issue and run it yourself once you have checked it. The [Indexes](/docs/indexes/) view collects the suggestions from all plans, per table.

![A full scan issue with a suggested index](../../../assets/screenshots/explain/index-suggestion.png)

- Columns compared for equality (`=`, `IN`, `IS NULL`) come first, then one range column (`<`, `>`, `<=`, `>=`, `BETWEEN`). A suggestion has three columns at most.
- Filters that are only `OR` conditions, functions or expressions on a column (`lower(email) = ...`), and `LIKE` patterns are skipped, because a plain index would not serve them.
- Columns that an index scan elsewhere in the same plan already reaches are left out.
- Join columns, `ORDER BY` columns under a `LIMIT`, and `GROUP BY` columns count too, so a full scan without a filter can still get a suggestion.

The suggestion is a hint from one plan. It does not know how often the table is written to. With an auto-EXPLAIN login, QueryTap checks the table's existing indexes and drops a suggestion that one of them already covers. QueryTap never creates an index.

### Plan history

Auto-EXPLAIN keeps up to 20 plans for each query shape on a listener and drops the oldest first. Plans go when your [retention settings](/docs/settings/#storage-and-retention) prune the queries they belong to. Open a query and look under **Plan history** to see past plans with their time and total cost. Tick two plans to see the older and the newer one side by side.

![Plan history for a query with three plans, the newest marked worse, and the older and newer plan side by side](../../../assets/screenshots/explain/plan-history.png)

### Plan got worse

When a new plan for a query shape is worse than the one before it, QueryTap raises a **Plan got worse** issue. A plan counts as worse when:

- its total cost is at least twice as high, and at least 100 higher, or
- a table that was read with an index scan, index only scan or bitmap heap scan is now read with a sequential scan.

The issue says which of the two happened. Mute the query or exclude the table in [tuning](/docs/detection-rules/#tuning), as with any other rule.

### Blocked by another session

When a query keeps running past the [slow query](/docs/detection-rules/) limit, QueryTap uses the Auto-EXPLAIN login to ask the database whether another session blocks it. If one does, the query gets a **Blocked by another session** issue. The issue shows the lock mode, the table, how long the query waited, the waiting query and the blocking query. When the blocking session is one of your captured connections, the issue shows its latest captured query and a button that lists that connection's queries.

![A blocked update with the Blocked by another session issue, the waiting and blocking queries, and a button to show the blocking session's queries](../../../assets/screenshots/explain/blocked-by-session.png)

- Queries from other sessions get the listener's [masking](/docs/settings/#capture-and-masking).
- QueryTap only reads from the database. It never cancels or ends a session.
- Nothing runs unless Auto-EXPLAIN is on for the listener.
- To see the query text of other sessions, the login needs permission to read their activity, for example the `pg_read_all_stats` role on PostgreSQL or the `PROCESS` privilege on MySQL and MariaDB. Without it, the issue shows the blocker without its text.
- A listener checks each connection at most once every 10 seconds, and runs one lookup at a time.

## MySQL and MariaDB

_Added in 0.4.0._

The editor, Auto-EXPLAIN, index suggestions, plan history and the blocked session check work on [MySQL and MariaDB listeners](/docs/mysql/) too. QueryTap runs `EXPLAIN FORMAT=JSON` and shows the plan in the same tree.

- **Explain analyze** runs `EXPLAIN ANALYZE` on MySQL 8.3 or newer and `ANALYZE` on MariaDB. Older MySQL servers show the estimated plan only.
- Each step shows the rows it read as **Rows examined**, next to the rows it returned. A full table scan counts as big when it reads 10,000 rows or more, even when its filter keeps few rows.
- Index suggestions use MySQL syntax, which needs an index name, such as `CREATE INDEX idx_orders_status ON orders (status);`. Names that need quoting get backticks.
- MariaDB reports very small costs, so **Plan got worse** fires on MariaDB mostly when a table that was read through an index is now scanned in full.
- The blocked session check reads `performance_schema` on MySQL and `information_schema` on MariaDB. The login needs the `PROCESS` privilege. MariaDB refreshes its lock tables every 100 ms, so very short waits do not show up.

## Limits

Statements that the database cannot explain, such as `CREATE TABLE`, return the database's error message in the editor.

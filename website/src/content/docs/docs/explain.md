---
title: Explain a query
description: Edit a query from the log and see how the database runs it with EXPLAIN and EXPLAIN ANALYZE.
---

_Added in 0.3.0._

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

Each step shows its estimated cost and rows. With **Explain analyze** it also shows the actual rows, loops and time, with a bar for its share of the total time. QueryTap marks a sequential scan that reads a big table, and a step that returned ten times more rows than the database estimated. A scan counts as big at a planner cost of 500, which is roughly 25,000 rows, or when it returns 10,000 rows or more.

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

Auto-EXPLAIN never changes your data. Statements that write get the estimated plan only, and never run. **Also run EXPLAIN ANALYZE on SELECT statements** is off by default. It adds real timings and row counts, runs the query a second time in a read-only transaction, and stops after 30 seconds. Muting a query or excluding a table in [tuning](/docs/detection-rules/#tuning) hides its findings like any other issue.

### Index suggestions

When the big sequential scan has a filter on plain columns of the scanned table, the **Full scan of a big table** issue ends with a suggested statement such as `CREATE INDEX ON orders (status, customer_id);`. Copy it from the issue and run it yourself once you have checked it.

![A full scan issue with a suggested index](../../../assets/screenshots/explain/index-suggestion.png)

- Columns compared for equality (`=`, `IN`, `IS NULL`) come first, then one range column (`<`, `>`, `<=`, `>=`, `BETWEEN`). A suggestion has three columns at most.
- Filters that are only `OR` conditions, functions or expressions on a column (`lower(email) = ...`), and `LIKE` patterns are skipped, because a plain index would not serve them.
- Columns that an index scan elsewhere in the same plan already reaches are left out.

The suggestion is a hint from one plan. It does not know your other queries, how often the table is written to, or which indexes exist but were not used. QueryTap never creates an index.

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
- A listener checks each connection at most once a minute, and runs one lookup at a time.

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

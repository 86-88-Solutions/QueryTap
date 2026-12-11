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

Each step shows its estimated cost and rows. With **Explain analyze** it also shows the actual rows, loops and time, with a bar for its share of the total time. QueryTap marks a sequential scan over an estimated 10,000 rows or more, and a step that returned ten times more rows than the database estimated.

## Statements that write

**Explain analyze** executes the statement. For `INSERT`, `UPDATE`, `DELETE`, `MERGE`, `SELECT ... INTO` and queries with a data-changing `WITH`, the editor shows a warning and keeps **Explain analyze** disabled until you tick the confirmation. The statement then runs inside a transaction that QueryTap always rolls back, so your rows stay as they were. A rollback does not undo everything. Sequence values stay used, locks last until the rollback, and functions with outside effects, such as sending a notification, still act.

Plain **Explain** never runs the statement, so it needs no confirmation. Read-only statements run in a read-only transaction.

## Limits

PostgreSQL only for now. Statements that PostgreSQL cannot explain, such as `CREATE TABLE`, return the database's error message in the editor.

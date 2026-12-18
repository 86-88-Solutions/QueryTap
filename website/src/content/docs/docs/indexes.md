---
title: Indexes
description: Index suggestions from your query plans, grouped by table, checked against the indexes you already have.
---

_Added in 0.6.0._

**Indexes** collects the [index suggestions](/docs/explain/#index-suggestions) from the plans QueryTap kept for a listener and lists them per table. Each suggestion shows the query shapes it helps and how much time they took, so you can start with the index that saves the most.

![The Indexes view with a suggestion for the orders table, the shapes it helps, and the planner cost with a hypothetical index](../../../assets/screenshots/indexes/indexes.png)

QueryTap shows the `CREATE INDEX` statement and never creates an index. Choose **Copy** and run it yourself once you have checked it.

## What it shows

Pick a listener at the top. For each table, a suggestion shows:

- The `CREATE INDEX` statement.
- How many query shapes it helps, with their calls and total time. Select a shape to open it in the query log.
- An existing index that starts with the same column but does not cover the others, when there is one.
- The planner cost before and after, when the [what-if check](#what-if-check-with-hypopg) ran.

Suggestions come from the plans of [Explain](/docs/explain/) and [Auto-EXPLAIN](/docs/explain/#auto-explain). QueryTap looks at the columns a scan filters on, join keys, `ORDER BY` columns under a `LIMIT`, and `GROUP BY` columns. Choose **Reload** after new plans come in.

## How suggestions merge

Two suggestions on the same table that start with the same column merge into one index with up to 4 columns. For example, `orders (customer_id)` and `orders (customer_id, created_at)` from two query shapes become one suggestion that helps both.

## Check the existing indexes

When [Auto-EXPLAIN](/docs/explain/#auto-explain) is on for the listener with a saved login, QueryTap uses that login to read the table's indexes: `pg_index` on PostgreSQL, `information_schema.STATISTICS` on MySQL and MariaDB. A suggestion that an existing index already covers is hidden, and the view says how many were hidden. The plan finding for that scan then names the index that covers it.

Without an Auto-EXPLAIN login, the view says the existing indexes were not checked and links to the setting.

## What-if check with HypoPG

On PostgreSQL, QueryTap can ask the planner how each suggestion would change the cost before you create it. It needs the [HypoPG](https://github.com/HypoPG/hypopg) extension in the target database and an Auto-EXPLAIN login. Installing the extension needs a superuser:

```sql
CREATE EXTENSION hypopg;
```

With HypoPG installed, QueryTap creates each suggestion as a hypothetical index in the Auto-EXPLAIN login's session and plans each query shape it helps again with plain `EXPLAIN`. The view shows:

- The planner cost before and after for the suggestion, with the change in percent.
- The cost before and after for each query shape, and a note when the plan does not use the index.

The check never creates a real index and never runs your queries. The session is read only, each plan stops after 10 seconds, and the hypothetical indexes are removed before the session ends. QueryTap checks up to 20 suggestions per listener, the ones that help the slowest shapes first.

Without HypoPG, the view shows the `CREATE EXTENSION` statement as a way to add it.

## Remote mode

The view works in [Remote mode](/docs/remote-mode/) for every role. Viewers see query text masked with the server's rules.

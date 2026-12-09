---
title: Detection rules
description: The checks QueryTap runs on captured traffic and how to tune them.
---

:::note[Planned]
The rule set and defaults below are the current plan and will change as the code lands.
:::

QueryTap checks every captured statement against a set of rules. Matches show up in **Issues** and, if you turn on notifications, in the tray.

## Built-in rules

| Rule | Flags | Default threshold |
| --- | --- | --- |
| Slow query | Statements slower than a threshold. | 200 ms |
| N+1 burst | The same query shape repeated on one connection in a short window. | 10 repeats in 250 ms |
| `UPDATE` or `DELETE` without `WHERE` | Writes with no `WHERE` clause, or `WHERE 1=1`. | Always |
| Long open transaction | Transactions open or idle in transaction past a limit. | Open 10 s, idle 5 s |
| Unbounded result | `SELECT` without `LIMIT` that returns many rows or bytes. | 5,000 rows or 4 MB |
| Leading wildcard `LIKE` | `LIKE` or `ILIKE` patterns that start with `%` or `_`. | Tables over 10,000 rows |
| `LIMIT` without `ORDER BY` | Paging without a stable order. | Always |
| `SELECT *` | Selecting every column instead of naming them. | Always |
| Unknown or passthrough traffic | Decoder errors, or protocols QueryTap forwards without parsing, such as `COPY` or replication. | First error |

## Tuning

- Turn each rule on or off and change its severity.
- Set thresholds for all listeners, or override them per listener.
- Mute a single query fingerprint from **Issues**.
- Exclude tables from a rule, such as `schema_migrations`.

Changes apply to new traffic. To re-check stored captures, pick a time range in **Issues** and run the rules again.

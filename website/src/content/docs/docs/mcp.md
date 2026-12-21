---
title: MCP server
description: Let AI assistants and editors read QueryTap's issues, query stats and plans over the Model Context Protocol, read-only and masked.
---

_Added in 0.5.0._

QueryTap serves a read-only [Model Context Protocol](https://modelcontextprotocol.io) server, so an AI assistant or editor can look at what QueryTap captured and help you fix it. It runs in the desktop app, off by default, and on every [QueryTap server](/docs/server/).

No tool changes anything. Every value in SQL, parameters and plans is masked the way a [viewer](/docs/server/#tokens-and-roles) sees it, whatever role the caller has, and text search only matches masked text.

## Tools

| Tool | Returns |
| --- | --- |
| `list_listeners` | The listeners: name, engine, where apps connect, the database, whether each one runs and its open connections. |
| `list_issues` | What the [detection rules](/docs/detection-rules/) found, one group per rule and query shape. |
| `query_stats` | Time spent per query shape, busiest first: calls, total, mean and 95th percentile. |
| `search_queries` | Captured queries, newest first, with duration, rows, errors and issues. Filter by text, listener, rule, query shape or a minimum duration. |
| `get_query` | One query in full: SQL, parameters, the first result rows if captured, and its issues. |
| `get_plan` | A query's saved plan, from auto-EXPLAIN or a manual EXPLAIN, with findings, index suggestions and plan history. |
| `query_trends` | Calls, total time and p95 per time bucket for the busiest query shapes, or for one shape, over the last `sinceMinutes` (default 24 hours). Added in 0.6.0. |
| `compare_ranges` | Each query shape in two time ranges, the biggest regression first: calls, mean, p95 and total in both, the change in mean, the extra time, and whether the shape is new or gone. Give `minutes` to compare the last N minutes with the N before, or four ISO 8601 times (`beforeFrom`, `beforeTo`, `afterFrom`, `afterTo`). `slowerOnly` keeps the shapes that got slower. Added in 0.6.0. |
| `index_suggestions` | The [index suggestions](/docs/indexes/) for a listener by table, with the shapes each one helps, overlapping and covering indexes, and the HypoPG cost when it was checked. Added in 0.6.0. |
| `replay_results` | The latest [replay](/docs/replay/): progress, target, who started it, skips by reason, and per shape the captured and replayed mean time, errors and row count changes. Added in 0.6.0. |

Questions to try:

- "What are the slowest queries in QueryTap, and how would you fix them?"
- "Which queries got slower since yesterday's deploy?" uses `compare_ranges`.
- "What indexes should I add?" uses `index_suggestions`.
- "How did the replay go?" uses `replay_results`.

## In the desktop app

1. Open **Settings > MCP** and tick **Serve MCP on this computer**.
2. Press **Create token** and copy the token. QueryTap shows it only once and keeps only its hash. **Replace token** stops the old one.
3. Add an HTTP MCP server in your assistant with the URL shown, `http://127.0.0.1:7421/mcp` by default, and the header `Authorization: Bearer <token>`.

![Settings > MCP with the server on, a new token and the URL to add in an assistant](../../../assets/screenshots/mcp/settings.png)

The server listens on 127.0.0.1 only, so nothing outside your computer can reach it, and it refuses requests from web pages. Change the port in the same section if 7421 is taken. **Settings > MCP** shows in Local mode only.

Since 0.7.0, each tool call, each new token and each request with a wrong token goes to the app's [audit log](/docs/audit-log/). The MCP server keeps answering while the app is [locked](/docs/app-lock/).

## On a server

querytapd serves the same tools at `https://<server>:7420/v1/mcp`. Use any [API token](/docs/server/#tokens-and-roles), such as a viewer token made for the assistant:

```sh
querytapd token create --name assistant --role viewer
```

Each tool call goes to the server's [audit log](/docs/server/#audit-log). To turn it off, set `[api] mcp = false` or `QUERYTAP_API_MCP=off`.

## Example client config

Most assistants take a JSON entry like this one. Check your assistant's docs for where it goes.

```json
{
  "mcpServers": {
    "querytap": {
      "type": "http",
      "url": "http://127.0.0.1:7421/mcp",
      "headers": { "Authorization": "Bearer qtm_…" }
    }
  }
}
```

QueryTap speaks MCP over Streamable HTTP, protocol version 2026-07-28, and accepts clients that start with `initialize` on versions 2025-11-25, 2025-06-18 and 2025-03-26.

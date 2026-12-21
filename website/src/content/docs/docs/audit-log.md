---
title: Audit log
description: The hash-chained record of sensitive actions in the desktop app and on a server, with filters, Verify and export.
---

_Added in 0.7.0. Servers have kept an audit log since 0.5.0._

QueryTap records sensitive actions in an audit log inside the [encrypted store](/docs/data-protection/). Each entry holds a SHA-256 hash of its own fields and the hash of the entry before it, so editing or removing an entry outside QueryTap breaks the chain from that point.

![The Audit log settings with Verify, the action filter, Export and a list of entries](../../../assets/screenshots/audit-log/audit-log.png)

## Read the log

Open **Settings > Audit log**. Entries are newest first, with the time, the action, who did it and a detail line. **Action** filters by family, such as `listener` or `lock`. **Show older** loads more.

In the desktop app, **By** is always `app`. In [Remote mode](/docs/remote-mode/), admins see the server's log instead, where **By** names the token or the signed-in person and the address they came from. Other roles don't see the page.

## What it records

| Action | When |
| --- | --- |
| `listener.add`, `listener.edit`, `listener.delete` | A listener is added, changed or deleted. |
| `masking.change` | The masking mode or rules are saved. |
| `masking.apply` | The rules are applied to stored captures, with the counts. |
| `retention.change` | A retention, size cap or compaction setting changes. |
| `captures.prune` | **Clean up now** runs, with the number of queries removed. |
| `captures.delete`, `captures.delete_all` | Captures are deleted, with the count and the scope. The search text of a deleted view is not written down. |
| `captures.compact` | **Compact now** runs. |
| `store.wipe` | All data is wiped. This entry starts the new store's log. |
| `export` | A query log or audit log export, with its format, the file and whether it was encrypted. |
| `replay.start` | A [replay](/docs/replay/) starts, with the target. |
| `ask_ai.send` | An [Ask AI](/docs/ask-ai/) request is sent, with the topic, the provider, the model and the bytes sent. |
| `mcp.token_create`, `mcp.call`, `mcp.denied` | An [MCP](/docs/mcp/) token is made, a tool is called, or a request with a wrong token is refused. |
| `remote.connect`, `remote.disconnect`, `remote.sign_in`, `remote.sign_out` | Remote mode connects to or leaves a server, or you sign in or out. |
| `lock.enable`, `lock.disable`, `lock.change`, `lock.options`, `lock.lock`, `lock.unlock`, `lock.unlock_failed`, `lock.change_failed` | [App lock](/docs/app-lock/) changes, locks, unlocks and wrong passphrases. |

Entries never hold passwords, keys or the SQL of captured queries.

## Verify the chain

**Verify** recomputes every hash from the oldest entry to the newest. "Chain intact" means no entry was changed or removed. Otherwise QueryTap names the first entry where the chain breaks and marks it in the list. That entry, or one before it, was changed or removed outside QueryTap.

Retention removes the oldest entries, so the chain starts at the oldest entry still kept. Entries written by a server before 0.7.0 have no hash. Verify counts them apart and skips them.

## Export

Choose **CSV** or **JSON** under **Export as** and choose **Export**. The file goes to your Downloads folder. Tick **Protect with a password** to save it as an AES-256 ZIP, as with a [query log export](/docs/query-log/#protect-an-export-with-a-password). The export itself is recorded as an `export` entry.

## How long entries stay

**Keep audit log for** in **Settings > Storage and retention** sets how long entries stay: 90 days, 1 year (the default), 2 years or until deleted. Capture retention and **Delete all captures…** don't touch the audit log. Only [Wipe all data](/docs/data-protection/#wipe-all-data) empties it.

A server uses the same chain and the same setting. See [Audit log](/docs/server/#audit-log) on the server page.

---
title: Ask AI
description: Ask a language model about a query, an index suggestion, a stretch of the timeline or a replay result, with an API key or a local runner.
---

_Added in 0.3.0. Index suggestions, the timeline and replay results were added in 0.7.0._

Ask AI sends a query, its plan and its findings to a language model and shows an explanation and a suggested fix in a side panel. It runs only when you press the button. Nothing is sent in the background, and it stays off until you save a provider.

![The Ask AI settings with a local runner, a model and a Test connection button](../../../assets/screenshots/ask-ai/settings.png)

## Set up a provider

Open **Settings > Ask AI** and pick one of three kinds.

- **Anthropic.** Enter an API key. The default model is `claude-sonnet-5-5`, and you can change it.
- **OpenAI-compatible host.** Enter a base URL, an API key and a model. QueryTap calls `POST {base URL}/chat/completions`. Presets fill in the base URL for OpenRouter, Hugging Face router, EUrouter, Groq, Together, Mistral and OpenAI. Choose **Custom** for any other host that speaks the same API.
- **Local runner.** No key. Presets cover Ollama (`http://localhost:11434/v1`), LM Studio (`http://localhost:1234/v1`) and the llama.cpp server (`http://localhost:8080/v1`). **List models** asks the runner for the models it has, so you can pick one.

**Test connection** sends a tiny request to check the URL, the key and the model. **Save** keeps the provider. The Ask AI buttons stay disabled, with a link to this page in Settings, until a provider is saved.

Signing in with a chat subscription account is not supported. Third-party apps cannot use those, so use an API key or a local runner.

## Where the API key lives

The key is stored in your operating system's keychain and nowhere else. It is never written to QueryTap's database or settings, and there is no fallback.

| System  | Keychain                                         |
| ------- | ------------------------------------------------ |
| macOS   | Keychain                                         |
| Windows | Credential Manager                               |
| Linux   | Secret Service, for example GNOME Keyring or KWallet |

If no keychain is available, for example on Linux with no Secret Service running, Settings says so and QueryTap does not save the key. Install and start one, then save again. A local runner needs no key, so it works without a keychain.

## Ask about a query, a plan or an issue

Choose **Ask AI** in the details of a query in the [query log](/docs/query-log/), under a plan in the [explain editor](/docs/explain/), or on a row in **Issues**. The answer opens in a panel on the right. It says what the query does, why it is slow or flagged, and suggests a fix. SQL in the answer is shown in a block with a **Copy** button.

![The Ask AI panel with an explanation of a slow query and a suggested index](../../../assets/screenshots/ask-ai/answer.png)

AI answers can be wrong. Check a suggested change before you run it.

## Ask about indexes, the timeline and replay

_Added in 0.7.0._

| Button | Where | Asks about |
| --- | --- | --- |
| **Ask AI about this index** | Next to a suggestion in [Indexes](/docs/indexes/) | Whether the suggested index is worth adding, given the table, the columns and any existing index that overlaps or covers it. |
| **Ask AI about this window** | The [Timeline](/docs/timeline/) toolbar | What went wrong in the window on screen: the query and error counts, the query shapes by total time, the slowest queries and the lock waits. |
| **Ask AI about this lock wait** | The details of a bar that waited on a lock in the Timeline | Why the query waited: the waiting query and the statements the blocking connection ran before the wait ended. |
| **Ask AI why queries got slower or failed** | The result of a [replay](/docs/replay/) | The query shapes that got slower or started failing, worst first, with the plan as captured and the plan from the target listener when they are stored. |

QueryTap keeps the facts for each of these within about 4,000 tokens, so a busy window or a large replay can't exceed the model's limit. When there is more, the request says how many items it left out.

## What gets sent

Before the first send in each run of the app, QueryTap shows you exactly what will be sent and waits for you to confirm. Since 0.7.0 the preview includes **Request body, byte for byte**: the request body as it goes to your provider, and QueryTap sends those same bytes. For a query, the request holds:

- The SQL as QueryTap stored it, with the [masking](/docs/settings/#capture-and-masking) you set already applied.
- Parameter values, only when they were captured and masking is on. With masking off, parameters are not sent at all.
- The stored plan or the plan in the explain editor, when there is one.
- The findings of the detection rules for the query or issue.
- The duration and the row count.
- The database, and its version when a plan carries one, such as `MySQL 8.4.7` or `MariaDB 11.8.2`, so the answer uses that database's syntax. MySQL parameters are listed as `? #1`, `? #2` and so on.

For the other topics, the request holds the facts listed in the table above, taken from the store with the same masking. QueryTap sends nothing else. It does not send your connection details, your database login or response rows. With a local runner the request never leaves your machine.

Each send writes an `ask_ai.send` entry to the [audit log](/docs/audit-log/) with the topic, the provider, the model and the number of bytes sent.

## Team key on a server

_Added in 0.5.0._

In [Remote mode](/docs/remote-mode/), Ask AI works on the server's captures. The server builds the request from its own store, masked the same way for [viewers](/docs/server/#tokens-and-roles) as everything else they see.

If you set up your own provider, the app sends the request with it, as in Local mode. If you haven't, and the server's admin set up a [team key](/docs/server/#ask-ai-team-key), the server sends it with that key instead. **Settings > Ask AI** then shows a **Team key** section with the model and how many of today's questions you've used. Each person gets the server's daily limit, 50 by default, and each question goes to the server's audit log. On a server, asking about a replay result needs the operator role, as replay does.

![The Team key section in Settings > Ask AI, showing the server's model and today's use](../../../assets/screenshots/ask-ai/team-key.png)

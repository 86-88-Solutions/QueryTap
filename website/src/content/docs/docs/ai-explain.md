---
title: AI explain
description: Optional plain-language explanations of query plans, and exactly what data they send.
---

:::caution[Planned]
Not in QueryTap yet. This page describes planned behaviour for a later release and will change as the code lands.
:::

AI explain turns a query plan into a short explanation with suggestions, such as a missing index. It is optional.

## Off by default

AI explain does nothing until you:

1. Add a provider in **Settings → AI assistant**.
2. Turn it on for a specific listener.

## Providers

- Anthropic
- OpenAI
- Any local OpenAI-compatible server, such as Ollama

API keys are stored in the OS keychain, never in a plain file.

## What gets sent

| Sent | Never sent |
| --- | --- |
| Query text, with literals masked | Result rows |
| The query plan | Connection strings or passwords |
| The schema of the tables in the query | Other captured traffic |

Before the first request for a listener, QueryTap shows you the exact payload so you can check it.

With a local provider, nothing leaves your computer.

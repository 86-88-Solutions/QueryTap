---
title: Settings
description: An overview of QueryTap's settings sections.
---

:::note[Planned]
This page describes planned behaviour and will change as the code lands.
:::

Settings save as you change them.

## General

Launch at login, start listeners on launch, keep running in the tray when you close the window, and notifications for new issues.

## TLS and local CA

Manage the local certificate authority, upstream TLS defaults, extra CA bundles and client certificates. See [TLS and the local CA](/docs/tls/).

## Capture and masking

Choose what each listener stores, from statements only to statements and full responses, and which literals to mask before saving.

## Storage and retention

Set where captures live, how much disk space they may use, and how long to keep them. Captures are encrypted at rest, with the key in the OS keychain.

## Detection rules

Turn rules on or off and set thresholds. See [Detection rules](/docs/detection-rules/).

## AI assistant

Add providers and keys for AI explain. See [AI explain](/docs/ai-explain/).

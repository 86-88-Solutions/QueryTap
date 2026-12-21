---
title: App lock
description: Lock QueryTap's windows behind a passphrase when it starts, after idle time and when the computer wakes, while listeners keep running.
---

_Added in 0.7.0._

App lock hides QueryTap behind a lock screen until you type your passphrase. It guards what the app shows. Listeners and the local [MCP server](/docs/mcp/) keep running while it's locked, so your app's traffic still flows and is still captured.

![The App lock settings with Lock after 15 minutes idle and Lock when the computer sleeps](../../../assets/screenshots/app-lock/settings.png)

## Turn it on

Open **Settings > App lock**, type a passphrase of at least 8 characters twice, and choose **Turn on app lock**. QueryTap keeps only an Argon2id hash of the passphrase.

| Setting | Options | Default |
| --- | --- | --- |
| Lock after … idle | 5 minutes, 15 minutes, 30 minutes, 1 hour, never | 15 minutes |
| Lock when the computer sleeps | On or off | On |

With the lock on, QueryTap locks:

- When it starts.
- After the idle time with no clicks or key presses in its windows.
- When the computer wakes from sleep, if **Lock when the computer sleeps** is on. QueryTap counts a gap of more than 60 seconds in its own clock checks as sleep.
- When you choose **Lock now** in Settings or **Lock QueryTap** in the tray menu.

**Change passphrase…** and **Turn off…** ask for the current passphrase first.

## While it's locked

![The lock screen with the passphrase field and Forgot your passphrase?](../../../assets/screenshots/app-lock/locked.png)

The window shows **QueryTap is locked** and a passphrase field. The tray menu shows the same, with **Unlock…** to bring the window forward and **Quit**.

QueryTap refuses every request from its window except the ones the lock screen needs, and sends it no captured data until you unlock. Listeners, capture, detection rules, retention and the local MCP server carry on as normal.

After 5 wrong passphrases, QueryTap makes you wait 30 seconds before the next try. The wait doubles with each further wrong try, up to 1 hour. Restarting QueryTap doesn't reset the count.

## Forgot the passphrase

QueryTap can't recover a lost passphrase. Choose **Forgot your passphrase?** on the lock screen, type `wipe` and choose **Wipe all data**. QueryTap deletes captures, listeners, settings and the audit log, replaces the store key, and restarts empty and unlocked. See [Wipe all data](/docs/data-protection/#wipe-all-data).

## Audit entries

The [audit log](/docs/audit-log/) records turning the lock on and off, changing the passphrase or the options, each lock and unlock, and each wrong passphrase.

## Not in this release

QueryTap asks for a passphrase only. Touch ID, Windows Hello and locking with the computer's screen lock are not supported.

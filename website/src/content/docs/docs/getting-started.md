---
title: Getting started
description: Install QueryTap and capture your first queries.
---

QueryTap works with PostgreSQL, MySQL and MariaDB. This guide uses PostgreSQL. For MySQL and MariaDB, see [MySQL and MariaDB](/docs/mysql/).

## Install

Download the file for your platform from the [GitHub releases page](https://github.com/86-88-Solutions/QueryTap/releases):

| Platform | File |
| --- | --- |
| Windows x64 | `.msi` or the `-setup.exe` installer |
| macOS, Apple silicon | `.dmg` ending in `aarch64` |
| macOS, Intel | `.dmg` ending in `x64` |
| Linux x64 | `.AppImage`, `.deb` or `.rpm` |

`SHA256SUMS.txt` on the same page lists a checksum for each file.

QueryTap starts in the system tray or menu bar and opens its main window.

QueryTap keeps the key to its [encrypted capture store](/docs/data-protection/) in the OS keychain. On Linux that needs a running Secret Service, such as GNOME Keyring or KWallet. Most desktops start one for you.

### First launch on macOS and Windows

These builds are not code signed yet, so macOS and Windows warn you the first time you open QueryTap.

- **macOS:** Gatekeeper says Apple could not check QueryTap for malicious software. Open the app once, then go to **System Settings > Privacy & Security**, scroll to the message about QueryTap and choose **Open Anyway**. Confirm with your password.
- **Windows:** SmartScreen shows "Windows protected your PC". Choose **More info**, then **Run anyway**.

You only need to do this once per install. Check the file against `SHA256SUMS.txt` first if you want to be sure it came from this project.

## Add your first listener

1. Open **Listeners** and choose **Add listener**.
2. Give it a name, such as `orders-api`.
3. Keep the bind address at `127.0.0.1` and pick a free local port, such as `6543`.
4. Enter the host and port of your PostgreSQL server.
5. Choose **Save and start**.

![The Add listener form with a local port of 6543 and an upstream server on localhost:5432](../../../assets/screenshots/listeners/add-listener.png)

## Point your app at QueryTap

Change only the host and port in your connection string:

```diff
- postgres://app@db.internal:5432/orders
+ postgres://app@127.0.0.1:6543/orders
```

Your app signs in to the real database as before. QueryTap forwards the traffic unchanged and never stores sign-in messages.

## Watch the log

Open **Query log**. Queries appear as your app runs them. Anything a [detection rule](/docs/detection-rules/) flags shows an amber flag and appears in **Issues**.

## Next steps

- Read how to filter and inspect queries in the [Query log](/docs/query-log/).
- Tune the [detection rules](/docs/detection-rules/) for your workload.

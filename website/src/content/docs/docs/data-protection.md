---
title: Encryption and deletion
description: How QueryTap encrypts the capture store, changes its key, deletes captures so they can't be read back, compacts the store and wipes all data.
---

_Added in 0.7.0._

QueryTap keeps captured queries in an encrypted store. Deleted captures are overwritten, not only marked as free, and you can wipe everything in one step. All of it happens on your computer. Nothing here sends data anywhere.

![The Storage and retention settings with the Encryption panel, retention and compaction](../../../assets/screenshots/settings/storage.png)

## Encryption at rest

The capture store is a SQLCipher database: every page, the write-ahead log included, is encrypted with AES-256. Queries, parameters, results, plans, issues, hourly stats and the [audit log](/docs/audit-log/) are all inside it.

The key is a random 256-bit key that QueryTap makes on first start and keeps in your operating system's keychain as **Capture store key**. It never goes in QueryTap's settings or next to the store.

| System  | Keychain                                         |
| ------- | ------------------------------------------------ |
| macOS   | Keychain                                         |
| Windows | Credential Manager                               |
| Linux   | Secret Service, for example GNOME Keyring or KWallet |

QueryTap needs the keychain to start. On Linux with no Secret Service running, it shows **QueryTap can't open your capture store** with the keychain's error. Install and start one, such as GNOME Keyring or KWallet, then open QueryTap again.

**Settings > Storage and retention** shows the state in the **Encryption** panel. Encryption is always on.

### Upgrading from 0.6.0

The first time 0.7.0 starts, it encrypts your existing store before any listener starts. A screen titled **Encrypting your capture store** shows the progress. QueryTap copies the store into a new encrypted file, checks that every table has the same number of rows, swaps the files, then overwrites the old file and its log with zeros before removing them. Your captures, listeners and settings stay as they were.

The old store stays until the copy is checked, so you need free disk space for a second copy of it. To need less, lower **Keep queries for** or the size cap before you upgrade. The copy holds only the captures the store still keeps.

If the copy fails, the old store stays in place. If QueryTap stops halfway, the next start finishes the upgrade or starts it again.

An older version of QueryTap can't open an encrypted store, so keep 0.7.0 once it has converted your store.

Two kinds of unencrypted data can remain from before the upgrade:

- Backups and exports you made with 0.6.0 or older. QueryTap doesn't change them, so delete the ones you no longer need.
- On SSDs, old disk blocks. An SSD can write the zeros to new blocks and keep the old ones for a while. Full disk encryption, such as FileVault, BitLocker or LUKS, protects those.

### When the key is missing

If the keychain has no key for the store, or the key doesn't open it, QueryTap shows **QueryTap can't open your capture store** with the reason. This happens when the keychain was reset, or the app data folder was copied to another computer without the keychain.

**Start fresh…** and **Start with an empty store** set the old store aside in the same folder as `captures-unreadable-<time>.db` and begin a new, empty store with a new key. If the old key turns up again, the old file can still be read.

### Change the key

**Change key…** and then **Re-encrypt with a new key** re-encrypt the store with a new random key and save it in the keychain. If the keychain refuses the new key, QueryTap goes back to the old one, so the store always opens.

In [Remote mode](/docs/remote-mode/) the panel shows the server's state. The server keeps its own key, and its admin changes it with [`querytapd store rekey`](/docs/server/#store-encryption).

## Delete captures

Choose what to delete in one of three places:

- **Delete captures** in **Settings > Storage and retention**: a time range (**From**, **To**), one listener, or both.
- **Delete…** in the [query log](/docs/query-log/#delete-queries) toolbar: every query the current view matches.
- **Delete this query** in a query's row menu: one query.

QueryTap counts the matching queries and asks you to confirm before it deletes. Issues, plans and plan history go with their queries. Hourly stats lose the deleted queries, and whole hours inside a deleted range go. Connections in the range with no queries left go too, so the [Timeline](/docs/timeline/) forgets them.

A delete works through the matching queries about 1,000 at a time, so capture goes on while it runs. Queries captured after the delete starts are kept, also with **Delete all captures…**. If QueryTap closes before a delete finishes, the queries deleted so far stay deleted. Run the delete again to remove the rest.

Deleted data is overwritten in place: SQLite's `secure_delete` zeroes freed content, and after each delete QueryTap checkpoints and truncates the write-ahead log. Because the store is encrypted, any copy left in a disk block is unreadable without the key.

Retention, the size cap and **Delete all captures…** delete with `secure_delete` on too. Each delete you start, and each **Clean up now**, writes an entry to the [audit log](/docs/audit-log/) with the number of queries removed.

## Compaction

Deleted captures leave free pages inside the store file. Once a day, at **Compact daily at** (03:00 by default, by this computer's clock), QueryTap returns that space to the disk. It works 1 MB at a time, so capture goes on while it runs. **Compact now** does it straight away. Pick **Off** to skip the daily run.

QueryTap also returns the space straight after each delete you start, and after retention or the size cap removes captures.

## Wipe all data

**Wipe all data…** in **Settings > Storage and retention** removes everything QueryTap knows: captures, listeners, settings and the audit log. Type `wipe` to confirm and choose **Wipe and restart**. QueryTap overwrites the store, replaces its key in the keychain and restarts empty. Data left in disk blocks stays unreadable without the old key.

The same wipe is the way back in when you forget the [app lock](/docs/app-lock/#forgot-the-passphrase) passphrase.

Remote mode doesn't show this section. A server admin wipes a server with [`querytapd store wipe --yes`](/docs/server/#store-encryption).

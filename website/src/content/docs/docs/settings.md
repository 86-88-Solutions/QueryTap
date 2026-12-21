---
title: Settings
description: Storage, retention, capture and masking rules, detection rule, TLS, app lock and audit log settings.
---

_Added in 0.1.0. Capture and masking, TLS and local CA, and Updates were added in 0.2.0. Keep hourly stats for was added in 0.6.0. Encryption, compaction, Keep audit log for, masking rules, App lock and Audit log were added in 0.7.0._

Settings save as you change them.

## Storage and retention

![The Storage and retention settings with the Encryption panel, retention and compaction](../../../assets/screenshots/settings/storage.png)

QueryTap stores captured queries in a local SQLite database in its app data folder. The page shows the folder, the space used and the number of stored queries. Since 0.7.0 the store is encrypted, and the **Encryption** panel shows "Encrypted: Yes, AES-256". See [Encryption and deletion](/docs/data-protection/) for the key, **Change key…**, deleting captures, compaction and **Wipe all data**.

| Setting | Options | Default |
| --- | --- | --- |
| Keep queries for | 1 day, 7 days, 30 days, until deleted | 7 days |
| Keep hourly stats for | 30 days, 90 days, 1 year, until deleted | 90 days |
| Keep audit log for | 90 days, 1 year, 2 years, until deleted | 1 year |
| Size cap | 1 GB, 10 GB, 25 GB, no cap | 10 GB |
| Compact daily at | Off, or any hour from 00:00 to 23:00 | 03:00 |

QueryTap removes expired queries every minute. At the size cap it removes the oldest queries first. **Clean up now** applies the limits straight away. **Delete all captures…** removes every stored query, issue and hourly total after you confirm. To delete part of the store, use **Delete captures** below it.

With **Keep hourly stats for**, QueryTap keeps calls, time, rows and errors per query shape and hour, which take far less space than the queries. [Query groups](/docs/query-groups/#where-the-numbers-come-from) reads them, so its totals and trends reach back further than **Keep queries for**.

**Keep audit log for** applies to the [audit log](/docs/audit-log/) only. Capture retention never removes audit entries.

## Capture and masking

![The Capture and masking settings with the rule list, a preset and the Test box](../../../assets/screenshots/settings/capture-and-masking.png)

Masking hides sensitive values before a query reaches the query log or the capture file. It runs inside the listener, so a masked value is never written to disk. Choose what each listener keeps in its own settings. See [Capture levels](/docs/listeners/#capture-levels).

| Mode | What it masks |
| --- | --- |
| Mask by rule | What the rules below match. This is the default. |
| Mask everything | Every literal in the SQL, every parameter and every value in a response. |
| Off | Nothing. |

### Rules

_Masking rules were added in 0.7.0. Column names and patterns saved in earlier versions turn into rules that mask the same values._

In **Mask by rule** mode, QueryTap checks the rules from top to bottom, and the first rule that matches a value decides what happens to it. Each rule has a match, an action and the listeners it applies to. Use the arrows to change the order, the checkbox to turn a rule off without removing it, and **Name** to label it in the list and in the test result.

| Match | Finds |
| --- | --- |
| Column name contains | Values for columns whose name contains the text, ignoring case. `email` also covers `billing_email`. |
| Column name is | Values for columns with exactly this name, ignoring case. |
| Column name matches regex | Values for columns whose name the regular expression finds. |
| Value matches regex | Values the regular expression finds, in the SQL, a parameter or a result. |
| Value is a | Values of a preset kind. See [Presets](#presets). |
| Comment or tag contains | Every value of a statement whose comment or [request tag](/docs/query-log/#request-context-from-sql-comments) contains the text, ignoring case. |

A column rule covers a value compared with the column, for example `email = 'a@b.com'`, `token LIKE $1` or `email IN (...)`, a value assigned to it, for example `SET password = $1`, or inserted into it, for example `INSERT INTO users (name, email) VALUES ($1, $2)`, and the column in results.

| Action | Stores |
| --- | --- |
| Mask fully | `***` in place of the value. |
| Keep last 4 | `***` and the last four characters, such as `***4242`. Values of four characters or fewer are masked fully. |
| Keyed hash | `#` and 12 hex digits, such as `#3f9a0c41b2de`. Equal values get the same hash, so queries still group and you can tell two values apart without seeing them. The key stays in the store and is never shown or exported. |
| Drop the query | Nothing. The whole query stays out of the log, the issues and the stats. |

Under each rule, **Listeners** chooses where it applies: **All**, or the listeners you tick.

A new install starts with column rules for `password`, `passwd`, `secret`, `token`, `api_key`, `email`, `ssn` and `card`, and a value rule for runs of 13 to 19 digits. **Save rules** keeps your changes and restarts the running listeners, so the rules apply to new connections. QueryTap rejects a regular expression that is not valid.

### Presets

Pick **Add a preset…** to add a rule for one of these, or choose **Value is a** in an existing rule.

| Preset | Finds |
| --- | --- |
| Email address | Addresses such as `ana@example.com`. |
| Card number | 13 to 19 digits, with optional spaces or dashes, that pass the Luhn check. |
| IBAN | Account numbers that pass the mod-97 check. |
| JWT | Tokens that start with `eyJ` and have three parts. |
| Cloud access key | AWS access key ids, Google API keys and Azure storage account keys. |
| Phone number | Numbers written with a country code or separators. |
| US Social Security number | `123-45-6789` style numbers, skipping ranges that are never issued. |
| UK National Insurance number | `QQ 12 34 56 C` style numbers, with or without spaces. |

The checks keep look-alikes visible, so an order number that fails the Luhn check is not masked as a card number.

### Test the rules

**Test** shows what the rules on the screen would store, saved or not. Enter SQL and, if you like, parameters one per line, pick a listener under **As listener**, and choose **Test**. The result shows the stored SQL and parameters, or "Dropped" when a drop rule matched, and lists the rules that fired.

### Mask stored captures

Rules apply to new captures. To mask what is already stored, save the rules, then choose **Apply to stored captures…** and **Rewrite stored captures**. QueryTap runs the saved rules over every stored query once and reports how many it checked, masked again and deleted. Values masked before stay masked, and queries a drop rule matches are deleted. The [audit log](/docs/audit-log/) records the run.

Masked SQL literals appear as `'***'` and masked parameters and response values as `***`. Bound parameters in the SQL stay as `$1`, `$2` and so on.

Masking does not read inside functions or sub-selects, so a value you pass to a function can stay visible. If you can't rely on column names, use **Mask everything**. When QueryTap did not see a result's column names, it masks the whole result.

## Detection rules

Turn rules on or off and set their limits. See [Detection rules](/docs/detection-rules/).

## Ask AI

Pick a provider for [Ask AI](/docs/ask-ai/): Anthropic, an OpenAI-compatible host, or a local runner such as Ollama. API keys are kept in the OS keychain, never in QueryTap's settings.

## Audit log

Browse, filter, verify and export the record of sensitive actions. See [Audit log](/docs/audit-log/).

## App lock

Lock the app's windows behind a passphrase. See [App lock](/docs/app-lock/).

## TLS and local CA

Create, trust, export and regenerate the certificate authority behind client TLS. See [Client TLS and the local CA](/docs/tls/).

## Updates

![The Updates settings with the launch check switched on and a Check now button](../../../assets/screenshots/settings/updates.png)

QueryTap asks GitHub for the latest release when it starts. When a newer stable release exists, a notice at the top of the window says so and links to the release page in your browser. QueryTap never downloads or installs anything, and it stays silent when you are offline.

**Check now** looks again on demand. Turn off **Check for updates when QueryTap starts** to stop the launch check.

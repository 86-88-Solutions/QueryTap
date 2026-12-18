---
title: Settings
description: Storage, retention, hourly stats, capture and masking, detection rule and TLS settings.
---

_Added in 0.1.0. Capture and masking, TLS and local CA, and Updates were added in 0.2.0. Keep hourly stats for was added in 0.6.0._

Settings save as you change them.

## Storage and retention

![The Storage and retention settings with 7 days and a 10 GB cap](../../../assets/screenshots/settings/storage.png)

QueryTap stores captured queries in a local SQLite database in its app data folder. The page shows the folder, the space used and the number of stored queries.

| Setting | Options | Default |
| --- | --- | --- |
| Keep queries for | 1 day, 7 days, 30 days, until deleted | 7 days |
| Keep hourly stats for | 30 days, 90 days, 1 year, until deleted | 90 days |
| Size cap | 1 GB, 10 GB, 25 GB, no cap | 10 GB |

QueryTap removes expired queries every minute. At the size cap it removes the oldest queries first. **Clean up now** applies the limits straight away. **Delete all captures** removes every stored query, issue and hourly total after you confirm.

With **Keep hourly stats for**, QueryTap keeps calls, time, rows and errors per query shape and hour, which take far less space than the queries. [Query groups](/docs/query-groups/#where-the-numbers-come-from) reads them, so its totals and trends reach back further than **Keep queries for**.

## Capture and masking

![The Capture and masking settings with the default column names and card number pattern](../../../assets/screenshots/settings/capture-and-masking.png)

Masking hides sensitive values before a query reaches the query log or the capture file. It runs inside the listener, so a masked value is never written to disk. Choose what each listener keeps in its own settings. See [Capture levels](/docs/listeners/#capture-levels).

| Mode | What it masks |
| --- | --- |
| Mask by rule | Values that belong to a listed column or match a pattern. This is the default. |
| Mask everything | Every literal in the SQL, every parameter and every value in a response. |
| Off | Nothing. |

In **Mask by rule** mode, QueryTap hides a value when:

- It is compared with a listed column, for example `email = 'a@b.com'`, `token LIKE $1` or `email IN (...)`.
- It is assigned to a listed column, for example `SET password = $1`, or inserted into one, for example `INSERT INTO users (name, email) VALUES ($1, $2)`.
- It sits in a listed column of a result.
- It matches a pattern, in the SQL, a parameter or a result.

**Column names** takes one name per line. A column matches when its name contains the entry, ignoring case, so `email` also hides `billing_email`. The defaults are `password`, `passwd`, `secret`, `token`, `api_key`, `email`, `ssn` and `card`.

**Patterns** takes one regular expression per line. The default finds card numbers with 13 to 19 digits. QueryTap rejects a pattern that is not valid.

Masked SQL literals appear as `'***'` and masked parameters and response values as `***`. Bound parameters in the SQL stay as `$1`, `$2` and so on.

Masking does not read inside functions or sub-selects, so a value you pass to a function can stay visible. If you can't rely on column names, use **Mask everything**. When QueryTap did not see a result's column names, it masks the whole result.

Saving restarts the running listeners so the new rules apply to new connections. Queries stored before the change keep the values they were stored with. **Delete all captures** in Storage removes them.

## Detection rules

Turn rules on or off and set their limits. See [Detection rules](/docs/detection-rules/).

## Ask AI

Pick a provider for [Ask AI](/docs/ask-ai/): Anthropic, an OpenAI-compatible host, or a local runner such as Ollama. API keys are kept in the OS keychain, never in QueryTap's settings.

## TLS and local CA

Create, trust, export and regenerate the certificate authority behind client TLS. See [Client TLS and the local CA](/docs/tls/).

## Updates

![The Updates settings with the launch check switched on and a Check now button](../../../assets/screenshots/settings/updates.png)

QueryTap asks GitHub for the latest release when it starts. When a newer stable release exists, a notice at the top of the window says so and links to the release page in your browser. QueryTap never downloads or installs anything, and it stays silent when you are offline.

**Check now** looks again on demand. Turn off **Check for updates when QueryTap starts** to stop the launch check.

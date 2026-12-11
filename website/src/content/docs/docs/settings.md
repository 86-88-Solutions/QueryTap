---
title: Settings
description: Storage, retention, detection rule and TLS settings.
---

_Added in 0.1.0._

Settings save as you change them.

## Storage and retention

![The Storage and retention settings with 7 days and a 10 GB cap](../../../assets/screenshots/settings/storage.png)

QueryTap stores captured queries in a local SQLite database in its app data folder. The page shows the folder, the space used and the number of stored queries.

| Setting | Options | Default |
| --- | --- | --- |
| Keep queries for | 1 day, 7 days, 30 days, until deleted | 7 days |
| Size cap | 1 GB, 10 GB, 25 GB, no cap | 10 GB |

QueryTap removes expired queries every minute. At the size cap it removes the oldest queries first. **Clean up now** applies both limits straight away. **Delete all captures** removes every stored query and issue after you confirm.

## Detection rules

Turn rules on or off and set their limits. See [Detection rules](/docs/detection-rules/).

## TLS and local CA

Create, trust, export and regenerate the certificate authority behind client TLS. See [Client TLS and the local CA](/docs/tls/).

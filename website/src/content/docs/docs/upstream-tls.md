---
title: Upstream TLS
description: Connect QueryTap to PostgreSQL, MySQL and MariaDB servers that require TLS, with certificate checks, CA bundles and client certificates.
---

_Added in 0.2.0._

Upstream TLS is the connection from QueryTap to your database. Use it for servers that refuse plain connections, such as Amazon RDS, Supabase and Neon. The connection from your app to QueryTap is a separate setting. See [Client TLS](/docs/tls/).

## Choose a TLS mode

Edit a listener and open **Upstream TLS**.

![The Upstream TLS section of the Edit listener form, set to verify with a CA bundle](../../../assets/screenshots/upstream-tls/upstream-tls.png)

| Mode | What it does |
| --- | --- |
| TLS, verify | Encrypts the connection and checks the server certificate and host name. This is the default for new listeners. |
| TLS, no verify | Encrypts the connection and skips the certificate check. Anyone between QueryTap and the server could read the traffic. Use it only on a network you trust. |
| Off | Plain connection with no encryption. Existing listeners keep this mode after you update. |

## Trust your server's certificate

In verify mode QueryTap trusts the certificates your operating system trusts. If your server uses its own certificate authority, add a **CA bundle**: the path to a PEM file with the CA certificates. Amazon RDS, for example, publishes `global-bundle.pem`.

## Client certificates

If your server asks for a client certificate (mutual TLS), fill in **Client certificate** and **Client key** with the paths to the PEM files. Both are optional.

## Passwords and SCRAM

SCRAM-SHA-256 logins keep working over TLS. QueryTap hides the channel-binding variant (`SCRAM-SHA-256-PLUS`) from your app, because channel binding ties a login to one TLS connection and can't pass through a proxy. Your app falls back to plain `SCRAM-SHA-256`.

## MySQL and MariaDB

MySQL listeners use the same modes, CA bundle and client certificate settings. Logins with `caching_sha2_password` and `mysql_native_password` keep working over TLS. See [MySQL and MariaDB](/docs/mysql/#tls).

## If the connection fails

Check the listener's error on the Listeners screen. Common causes:

- The server certificate was issued by a CA you haven't added. Add its CA bundle.
- The host name in the listener doesn't match the certificate. Use the host name on the certificate, not an IP address.
- The server doesn't offer TLS. Change the mode to **Off** only if you accept an unencrypted connection.

---
title: TLS and the local CA
description: Connect to upstream databases over TLS and let your apps connect to QueryTap over TLS.
---

:::caution[Planned]
Not in QueryTap yet. This page describes planned behaviour for a later release and will change as the code lands.
:::

QueryTap handles two separate TLS connections:

- **Upstream TLS**, between QueryTap and your database.
- **Client TLS**, between your app and QueryTap.

## Upstream TLS

For each listener you pick one mode:

| Mode | Behaviour |
| --- | --- |
| TLS, verify | Encrypts and checks the server certificate. The default. |
| TLS, no verify | Encrypts without checking the certificate. Use only for local test databases. |
| Off | Plain TCP. |

You can add extra CA bundles, such as a cloud provider's root bundle, and client certificates for mutual TLS.

## Client TLS and the local CA

If your app insists on TLS, QueryTap can serve it. QueryTap creates a local certificate authority on your computer and signs a certificate for each listener that needs one.

- The CA private key stays in the OS keychain: macOS Keychain, Windows Credential Manager or Linux Secret Service.
- Certificates are limited to `localhost`, `127.0.0.1` and `::1`.
- Your system needs to trust the CA once. QueryTap can add it to the system store, which asks for admin rights.

### Runtimes with their own trust store

Firefox, Java, Node.js and Python keep their own trust stores. Export the CA as PEM, or as a Java truststore, and point the runtime at it. For example, for Node.js:

```sh
NODE_EXTRA_CA_CERTS=/path/to/querytap-ca.pem node server.js
```

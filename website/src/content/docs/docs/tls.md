---
title: Client TLS and the local CA
description: Let apps connect to QueryTap over TLS with a certificate from QueryTap's local certificate authority.
---

_Added in 0.2.0._

Apps that insist on TLS, such as those using `sslmode=require` or `sslmode=verify-full`, can connect to a QueryTap listener once you turn on client TLS for it. This page covers the connection between your app and QueryTap. The connection from QueryTap to your database has its own setting under Upstream TLS on the listener.

## Turn on client TLS

Edit a listener and choose a mode under **Client TLS**.

![The Client TLS setting on the Edit listener form, set to Require](../../../assets/screenshots/tls/client-tls.png)

| Mode | What it does |
| --- | --- |
| Off | Answers a TLS request with "no". Apps carry on in plain text, or fail if they require TLS. This is the default. |
| Allow | Accepts TLS when the app asks for it and still accepts plain connections. |
| Require | Refuses apps that don't use TLS, with a message that names the fix. |

QueryTap accepts both ways PostgreSQL clients start TLS: the usual `SSLRequest` and direct TLS (`sslnegotiation=direct`, ALPN `postgresql`) from libpq 17 and later.

## The local CA

The first time you turn on client TLS, QueryTap creates a local certificate authority. It signs a certificate for `localhost`, `127.0.0.1` and `::1` each time the listener starts. The CA can sign those names only, so trusting it doesn't let it vouch for any other site.

The CA certificate is a file in the QueryTap data folder. The private key is in the OS keychain: macOS Keychain, Windows Credential Manager, or a Secret Service such as GNOME Keyring or KWallet on Linux. If no keychain is available, QueryTap says so and does not enable TLS.

Open **Settings, TLS and local CA** to manage it.

![The TLS and local CA settings with the CA name, expiry, fingerprint and actions](../../../assets/screenshots/tls/local-ca.png)

| Action | What it does |
| --- | --- |
| Trust in system store | Adds the CA to the system trust store. The OS asks for administrator rights. Once trusted, the button changes to **Remove from system store**. |
| Export PEM | Saves `querytap-local-ca.pem` to your Downloads folder. |
| Export Java truststore | Saves `querytap-local-ca.jks` to your Downloads folder. QueryTap shows a new random password for the file after the export. |
| Regenerate CA | Replaces the CA after you confirm. Running listeners restart. Trust and export the new CA again. |

The CA lasts 10 years. Each listener certificate lasts one year and QueryTap issues a new one whenever the listener starts.

### Trust it by hand

If the button fails, or you prefer to do it yourself, export the PEM and add it with the OS tools. Run these as an administrator.

| System | Add | Remove |
| --- | --- | --- |
| macOS | `sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain querytap-local-ca.pem` | `sudo security remove-trusted-cert -d querytap-local-ca.pem`. The certificate stays in Keychain Access, untrusted. Delete it there if you want it gone. |
| Windows | `certutil -addstore -f Root querytap-local-ca.pem` | `certutil -delstore Root "QueryTap local CA"` |
| Debian and Ubuntu | `sudo cp querytap-local-ca.pem /usr/local/share/ca-certificates/querytap-local-ca.crt && sudo update-ca-certificates` | `sudo rm /usr/local/share/ca-certificates/querytap-local-ca.crt && sudo update-ca-certificates --fresh` |
| Fedora and RHEL | `sudo cp querytap-local-ca.pem /etc/pki/ca-trust/source/anchors/ && sudo update-ca-trust` | `sudo rm /etc/pki/ca-trust/source/anchors/querytap-local-ca.pem && sudo update-ca-trust` |

Regenerating the CA does not remove the old one from the system store. Remove it first.

## Connect your app

Hosts must be `localhost`, `127.0.0.1` or `::1`. Point the client at the exported PEM so it can check the certificate.

```text
psql "postgres://USER@127.0.0.1:6543/DATABASE?sslmode=verify-full&sslrootcert=/path/to/querytap-local-ca.pem"
```

`sslmode=require` also works. It encrypts the connection without checking the certificate.

### Runtimes with their own trust store

Trusting the CA in the system store does not reach every runtime. Use the PEM or the truststore for these.

| Runtime | How |
| --- | --- |
| Node.js (`pg`) | Pass `ssl: { ca: fs.readFileSync('/path/to/querytap-local-ca.pem') }`, or start Node with `NODE_EXTRA_CA_CERTS=/path/to/querytap-local-ca.pem`. |
| Python (psycopg) | Add `sslmode=verify-full&sslrootcert=/path/to/querytap-local-ca.pem` to the connection string. |
| Java (pgJDBC) | Add `?sslmode=verify-full&sslrootcert=/path/to/querytap-local-ca.pem` to the URL. To trust the CA for every connection in the JVM, start Java with `-Djavax.net.ssl.trustStore=/path/to/querytap-local-ca.jks -Djavax.net.ssl.trustStorePassword=PASSWORD`, using the password shown at export. |
| Firefox | Open Settings, Privacy and Security, View Certificates, Authorities, Import, and choose the PEM. Firefox keeps its own store unless you turn on enterprise roots. |

On Linux, the system trust store is the one `update-ca-certificates` (Debian, Ubuntu) or `update-ca-trust` (Fedora, RHEL) manages. `libpq` reads it only when you set `sslrootcert=system`.

## Troubleshooting

- **"QueryTap requires TLS on this listener."** The listener is set to Require. Add `sslmode=require` or `sslmode=verify-full` to the connection string.
- **Certificate verify failed or "unknown CA".** The app doesn't trust the CA. Pass the PEM as above, or trust the CA in the system store.
- **Host name mismatch.** Connect to `localhost`, `127.0.0.1` or `::1`, not the computer's network name.
- **The CA private key is missing from the OS keychain.** Someone removed it. Choose **Regenerate CA**.

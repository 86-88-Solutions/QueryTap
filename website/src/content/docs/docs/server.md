---
title: Run a server
description: Run QueryTap as a shared server with querytapd, so a team sees the same captures from the desktop app.
---

_Added in 0.5.0._

`querytapd` is QueryTap without a window. It runs listeners on a server, keeps the captures, applies the detection rules and serves everything over an HTTPS API. Your team connects to it from the desktop app in [Remote mode](/docs/remote-mode/), with an API token or [single sign-on](/docs/sso/).

The desktop app never sends its own captures to a server. A server only shows what its own listeners captured.

## Install

Pick one of three ways.

### Docker

```sh
docker run -d --name querytapd \
  -p 7420:7420 -p 6432:6432 \
  -v querytap-data:/var/lib/querytap \
  -e QUERYTAP_API_TLS_NAMES=querytap.internal \
  ghcr.io/86-88-solutions/querytapd:0.6
```

The image runs as a non-root user and keeps its data in the `/var/lib/querytap` volume. It serves the API on port 7420 with a certificate from the server's own CA. Set `QUERYTAP_API_TLS_NAMES` to the host names your team uses, so the certificate covers them. Publish one more port for each listener.

To add listeners, single sign-on or your own certificate, mount your own file over `/etc/querytap/querytapd.toml`. Tags: the version (`0.6.0`), the minor version (`0.6`) and `latest`, for `linux/amd64` and `linux/arm64`.

### Release archive

Download `querytapd-<version>-<target>` for your platform from the [releases page](https://github.com/86-88-Solutions/QueryTap/releases). Archives exist for macOS (Apple silicon and Intel), Linux (x64 and arm64) and Windows. Each holds the binary, a sample `querytapd.toml` and, on Linux and macOS, a systemd unit.

```sh
querytapd --config querytapd.toml
```

### systemd

On Linux, copy the binary to `/usr/local/bin/querytapd`, the sample config to `/etc/querytap/querytapd.toml` and `querytapd.service` to `/etc/systemd/system/`, then:

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now querytapd
```

The unit runs querytapd as a dynamic user with its data in `/var/lib/querytap`, and locks down the file system, devices and system calls. Put secrets such as `QUERYTAP_SSO_CLIENT_SECRET` in `/etc/querytap/querytapd.env`, which the unit reads if it exists.

## The first admin token

On first start, querytapd writes one admin token to `initial-admin-token` in its data directory, readable only by its own user, and logs where it put it. Use it to connect from the desktop app or to create more tokens, then delete the file.

```sh
# systemd
sudo cat /var/lib/querytap/initial-admin-token
# Docker
docker cp querytapd:/var/lib/querytap/initial-admin-token .
```

## Configuration

querytapd reads `querytapd.toml` from `--config` or `QUERYTAP_CONFIG`. Without a file it runs with the defaults: data in `./data` and the API on `127.0.0.1:7420`. Restart querytapd after a change.

```toml
data_dir = "/var/lib/querytap"

[api]
bind = "0.0.0.0:7420"
mcp = true

[api.tls]
self_signed = true
names = ["querytap.internal"]

[metrics]
public = false

[[listener]]
name = "orders"
engine = "postgres"
bind = "0.0.0.0:6432"
upstream = "db.internal:5432"
tls_mode = "verify"
```

| Key | Meaning |
| --- | --- |
| `data_dir` | Where the capture store, the server CA, secrets and the first admin token live. Default `data`. |
| `[api] bind` | Address and port of the API. Default `127.0.0.1:7420`. Any address other than loopback needs TLS. |
| `[api] mcp` | Serve the read-only [MCP server](/docs/mcp/) at `/v1/mcp`. Default `true`. |
| `[api.tls]` | HTTPS for the API. See [TLS](#tls). |
| `[metrics] public` | Serve `/metrics` without a token. Default `false`. See [Metrics](#metrics). |
| `[sso]` | One sign-in provider. See [Single sign-on](/docs/sso/). |
| `[ask_ai]` | A shared Ask AI key. See [Ask AI team key](#ask-ai-team-key). |
| `[[listener]]` | One block per listener. See [Listeners](#listeners). |

### Environment variables

These win over the file.

| Variable | Meaning |
| --- | --- |
| `QUERYTAP_CONFIG` | Path to `querytapd.toml`. |
| `QUERYTAP_DATA_DIR` | Same as `data_dir`. |
| `QUERYTAP_API_BIND` | Same as `[api] bind`. |
| `QUERYTAP_API_TLS` | `self-signed` for a certificate from the server CA, or `off`. |
| `QUERYTAP_API_TLS_NAMES` | Comma-separated host names for the self-signed certificate. |
| `QUERYTAP_API_MCP` | `on` or `off`. Same as `[api] mcp`. |
| `QUERYTAP_METRICS_PUBLIC` | `on` or `off`. Same as `[metrics] public`. |
| `QUERYTAP_SSO_CLIENT_SECRET` | The `[sso]` client secret, so it stays out of the file. |
| `QUERYTAP_ASK_AI_KEY` | The `[ask_ai]` API key, so it stays out of the file. |
| `QUERYTAP_LOG` | Log filter, such as `debug` or `querytap_server=debug`. Default `info`. |

### Listeners

Each `[[listener]]` block starts with the server. Apps connect to `bind` instead of the database at `upstream`, as with [listeners](/docs/listeners/) in the desktop app.

| Key | Meaning |
| --- | --- |
| `name` | Shown in the app. Listeners are matched by name across restarts, so their captures stay linked. |
| `engine` | `postgres` (default) or `mysql` for MySQL and MariaDB. |
| `bind` | Address and port apps connect to, such as `0.0.0.0:6432`. |
| `upstream` | The database, such as `db.internal:5432`. |
| `tls_mode` | `off`, `no-verify` or `verify` (default). See [Upstream TLS](/docs/upstream-tls/). |
| `tls_ca_file` | PEM file with extra trusted CA certificates for the upstream. |
| `capture` | `statements`, `parameters` (default) or `responses`. See [Capture and masking](/docs/settings/#capture-and-masking). |

Listeners from the file can't be changed or deleted through the API, so the file stays the source of truth. Admins can add more listeners from the desktop app. Those live in the store.

## TLS

The API refuses to listen on an address other than loopback without TLS. Choose one:

```toml
# Your own certificate
[api.tls]
cert = "/etc/querytap/api.crt"
key = "/etc/querytap/api.key"
```

```toml
# A certificate from the server's own CA
[api.tls]
self_signed = true
names = ["querytap.internal", "10.0.0.5"]
```

With `self_signed`, the certificate covers the bind address and the `names` you list. querytapd logs the CA fingerprint at start. When someone adds the server in the desktop app, the app shows the same fingerprint to compare before it trusts the CA.

## Tokens and roles

Every API call needs `Authorization: Bearer <token>`. A token belongs to a person or a machine and has one of three roles. Each role can do everything the one before it can.

| Role | Can |
| --- | --- |
| `viewer` | Read listeners, queries, issues, stats, plans and settings. Values are always masked. |
| `operator` | Explain queries, mute and unmute queries, tune and recheck rules, start and stop listeners, run replay. |
| `admin` | Add, edit and delete listeners, change masking and retention, clear captures, set up auto-EXPLAIN, regenerate the CA, and through the API manage tokens and people and read the audit log. |

Viewers always see masked values: queries, parameters, issue details, plans and live events use the server's masking rules, or the default rules when masking is off. A viewer's text search only matches the masked text, so a masked value can't be found by guessing it.

Tokens start with `qtp_`. The server keeps only a hash, so a token is shown once when it's made. Manage tokens from the shell on the server, even while it runs:

```sh
querytapd token create --name ci --role viewer --expires-days 90
querytapd token list
querytapd token revoke 3
```

Admins can do the same through the API with the `create_token`, `tokens` and `revoke_token` commands. For people, [single sign-on](/docs/sso/) is easier than handing out tokens.

## Audit log

querytapd records every change in an audit log: who did it, the command and its arguments, with passwords shown as `(hidden)`. Token changes, sign-ins, refused sign-ins, Ask AI questions and MCP tool calls are in it too. Admins read it through the `audit_log` command. Entries follow the capture retention.

## Ask AI team key

`[ask_ai]` lends one provider to everyone connected in Remote mode who hasn't set up their own. See [Ask AI](/docs/ask-ai/#team-key-on-a-server) for how the app uses it.

```toml
[ask_ai]
kind = "anthropic"
model = "claude-sonnet-5-5"
daily_limit = 50
```

| Key | Meaning |
| --- | --- |
| `kind` | `anthropic`, `openai` (any OpenAI-compatible host) or `local`. |
| `base_url` | For `openai` and `local`, such as `https://openrouter.ai/api/v1`. |
| `model` | The model to ask. |
| `api_key` | The key. `QUERYTAP_ASK_AI_KEY` wins, so you can keep it out of the file. |
| `daily_limit` | Questions per person per day, counted in UTC. Default `50`. Over the limit, the server answers 429. |

The server builds the prompt from its own store, masked for viewers, and logs each question in the audit log.

## Metrics

querytapd serves [Prometheus](https://prometheus.io/docs/instrumenting/exposition_formats/) metrics at `GET /metrics`. It needs a token of any role, unless `[metrics] public = true`.

```yaml
scrape_configs:
  - job_name: querytap
    scheme: https
    authorization:
      credentials_file: /etc/prometheus/querytap-token
    tls_config:
      ca_file: /etc/prometheus/querytap-ca.pem
    static_configs:
      - targets: ["querytap.internal:7420"]
```

| Metric | Type | Labels |
| --- | --- | --- |
| `querytap_build_info` | gauge | `version` |
| `querytap_listener_up` | gauge | `listener`, `engine` |
| `querytap_listener_connections` | gauge | `listener` |
| `querytap_queries_total` | counter | `listener` |
| `querytap_query_errors_total` | counter | `listener` |
| `querytap_query_duration_seconds` | histogram | `listener` |
| `querytap_issues_total` | counter | `listener`, `rule` |
| `querytap_dropped_events_total` | counter | |
| `querytap_store_bytes` | gauge | |
| `querytap_event_clients` | gauge | |
| `querytap_event_lagged_total` | counter | |

Labels hold listener and rule names only, never SQL text or values.

## Health checks

`GET /healthz` answers 200 while the process runs. `GET /readyz` answers 200 while the capture store can be read, and 503 when it can't. Neither needs a token.

## Backups

```sh
querytapd backup /backups/querytap.db
```

copies the store to a file while the server runs. Copy the data directory's `secrets` folder too if you want to keep the server CA and saved passwords.

## Housekeeping

Every hour, querytapd applies the retention settings and drops ended sign-in sessions, so a server that runs for months stays within its limits.

## API

The desktop app uses the same API you can call yourself. Each command is `POST /v1/<command>` with a JSON body, such as `POST /v1/queries`. `GET /v1/info` returns the version, and `GET /v1/sso` says whether single sign-on is set up. Live events stream over a WebSocket at `/v1/events`: send `{"token": "qtp_…", "after": <query id>}` first, and the server replays stored queries after that id, then streams new ones. A client that falls behind gets a `lagged` message and can catch up from its last id, so it never slows down the proxy.

### Replay commands

_Added in 0.6.0._

[Replay](/docs/replay/) on the server uses four commands. Viewers get `403` on all of them, because replay results show statements and errors without masking.

| Command | Role | Does |
| --- | --- | --- |
| `replay_preview` | `operator` | Counts the statements a `request` would send and skip. |
| `replay_start` | `operator` | Starts a run. Takes `request` and the target login's `password`, used for this run only. Refused while another run is going. |
| `replay_status` | `operator` | Returns the progress, the result, who started the run, the target and when it started. |
| `replay_cancel` | `operator` | Stops the running replay. |

`request` names the captured listener and the statements to take (`connection`, `sinceMs`, `untilMs`, `text`, `fingerprint`, `tag`), the `target` listener, the `user` and `database` to log in with, the `pace` (`original` or `fast`) and `disposable`. `replay_start` and `replay_cancel` go in the audit log. The `replay_start` entry names who started it and the target listener's name and upstream.

While a replay runs, operators and admins on `/v1/events` get a `{"type": "replay", "status": {…}}` message every 500 ms, and one more when it ends.

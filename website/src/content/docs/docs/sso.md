---
title: Single sign-on
description: Let your team sign in to a QueryTap server with their company account, through presets for common identity providers.
---

_Added in 0.5.0._

With single sign-on, people connect the desktop app to a [server](/docs/server/) with their company account instead of a shared token. Machines, such as CI jobs and Prometheus, keep using [API tokens](/docs/server/#tokens-and-roles).

## How sign-in works

1. In **Settings > Server**, the person picks **Sign in with** your provider.
2. The app opens the system browser at the provider's sign-in page.
3. The provider sends the browser back to the server at `<public_url>/v1/sso/callback`. The server checks who it is and picks a role.
4. The server hands the app a one-time code on a local loopback address. The app swaps it, with a PKCE verifier only it knows, for a session.

The app keeps the session in the OS keychain and refreshes it on its own. A session lasts 12 hours. Refresh tokens rotate on each use and stop working 30 days after sign-in, so people sign in again about once a month.

## Set it up

Register QueryTap as an app with your provider. Use `<public_url>/v1/sso/callback` as the redirect URI, where `public_url` is how browsers reach your server, such as `https://querytap.example.com:7420`. Then add an `[sso]` block to `querytapd.toml` and restart querytapd.

```toml
[sso]
preset = "entra"
public_url = "https://querytap.example.com:7420"
client_id = "4f1c…"
tenant_id = "contoso.onmicrosoft.com"
default_role = "viewer"

[sso.roles]
"QueryTap Admins" = "admin"
"@contoso.com" = "viewer"
```

Keep the client secret out of the file with `QUERYTAP_SSO_CLIENT_SECRET`. `public_url` must use `https`.

| Key | Meaning |
| --- | --- |
| `preset` | `entra`, `google`, `okta`, `auth0`, `keycloak`, `authentik`, `gitlab`, `github` or `generic`. |
| `public_url` | How browsers reach the server. |
| `client_id` | From your provider. |
| `client_secret` | From your provider. `QUERYTAP_SSO_CLIENT_SECRET` wins. |
| `default_role` | The role for people no `[sso.roles]` entry matches: `viewer`, `operator`, `admin`, or `none` to refuse them. |
| `[sso.roles]` | Groups, teams, emails and domains mapped to roles. See [Roles](#roles). |

## Presets

Each preset fills in the issuer and the claims, so it needs only a few more keys.

| Preset | Extra keys | Notes |
| --- | --- | --- |
| `entra` | `tenant_id` | Microsoft Entra ID. Register a web app with the redirect URI. Add the groups claim in **Token configuration** to map groups. |
| `google` | `allowed_domain` | Google Workspace. Only accounts from that domain get in. Google sends no groups, so map emails and `@domain`. |
| `okta` | `domain`, such as `acme.okta.com` | Add a `groups` claim to the ID token to map groups. |
| `auth0` | `domain`, `groups_claim` | Auth0 has no standard groups claim. Add one with an Action, such as `https://querytap/groups`, and name it in `groups_claim`. |
| `keycloak` | `url`, the realm URL, such as `https://sso.example.com/realms/acme` | Add a group membership mapper named `groups`. |
| `authentik` | `url`, the provider URL, such as `https://auth.example.com/application/o/querytap/` | Groups come in the `groups` claim. |
| `gitlab` | `url` for a self-managed GitLab | Defaults to gitlab.com. Groups come as their full paths. |
| `github` | `org`, and `url` for GitHub Enterprise Server | Create an OAuth app. Only members of `org` get in. Teams map as `org/team-slug`. |
| `generic` | `url`, the issuer | Any OpenID Connect provider. Set `groups_claim` if groups aren't in `groups`, and `label` for the sign-in button. |

## Roles

`[sso.roles]` maps keys to `viewer`, `operator` or `admin`. A key is one of:

- a group name, as the provider sends it, or a GitHub team as `org/team-slug`
- an email address, such as `ann@contoso.com`
- a domain, such as `@contoso.com`

When several entries match, the highest role wins. When none match, `default_role` applies. Emails and domains count only when the provider says the email is verified. Roles are checked at each sign-in, so a change takes effect when the person signs in again.

## People

Through the API, admins list everyone who has signed in with the `users` command and remove someone with `remove_user`, which ends their sessions at once. Someone removed can sign in again if the provider and `[sso.roles]` still let them, so remove them at the provider too. Sign-ins and refused sign-ins go to the [audit log](/docs/server/#audit-log).

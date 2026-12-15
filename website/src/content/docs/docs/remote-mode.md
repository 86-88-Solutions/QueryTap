---
title: Remote mode
description: Connect the desktop app to a QueryTap server and see the captures your team shares.
---

_Added in 0.5.0._

In Remote mode the desktop app shows a [QueryTap server](/docs/server/) instead of its own listeners: its query log, issues, stats and plans, live as the server captures them. Your own captures stay on your computer and are never sent to the server.

![The query log in Remote mode, with the server name and role in the sidebar](../../../assets/screenshots/remote-mode/query-log.png)

## Add a server

1. Open **Settings > Server**.
2. Under **Add a server**, enter the address, such as `https://querytap.example.com:7420`, and press **Check**. The app shows the server's version.
3. If the server uses a certificate from its own CA, the app shows the CA's fingerprint. Compare it with the fingerprint in the server's log. When they match, tick **The fingerprints match. Trust this CA.** The app then trusts that CA for this server only.
4. Give the server a name and choose how to connect:
   - **An API token** that your admin gave you. It starts with `qtp_`.
   - **Sign in with** your company account, when the server has [single sign-on](/docs/sso/). The app opens your browser to sign in.
5. Press **Save and connect** or **Save and sign in**.

![Adding a server: the version check, the CA fingerprint to compare and the choice of sign-in or API token](../../../assets/screenshots/remote-mode/add-server.png)

Tokens and sessions go to your OS keychain, never to QueryTap's settings. Saved servers are listed under **Saved servers**, ready to connect again. The app connects to one server at a time.

## While connected

The sidebar shows the server's name and your role instead of **Local mode**. Everything you see comes from the server, and live updates arrive as the server stores queries. When the app starts, it reconnects to the last server you used.

What you can do depends on your [role](/docs/server/#tokens-and-roles):

- **Viewers** see every value masked, and text search matches the masked text. Controls that change something are hidden or disabled.
- **Operators** can also explain queries, mute queries, tune rules and start or stop listeners.
- **Admins** can also edit listeners, masking, retention and auto-EXPLAIN.

Settings sections your role can't change show a note saying so. Exports come from the server, masked for viewers. A viewer can't export the results of a text search, since it runs on stored text.

[Ask AI](/docs/ask-ai/) uses your own provider when you have one. Without one, it uses the server's team key if the admin set one up.

## Go back to Local mode

Press **Back to Local mode** in **Settings > Server**. The app shows your own listeners and captures again, and they kept running the whole time.

![Settings > Server while connected, with the saved server and its pinned CA](../../../assets/screenshots/remote-mode/connected.png)

When you signed in with single sign-on, **Sign out** ends your session on the server and removes it from the keychain. **Remove** deletes a saved server and its token or session.

# Contributing to QueryTap

Thanks for your interest in QueryTap. This guide explains how to report problems, suggest ideas and send changes.

By taking part you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Ways to help

- **Ask or discuss** in [GitHub Discussions](https://github.com/86-88-Solutions/QueryTap/discussions). Use Discussions for questions, support and early ideas.
- **Report a bug** with the bug report form in [Issues](https://github.com/86-88-Solutions/QueryTap/issues/new/choose). Search first to avoid duplicates.
- **Request a feature** with the feature request form. Describe the problem you want solved, not only the solution.
- **Improve the docs.** Typos, unclear steps and missing examples are all worth a pull request.
- **Write code.** Look for issues labelled `good first issue` or `help wanted`.

Security problems go through private reporting. See [SECURITY.md](SECURITY.md).

## Before you start work

For anything larger than a small fix, comment on the issue (or open one) first so we agree on the approach. This saves you from building something we can't merge. Issues labelled `status: accepted` are ready for work.

## Development setup

QueryTap is a Rust and [Tauri](https://tauri.app/) app. The project is in early development and the build setup will land with the first code. This section will list the exact steps then. You will need:

- Rust stable (install with [rustup](https://rustup.rs/))
- Node.js LTS and npm, for the frontend
- The Tauri system prerequisites for your OS: <https://tauri.app/start/prerequisites/>
- Docker, to run PostgreSQL and MySQL/MariaDB for integration tests

## Pull requests

- **One change per pull request.** Keep each PR to one feature or one fix. Split unrelated changes into separate PRs. Small PRs get reviewed faster.
- **Branch from `main`** and keep your branch up to date with it.
- **Link the issue** your PR addresses, for example `Fixes #123`.
- **Add tests** for new behaviour and bug fixes where you can.
- **Update the docs** when you change behaviour users see.
- **Fill in the PR template** so reviewers know what changed and how you tested it.
- **Pass CI.** Run formatting, lints and tests locally before you push:

  ```sh
  cargo fmt --all
  cargo clippy --all-targets --all-features -- -D warnings
  cargo test --all
  ```

### Changelog

If your change affects users, add a line under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) in the same PR. Put it in the right group (Added, Changed, Deprecated, Removed, Fixed or Security), write it for users, link the docs page for the feature and add the PR number. For example:

```md
- Group similar queries in the query log. See [Query groups](https://querytap.app/docs/query-groups/). (#123)
```

Internal changes such as refactors, CI and tests don't need an entry.

### Commit messages

Write commit messages in the imperative mood, with a short summary line (about 72 characters or fewer), for example `Add MySQL COM_STMT_EXECUTE parsing`. Add a body when the reason for the change is not obvious.

We squash merge pull requests, so the PR title becomes the commit on `main`. Make the PR title a clear summary of the change.

## Handling sensitive data

QueryTap sees real database traffic. When you report bugs or write tests:

- Never paste real credentials, connection strings with passwords, or production data into issues, logs or fixtures.
- Mask or replace values in captures before you share them.

## Issue labels and triage

New issues get the `needs-triage` label. A maintainer reviews them, adds type and area labels, and removes `needs-triage`. Issues and PRs with no activity are marked stale and later closed. Labels such as `pinned`, `security` and `status: accepted` keep an issue open. If you think an issue was closed by mistake, comment and we will reopen it.

## Licence

QueryTap is dual licensed under MIT OR Apache-2.0. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in QueryTap, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.

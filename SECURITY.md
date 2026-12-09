# Security policy

QueryTap handles database traffic, credentials and captured query data, so we take security reports seriously.

## Supported versions

QueryTap is in early development and has no releases yet. Once releases start, we will fix security issues in the latest release only.

| Version         | Supported |
| --------------- | --------- |
| Latest release  | Yes       |
| Older releases  | No        |

## Reporting a vulnerability

**Do not open a public issue, discussion or pull request for a security problem.**

Report it privately through GitHub:

1. Go to the [Security tab](https://github.com/86-88-Solutions/QueryTap/security) of this repository.
2. Select **Report a vulnerability**.
3. Fill in the form.

Please include:

- The QueryTap version or commit, and your OS
- The database engine and version, if relevant
- Steps to reproduce, or a proof of concept
- The impact as you understand it

Leave real credentials and production data out of the report.

## What to expect

- We aim to acknowledge your report within 3 working days.
- We will keep you updated as we investigate and fix the issue.
- We will agree a disclosure date with you and publish a GitHub security advisory when a fix is out.
- We will credit you in the advisory unless you ask us not to.

## Scope

Examples of issues we want to hear about:

- Ways to read or change captured queries, results or stored credentials without access
- Proxy behaviour that weakens or bypasses TLS between the app and the database
- Data leaving the machine when it should not, including in AI explain requests
- Masking rules that fail to hide values they should hide
- Remote code execution, privilege escalation or injection in the app or its update process

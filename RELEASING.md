# Releasing QueryTap

Releases are built by the [Release workflow](.github/workflows/release.yml) when a version tag is pushed. The workflow builds installers for Windows, macOS and Linux and attaches them to a **draft** GitHub Release. A maintainer reviews the draft and publishes it.

## What gets built

| Platform              | Runner           | Target                     |
| --------------------- | ---------------- | -------------------------- |
| macOS (Apple silicon) | `macos-latest`   | `aarch64-apple-darwin`     |
| macOS (Intel)         | `macos-latest`   | `x86_64-apple-darwin`      |
| Linux x64             | `ubuntu-22.04`   | `x86_64-unknown-linux-gnu` |
| Windows x64           | `windows-latest` | `x86_64-pc-windows-msvc`   |

Linux builds run on Ubuntu 22.04 so the AppImage and `.deb` work on older glibc versions. The workflow also builds the headless `querytap-cli` binary for the same targets (a `.tar.gz`, or a `.zip` on Windows), the Tauri updater manifest (`latest.json`) and a `SHA256SUMS.txt` file.

It also builds the `querytapd` server for the same targets plus Linux arm64 (`aarch64-unknown-linux-gnu` on `ubuntu-22.04-arm`). Each archive holds the binary, the licences and a sample `querytapd.toml`; the Linux and macOS ones also hold the systemd unit from `packaging/querytapd/`.

When you publish the release, the [Docker image workflow](.github/workflows/docker.yml) builds `ghcr.io/86-88-solutions/querytapd` for `linux/amd64` and `linux/arm64` from the Linux archives and pushes it with the version, `X.Y` and `latest` tags (prereleases get the version tag only). To rebuild the image of a published release, open **Actions > Docker image > Run workflow** and enter the tag. After the first push, open the package under the organization's **Packages** and check that its visibility is public, so `docker pull` works without signing in.

## Release steps

1. Open a release PR that:
   - updates the version in `src-tauri/tauri.conf.json` (and `src-tauri/Cargo.toml` if you keep them in step)
   - adds the entries for the release to `CHANGELOG.md` (feature PRs don't edit it), writes them under `## [0.1.0] - YYYY-MM-DD` and checks each entry has a docs link
   - updates the version links at the bottom of `CHANGELOG.md`

   Merge it to `main`.
2. Start the release from GitHub: open **Actions > Release > Run workflow**, keep the branch on `main`, enter the version without the `v` (for example `0.1.0`) and run it. The workflow checks the version and changelog, tags the latest commit on `main` as `v0.1.0`, and builds the release in the same run.

   Or tag it yourself and push the tag. The tag must match the app version with a `v` prefix:

   ```sh
   git checkout main && git pull
   git tag -a v0.1.0 -m "QueryTap 0.1.0"
   git push origin v0.1.0
   ```

   Tags with a suffix (for example `v0.1.0-rc.1`) become prereleases. They build the current app version, so tag `v0.1.0-rc.1` while the app is still `0.1.0`. This keeps the Windows MSI happy, since it only accepts numeric versions. A prerelease uses the `Unreleased` section of the changelog if it has no section of its own.
3. If the `release` environment has required reviewers, approve the deployment in the workflow run.
4. When the run finishes, open the draft release, check the assets and notes, then publish it.

The workflow stops early if `src-tauri/tauri.conf.json` is missing, the tag does not match the app version, the tag already exists (Run workflow only), `CHANGELOG.md` has no section for the version, or Run workflow starts from a branch other than `main` or `release/X.Y`.

## Patch releases and backports

New work always merges to `main`. To ship a fix (or a small feature) in a patch release of the current version, for example 0.1.1 after 0.1.0, add the `backport` label to its pull request before it merges. If you add it after the merge, open **Actions > Backport > Run workflow** and enter the pull request number.

When a pull request with the label merges (or you run it by hand), the [Backport workflow](.github/workflows/backport.yml):

1. Finds the latest published release, for example `v0.1.0`.
2. Creates the `release/0.1` branch from that tag if it doesn't exist yet.
3. Cherry-picks the squash commit onto a new `backport/<PR>-to-release-0.1` branch and opens a pull request into `release/0.1`, titled like the original with `(backport 0.1)` at the end.
4. Comments on the original pull request with a link to the backport.

Things to know:

- **CI does not start by itself on backport pull requests.** GitHub doesn't run workflows for pull requests opened by GitHub Actions. Close and reopen the backport pull request to run CI and the PR title check.
- **`CHANGELOG.md` conflicts often**, because `Unreleased` on `main` holds entries that aren't on the release branch. When that file is the only conflict, the workflow leaves it out and lists the entry in the backport pull request, so you can add it there or in the release pull request.
- **Other conflicts** stop the workflow. It comments on the original pull request with the commands to cherry-pick by hand.
- **Changes to workflow files** can't be pushed by GitHub Actions. Backport those by hand with the same commands.
- **The repository setting** "Allow GitHub Actions to create and approve pull requests" must be on, in **Settings > Actions > General > Workflow permissions**, or opening the backport pull request fails.

To cut the patch release:

1. Merge the backport pull requests into `release/0.1`.
2. Open a release pull request into `release/0.1` that bumps the version to `0.1.1` in `Cargo.toml`, `src-tauri/tauri.conf.json` and `package.json` (and `Cargo.lock` and `package-lock.json`), and renames `## [Unreleased]` in `CHANGELOG.md` to `## [0.1.1] - YYYY-MM-DD` with a version link at the bottom. Merge it.
3. Open **Actions > Release > Run workflow**, pick the `release/0.1` branch, enter `0.1.1` and run it. A `release/0.1` branch only releases `0.1.x` versions.
4. Publish the draft release as usual. If a newer minor version is already out (for example 0.2.0), untick **Set as the latest release**, because the Backport workflow targets the latest release.
5. Open a pull request on `main` that adds the `## [0.1.1]` section and its link to `CHANGELOG.md` and removes those entries from `Unreleased`, so the next release doesn't list them again.

After 0.2.0 is published, new backports go to `release/0.2` instead.

## Release notes and the changelog

`CHANGELOG.md` is the source of truth for what changed. The release workflow copies the section for the tagged version into the GitHub release notes and adds a link to the [changelog page](https://querytap.app/docs/changelog/). The website builds the same file into that page, so the repo, the release and the docs always match.

To preview the notes for a version locally:

```sh
.github/scripts/changelog-section.sh 0.1.0
```

## The `release` environment

Create an environment named `release` in **Settings > Environments**:

- Add yourself (or the maintainers team) as a **required reviewer**.
- Under **Deployment branches and tags**, allow the `main` branch, branches matching `release/*`, and tags matching `v*`. Run workflow builds from the branch, and a pushed tag builds from the tag.
- Store the signing secrets below in this environment, not as repository secrets, so only approved release runs can read them.

## Signing secrets

All secrets are optional. The workflow passes each one to the build only when it is set, so unsigned builds work until you add them. Unsigned builds trigger Gatekeeper on macOS and SmartScreen on Windows.

### Tauri updater

Needed when the app uses the Tauri updater plugin (`bundle.createUpdaterArtifacts` in `tauri.conf.json`).

| Secret                                | Value                                                      |
| ------------------------------------- | ---------------------------------------------------------- |
| `TAURI_SIGNING_PRIVATE_KEY`           | Private key from `npm run tauri signer generate`           |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`  | Password for that key                                      |

Put the matching public key in `plugins.updater.pubkey` in `tauri.conf.json`. Keep a backup of the private key. Losing it means existing installs can't verify updates.

### macOS signing and notarisation

Needs an Apple Developer Program membership and a **Developer ID Application** certificate.

| Secret                       | Value                                                              |
| ---------------------------- | ------------------------------------------------------------------ |
| `APPLE_CERTIFICATE`          | The `.p12` export of the certificate, base64 encoded               |
| `APPLE_CERTIFICATE_PASSWORD` | Password used when exporting the `.p12`                            |
| `APPLE_SIGNING_IDENTITY`     | For example `Developer ID Application: Your Name (TEAMID)`         |
| `APPLE_ID`                   | Apple ID email used for notarisation                               |
| `APPLE_PASSWORD`             | An app-specific password for that Apple ID                         |
| `APPLE_TEAM_ID`              | Your 10 character team ID                                          |

Encode the certificate with `base64 -i certificate.p12 | pbcopy`.

### Windows signing

| Secret                         | Value                                           |
| ------------------------------ | ----------------------------------------------- |
| `WINDOWS_CERTIFICATE`          | The `.pfx` code signing certificate, base64 encoded |
| `WINDOWS_CERTIFICATE_PASSWORD` | Password for the `.pfx`                         |

Also set `bundle.windows.certificateThumbprint`, `digestAlgorithm` (`sha256`) and `timestampUrl` in `tauri.conf.json`. If you use Azure Trusted Signing instead of a `.pfx`, set `bundle.windows.signCommand` and add the Azure credentials as secrets. See the [Tauri Windows signing guide](https://v2.tauri.app/distribute/sign/windows/).

## Fixing a failed release

- If one platform fails, use **Re-run failed jobs** in the workflow run. The draft release keeps the assets from jobs that passed.
- To start again, delete the draft release and the tag, fix the problem, then tag again:

  ```sh
  git push --delete origin v0.1.0
  git tag -d v0.1.0
  ```

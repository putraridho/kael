# Release checklist

What to check before pressing "Run workflow" on `release-kael`. The workflow refuses a
commit that ci has not passed in full (`scripts/require-ci-green.sh`), but it cannot try the
installers for you.

## Before you release

1. The commit is on `main`, merged through a pull request, and its ci run on `main` is green.
   A pull request's run skips areas the branch did not touch, so it does not count. Neither run
   builds macOS or Windows: the release workflow does, and lints them, before it publishes.
2. The version is bumped in `Cargo.toml` (`[package]` and `[workspace.package]`), with
   `Cargo.lock` committed with it, and `xtask/Cargo.lock` too: it pins the engine crates xtask
   uses, and `cargo xtask` runs `--locked`, so CI fails until it is refreshed with
   `cargo metadata --manifest-path xtask/Cargo.toml --format-version 1 > /dev/null`. The same goes
   for `turnout/Cargo.lock`, with `turnout/Cargo.toml`.
3. `## Unreleased` in `CHANGELOG.md` is moved under the new version, per
   `docs/changelog-guide.md`. The release is its own pull request (`release/X.Y.Z`).
4. Run the workflow with **dry run** ticked first, on `main`: it is the first macOS and Windows
   build of everything merged since the last release, so leave time for a fix. Download the artifacts and install
   one per platform you can reach: the macOS `.pkg`, the Linux `.deb` or `.rpm`, the Windows
   `.msi`. `kael --version` (and `jev-code --version`) must print the new version.
5. Run the workflow again without dry run.

## Signing and notarizing macOS builds

Without these secrets the macOS programs and the `.pkg` are signed ad hoc only:
Gatekeeper warns "could not verify" when they are downloaded through a browser. To sign and
notarize, add these repository secrets (Settings, Secrets and variables, Actions):

| Secret | What it is |
| --- | --- |
| `APPLE_CERTIFICATE` | base64 of a `.p12` holding a "Developer ID Application" identity (and "Developer ID Installer" for the `.pkg`) |
| `APPLE_CERTIFICATE_PASSWORD` | the `.p12`'s password |
| `APPLE_SIGNING_IDENTITY` | e.g. `Developer ID Application: Name (TEAMID)` |
| `APPLE_INSTALLER_SIGNING_IDENTITY` | e.g. `Developer ID Installer: Name (TEAMID)` |
| `APPLE_ID` | the Apple ID that notarizes |
| `APPLE_PASSWORD` | an app-specific password for that Apple ID |
| `APPLE_TEAM_ID` | the 10-character team id |

They need a paid Apple Developer Program membership. The release workflow picks them up on
its own when present; nothing else changes.

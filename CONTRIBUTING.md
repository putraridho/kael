# Contributing to Kael

Contributions are welcome. Keep changes focused, tested, and aligned with the architecture in [`AGENTS.md`](AGENTS.md) and [`docs/architecture/DDD.md`](docs/architecture/DDD.md).

## What we welcome

- **Bug fixes** — Small, tested fixes to `kael`, `kael-claude`, or the routing core.
- **Clear bug reports** — Use the bug report template and include a minimal repro plus `kael doctor` output.
- **Focused improvements** — Open an issue first to align on scope before building new features or provider integrations.

## Before you open a pull request

1. Open an issue first unless the fix is small and self-evident.
2. Read [`AGENTS.md`](AGENTS.md) for the workspace layout, DDD/SOLID rules, and commands. Run `scripts/check.sh` locally before submitting.
3. Keep each PR focused on a single topic, branched from `origin/main`.
4. Add a bullet under `## Unreleased` in [`CHANGELOG.md`](CHANGELOG.md) for any user-visible change (see [`docs/changelog-guide.md`](docs/changelog-guide.md)).
5. Fill out the pull request template completely and set PR metadata (assignee, labels, projects, milestone, and development).

## Style

- Match the voice of the repo: direct, concrete, zero fluff.
- Every crate compiles warning-free (`RUSTFLAGS=-D warnings`) on Linux and macOS.

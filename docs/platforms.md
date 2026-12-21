# Platforms

| Platform | Status                                                                                                                                                                                                                             |
| -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| macOS    | Developed and tested here: build, unit tests and the PTY suite.                                                                                                                                                                    |
| Linux    | Same code paths as macOS; built, tested and run through the PTY suite in CI.                                                                                                                                                       |
| Windows  | Native, **experimental**: it builds and passes clippy in CI (a hard check), and releases include `windows-x86_64` and 32-bit `windows-i686` (an `.msi` and a `.zip` each; CI checks both). It has not been run by a person on a Windows machine yet, and the unit tests run only on a manual CI run (Actions → ci → Run workflow; some still assume `sh`). See "Windows" below. |

Notes

- Needs `git` on the PATH, and at least one provider CLI (`claude`, `codex`, `gemini`, `grok`).
- `/pr` uses the GitHub CLI `gh` only if it is installed and signed in; otherwise it prints the
  title and body.
- Shift-Enter needs terminal help: run `/terminal-setup`.

## Windows

What works by design (and is checked by compiling for Windows, not yet by using it): the
terminal reads keys through the Windows console (approval questions, typing ahead during a turn,
`/resume` and `/mcp` pickers, terminal size), `!command` and hooks run through `cmd /C`, a
turn's process tree is stopped with `taskkill /T`, `HOME` falls back to `USERPROFILE`, provider
CLIs are found as `name.exe` / `name.cmd`, and `/update` replaces a running program by renaming
it aside.

Install: `irm https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.ps1 | iex`.
It runs the release's MSI for 64-bit or 32-bit Windows, which puts `kael.exe`, `kael-claude.cmd`
and the rest (and the orchestrate mod) in `Program Files\Kael` and adds it to `PATH`; with
`-Portable` it unpacks the zip into `%USERPROFILE%\.local\bin` instead, without administrator
rights. Settings and state use the same `.local` folders as on Unix, under `%USERPROFILE%`.
Uninstall with `install-release.ps1 -Uninstall [-Portable] [-Dest <folder>]` (Portable removes the
per-user copy only); Windows' Installed apps removes the MSI too, and `/uninstall` inside Kael
removes a portable copy.

Known gaps:

- Commands you give to `!`, hooks and `/orchestrate` checks are `cmd` commands, not `sh`.
- `kael-claude` is a PowerShell script (`kael-claude.cmd` starts it); `scripts/install.sh` and
  updating a source checkout are Unix only.
- Bracketed paste is not available in the console, so a multi-line paste while typing ahead
  arrives as separate keys (Enter inside it is kept as a new line when it arrives in one batch).
- Whether each provider CLI (`claude`, `codex`, `grok`, `gemini`) behaves the same on Windows is
  not verified. Run `kael doctor` first.
- The PTY test suite does not run on Windows.

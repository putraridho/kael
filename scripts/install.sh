#!/usr/bin/env bash
# Build jev-router (optimised, incremental `local` profile) and install kael, kael-ask, kael-chat,
# kael-gateway, kael-claude and the delegate tool that kael's orchestration needs.
#
#   scripts/install.sh [dest]        dest defaults to ~/.local/bin
#   scripts/install.sh --uninstall [dest]
#
# `--uninstall` removes the programs and the kael-orchestrate mod that this script installs,
# and leaves your settings, API key, sessions and audit log alone. It needs no build.
#
# The delegate tool is installed as `kael-delegate-mcp` next to `kael`, which is where
# `/orchestrate` looks for it (orchestrate::beside); JEV_DELEGATE_BIN overrides the path.
#
# Each program's older name (jev-code, jev-ask, jev-delegate-mcp, jev-chat, jev-gateway,
# jev-claude) is a link to it, so scripts and habits from before the rename keep working.
set -euo pipefail
cd "$(dirname "$0")/.."
mode=install
case "${1-}" in
  --uninstall) mode=uninstall; shift ;;
esac
[ "$#" -le 1 ] || { echo "usage: scripts/install.sh [--uninstall] [dest]" >&2; exit 1; }
dest="${1:-$HOME/.local/bin}"
mods="${XDG_DATA_HOME:-$HOME/.local/share}/kael/mods"
# Where installs from before the rename put the mod, as jev-orchestrate.
old_mods="${XDG_DATA_HOME:-$HOME/.local/share}/jev-router/mods"
programs="kael kael-ask kael-delegate-mcp kael-chat kael-gateway kael-claude kael-grep"
old_programs="jev-code jev-ask jev-delegate-mcp jev-chat jev-gateway jev-claude jev-grep"

if [ "$mode" = uninstall ]; then
  pkill -x kael-gateway 2>/dev/null || true
  pkill -x jev-gateway 2>/dev/null || true
  status=0
  for p in $programs $old_programs; do
    rm -f -- "$dest/$p" || status=1
  done
  rm -rf -- "$mods/kael-orchestrate" "$old_mods/jev-orchestrate" || status=1
  echo "uninstalled kael, kael-ask, kael-delegate-mcp, kael-chat, kael-gateway and kael-claude, and their older jev-* names, from $dest"
  echo "removed the kael-orchestrate mod from $mods"
  echo "kept your settings, API key, sessions and audit log (~/.kael.env and ~/.local/state/kael)"
  exit "$status"
fi
# The `local` profile is release with incremental builds: a reinstall after a small change
# takes seconds instead of a full optimised rebuild.
cargo build --profile local --bin code --bin ask --bin chat --bin gateway --bin delegate_mcp --bin kael-grep
# Each program is written beside its place and renamed over it, so a link left there by an
# earlier install (kael used to point at jev-code) is replaced, not written through.
put() {
  install -Dm755 "$1" "$dest/.$2.new"
  mv -f -- "$dest/.$2.new" "$dest/$2"
}
put target/local/code kael
put target/local/ask kael-ask
put target/local/delegate_mcp kael-delegate-mcp
put target/local/chat kael-chat
put target/local/gateway kael-gateway
put target/local/kael-grep kael-grep
put scripts/kael-claude kael-claude
set -- $programs
for old in $old_programs; do
  ln -sfn "$1" "$dest/.$old.new"
  mv -f -- "$dest/.$old.new" "$dest/$old"
  shift
done
# The orchestrate-mode mod, loaded by kael-claude with --plugin-dir.
mkdir -p "$mods"
rm -rf "$mods/kael-orchestrate.new"
cp -r mods/kael-orchestrate "$mods/kael-orchestrate.new"
rm -rf "$mods/kael-orchestrate"
mv "$mods/kael-orchestrate.new" "$mods/kael-orchestrate"
rm -rf "$old_mods/jev-orchestrate"
# Restart a running gateway so it picks up the new binary.
pkill -x kael-gateway 2>/dev/null || true
pkill -x jev-gateway 2>/dev/null || true
echo "installed kael, kael-ask, kael-delegate-mcp, kael-chat, kael-gateway, kael-claude and kael-grep in $dest (each also under its older jev-* name), and the kael-orchestrate mod in $mods"
case ":$PATH:" in
  *":$dest:"*) ;;
  *) echo "note: $dest is not on your PATH; add it to run kael from anywhere" ;;
esac
echo "next: run kael (it asks once for a Jev key, which is optional; kael key adds or changes it later), or kael doctor to check the setup"

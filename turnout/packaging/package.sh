#!/usr/bin/env bash
# Build Turnout's installers from an already built `turnout` binary.
#
#   turnout/packaging/package.sh <profile> <formats> <out-dir>
#
# <profile> is the cargo profile the binary was built with (`dist` for a release, see
# [profile.dist] in turnout/Cargo.toml; `release` works too). <formats> is a comma list of:
# deb, appimage, rpm (Linux), app, dmg (macOS), nsis, wix (Windows). The installers land in
# <out-dir> as Turnout_<version>_<arch>.<ext>.
#
# Needs cargo-packager (`cargo install cargo-packager --locked --version =0.11.8`) and jq;
# `rpm` also needs cargo-generate-rpm (`--version =0.21.1`). The version is the one in
# turnout/Cargo.toml [workspace.package], so a release has one place to bump.
# Set TURNOUT_SIGNING_IDENTITY to sign the macOS app with that identity (ad hoc, "-",
# otherwise). Under CI=true cargo-packager skips Finder's layout of the .dmg window, so this
# script clears CI for it. Set TURNOUT_TARGET to the target triple of a cross-built binary: it
# is then read from target/<triple>/<profile>.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"
profile="${1:?usage: package.sh <profile> <formats> <out-dir>}"
formats="${2:?usage: package.sh <profile> <formats> <out-dir>}"
mkdir -p "${3:?usage: package.sh <profile> <formats> <out-dir>}"
out="$(cd "$3" && pwd)"
# Windows' cargo-packager is a native program: hand it C:/ paths, not Git Bash's /c/ ones.
winpath() { if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s\n' "$1"; fi; }
target="${TURNOUT_TARGET:-}"
bindir="$root/target/${target:+$target/}$profile"
[ -f "$bindir/turnout" ] || [ -f "$bindir/turnout.exe" ] || { echo "no built turnout in $bindir" >&2; exit 1; }

version="$(awk -F'"' '/^\[workspace.package\]/{f=1;next} /^\[/{f=0} f && /^version/{print $2; exit}' "$root/Cargo.toml")"
[ -n "$version" ] || { echo "no version in $root/Cargo.toml" >&2; exit 1; }

# cargo-packager fetches AppImage's helper tools the first time and saves them mode 764, which
# the newest appimagetool refuses ("AppRun" must be readable by everyone). Fetching them here
# with mode 755 makes it skip its own download.
seed_appimage_tools() {
  local arch tools base="https://github.com/tauri-apps/binary-releases/releases/download"
  arch="$(uname -m)"
  tools="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage"
  mkdir -p "$tools"
  fetch() { [ -f "$tools/$1" ] || { curl -fsSL --proto '=https' -o "$tools/$1" "$2" && chmod 755 "$tools/$1"; }; }
  fetch "AppRun-$arch" "$base/apprun-old/AppRun-$arch"
  fetch "linuxdeploy-$arch.AppImage" "$base/linuxdeploy/linuxdeploy-$arch.AppImage"
  fetch linuxdeploy-plugin-appimage.AppImage "https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/continuous/linuxdeploy-plugin-appimage-$arch.AppImage"
}

want_rpm=0
packager_formats=()
IFS=, read -r -a requested <<<"$formats"
for f in "${requested[@]}"; do
  if [ "$f" = rpm ]; then want_rpm=1; else packager_formats+=("$f"); fi
  if [ "$f" = appimage ]; then seed_appimage_tools; fi
done

if [ "${#packager_formats[@]}" -gt 0 ]; then
  config="$(jq -c --arg v "$version" --arg bin "$(winpath "$bindir")" --arg id "${TURNOUT_SIGNING_IDENTITY:-}" \
    '.version = $v | .binariesDir = $bin | if $id != "" then .macos.signingIdentity = $id else . end' "$here/packager.json")"
  joined="$(IFS=,; echo "${packager_formats[*]}")"
  # Paths in the config (icons, desktop template, dmg background) are relative to this folder.
  (cd "$here" && CI=false cargo packager --config "$config" --formats "$joined" --out-dir "$(winpath "$out")" ${target:+--target "$target"})
fi

if [ "$want_rpm" = 1 ]; then
  (cd "$root" && cargo generate-rpm -p crates/app --profile "$profile" --metadata-overwrite packaging/rpm.toml -o "$out")
fi
# One spelling for every file: Turnout_<version>_<arch>.<ext> (the packages inside are named
# `turnout`).
for f in "$out"/turnout[_-]*; do
  [ -f "$f" ] || continue
  name="$(basename "$f")"
  mv -- "$f" "$out/Turnout${name#turnout}"
done
rm -rf "$out/.cargo-packager"
ls -la "$out"

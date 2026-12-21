#!/usr/bin/env bash
# Checks a built .dmg on macOS (Flashboard's, or Turnout's when its app name and packager.json
# are given): no license prompt, a sealed app signature, and the window laid out as the
# packager.json asks (cargo xtask check-dmg).
#   scripts/check-dmg.sh <file.dmg> [<App name> <packager.json>]
set -euo pipefail
dmg="${1:?usage: check-dmg.sh <file.dmg> [<App name> <packager.json>]}"
root="$(cd "$(dirname "$0")/.." && pwd)"
app="${2:-Flashboard}"
config="${3:-$root/dashboard/native/packaging/packager.json}"
# The .dmg has no license agreement to accept: hdiutil would ask for it on stdin, which under
# `curl | sh` is the install script, so the scripted install would be cancelled.
if hdiutil imageinfo "$dmg" | grep -q 'Software License Agreement: true'; then
    echo "::error::the .dmg carries a license agreement; remove licenseFile in packager.json"; exit 1
fi
mnt="$(mktemp -d)/dmg"
hdiutil attach -nobrowse -readonly -mountpoint "$mnt" "$dmg" < /dev/null > /dev/null
trap 'hdiutil detach "$mnt" > /dev/null || true' EXIT
# A downloaded app whose bundle isn't sealed is "damaged and can't be opened".
codesign --verify --deep --strict --verbose=2 "$mnt/$app.app"
cargo run --quiet --manifest-path "$root/xtask/Cargo.toml" -- check-dmg "$mnt" "$config"

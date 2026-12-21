#!/usr/bin/env bash
# Checks a built macOS .dmg: no license prompt, the app inside, and a sealed app signature.
#   scripts/check-dmg.sh <file.dmg> <App name> [packager.json]
# The packager.json argument is accepted for the release workflows' call and not read: the
# window layout check that used it went with Flashboard.
set -euo pipefail
dmg="${1:?usage: check-dmg.sh <file.dmg> <App name> [packager.json]}"
app="${2:?usage: check-dmg.sh <file.dmg> <App name> [packager.json]}"
# The .dmg has no license agreement to accept: hdiutil would ask for it on stdin, which under
# `curl | sh` is the install script, so the scripted install would be cancelled.
if hdiutil imageinfo "$dmg" | grep -q 'Software License Agreement: true'; then
    echo "::error::the .dmg carries a license agreement; remove licenseFile in packager.json"; exit 1
fi
mnt="$(mktemp -d)/dmg"
hdiutil attach -nobrowse -readonly -mountpoint "$mnt" "$dmg" < /dev/null > /dev/null
trap 'hdiutil detach "$mnt" > /dev/null || true' EXIT
test -d "$mnt/$app.app" || { echo "::error::$app.app is not in the .dmg"; exit 1; }
# A downloaded app whose bundle isn't sealed is "damaged and can't be opened".
codesign --verify --deep --strict --verbose=2 "$mnt/$app.app"

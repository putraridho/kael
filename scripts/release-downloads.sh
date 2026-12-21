#!/usr/bin/env bash
# Print the "which file do I download" table for a release's notes, from the files in a folder.
#
#   scripts/release-downloads.sh <dist-dir> <release-tag>
#
# Used by release.yml: every installer and archive in <dist-dir> gets a row naming the system and
# architecture it is for, linked to the release's download URL. Checksum files (.sha256) are not
# listed; the note under the table says each file has one. Nor are the jev-code-* copies, which
# are there only for the /update of releases from before the rename.
set -euo pipefail
dist="${1:?usage: release-downloads.sh <dist-dir> <release-tag>}"
tag="${2:?usage: release-downloads.sh <dist-dir> <release-tag>}"
base="https://github.com/${GITHUB_REPOSITORY:-putraridho/kael}/releases/download/$tag"

# "<order>|<system>|<arch order>|<architecture>|<kind>" for a file name, or nothing for a file not listed.
classify() {
  local f="$1" arch
  case "$f" in
    *x86_64* | *amd64* | *_x64[-_.]*) arch="1|x86_64 (64-bit)" ;;
    *aarch64* | *arm64*) arch="2|ARM64" ;;
    *i686* | *_x86[-_.]*) arch="3|x86 (32-bit)" ;;
    *) arch="4|any" ;;
  esac
  case "$f" in
    *.sha256 | jev-code-*) ;;
    *.deb) echo "1|Linux: Debian, Ubuntu, Mint|$arch|installer (.deb)" ;;
    *.rpm) echo "2|Linux: Fedora, RHEL, openSUSE|$arch|installer (.rpm)" ;;
    *.AppImage) echo "3|Linux: any distribution|$arch|portable app (.AppImage)" ;;
    *linux*.tar.gz) echo "4|Linux: any distribution|$arch|archive (.tar.gz)" ;;
    *.pkg) echo "5|macOS|${arch/ARM64/Apple Silicon}|installer (.pkg)" ;;
    *.dmg) echo "5|macOS|${arch/ARM64/Apple Silicon}|disk image (.dmg)" ;;
    *.app.tar.gz) echo "6|macOS|${arch/ARM64/Apple Silicon}|app archive (.app.tar.gz)" ;;
    *macos*.tar.gz) echo "6|macOS|${arch/ARM64/Apple Silicon}|archive (.tar.gz)" ;;
    *.msi) echo "7|Windows|$arch|installer (.msi)" ;;
    *-setup.exe) echo "7|Windows|$arch|installer (.exe)" ;;
    *.zip) echo "8|Windows|$arch|archive (.zip)" ;;
  esac
}

echo "### Downloads"
echo
echo "| System | Architecture | Kind | File |"
echo "| --- | --- | --- | --- |"
for path in "$dist"/*; do
  f="$(basename "$path")"
  row="$(classify "$f")"
  if [ -n "$row" ]; then printf '%s|%s\n' "$row" "$f"; fi
done | sort -t '|' -k1,1n -k3,3n -k5,5 | while IFS='|' read -r _ system _ arch kind f; do
  echo "| $system | $arch | $kind | [\`$f\`]($base/$f) |"
done
echo
echo "Each file has a \`.sha256\` beside it. Not sure? The install scripts in the README pick the right file for you."

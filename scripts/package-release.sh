#!/usr/bin/env bash
# Package a release build into the archive `/update` downloads, and its checksum.
#
#   scripts/package-release.sh <tag> <platform> [out-dir]
#
# Run it after `JEV_RELEASE_BUILD=1 cargo build --release --locked --bin code --bin ask --bin chat
# --bin gateway --bin delegate_mcp --bin kael-grep`. <platform> is linux-x86_64, linux-aarch64, macos-x86_64,
# macos-aarch64, windows-x86_64 or windows-i686. The programs are read from $JEV_BIN_DIR
# (default target/release; target/<triple>/release for a cross build). It writes <out-dir>/kael-<tag>-<platform>.tar.gz (a .zip for
# Windows) and the same name + .sha256. The names, the folder inside and the files must match
# crates/common/tui/src/app/release_update.rs.
#
# It also writes the same archive as jev-code-<tag>-<platform>, with the folder inside named so,
# and its .sha256: the /update of releases from before the rename (1.58 and earlier) looks for
# that name only. The release notes' download table leaves those copies out.
set -euo pipefail
cd "$(dirname "$0")/.."
tag="${1:?usage: package-release.sh <tag> <platform> [out-dir]}"
platform="${2:?usage: package-release.sh <tag> <platform> [out-dir]}"
out="${3:-dist}"
bin="${JEV_BIN_DIR:-target/release}"
name="kael-$tag-$platform"
old_name="jev-code-$tag-$platform"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name/mods" "$out"
out="$(cd "$out" && pwd)"
# Each program under its name and, as a plain copy, under its older jev-* name: the /update of
# 1.58 and earlier installs only the old names and refuses an archive without them as files.
# Newer updaters link the old names on Linux and macOS and keep the copies on Windows.
programs="code:kael:jev-code ask:kael-ask:jev-ask delegate_mcp:kael-delegate-mcp:jev-delegate-mcp chat:kael-chat:jev-chat gateway:kael-gateway:jev-gateway kael-grep:kael-grep:jev-grep"
case "$platform" in
  windows-*)
    for p in $programs; do
      from="${p%%:*}"; rest="${p#*:}"; new="${rest%%:*}"; old="${rest#*:}"
      install -m755 "$bin/$from.exe" "$stage/$name/$new.exe"
      install -m755 "$bin/$from.exe" "$stage/$name/$old.exe"
    done
    install -m755 scripts/kael-claude.cmd "$stage/$name/kael-claude.cmd"
    install -m755 scripts/kael-claude.ps1 "$stage/$name/kael-claude.ps1"
    sed 's/kael-claude\.ps1/jev-claude.ps1/' scripts/kael-claude.cmd > "$stage/$name/jev-claude.cmd"
    install -m755 scripts/kael-claude.ps1 "$stage/$name/jev-claude.ps1"
    archive="$name.zip"
    ;;
  *)
    for p in $programs; do
      from="${p%%:*}"; rest="${p#*:}"; new="${rest%%:*}"; old="${rest#*:}"
      install -m755 "$bin/$from" "$stage/$name/$new"
      install -m755 "$bin/$from" "$stage/$name/$old"
    done
    install -m755 scripts/kael-claude "$stage/$name/kael-claude"
    install -m755 scripts/kael-claude "$stage/$name/jev-claude"
    archive="$name.tar.gz"
    ;;
esac
cp -r mods/kael-orchestrate "$stage/$name/mods/kael-orchestrate"
install -m644 LICENSE "$stage/$name/LICENSE"
install -m644 NOTICE "$stage/$name/NOTICE"
# Pack the staged folder, named <dir>, into <dir>.<extension> with its checksum.
pack() {
  local dir="$1" file="$1.${archive#"$name".}"
  rm -f "$out/$file"
  case "$file" in
    *.zip) (cd "$stage" && 7z a -tzip -bso0 "$out/$file" "$dir") ;;
    *) tar -czf "$out/$file" -C "$stage" "$dir" ;;
  esac
  (
    cd "$out"
    if command -v sha256sum >/dev/null; then sha256sum "$file"; else shasum -a 256 "$file"; fi > "$file.sha256"
  )
  echo "wrote $out/$file and $file.sha256"
}
pack "$name"
mv "$stage/$name" "$stage/$old_name"
pack "$old_name"

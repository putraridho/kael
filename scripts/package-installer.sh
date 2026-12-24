#!/usr/bin/env bash
# Build the native installers for one platform from the archive package-release.sh wrote, and
# their checksums.
#
#   scripts/package-installer.sh <tag> <platform> [dist-dir]
#
# Run it after scripts/package-release.sh <tag> <platform> <dist-dir>; the archive is the one
# source of what a release holds, so every installer carries exactly its files.
#   linux-x86_64, linux-aarch64  kael-<tag>-<platform>.deb (Debian, Ubuntu) and .rpm (Fedora,
#                                RHEL, openSUSE): the programs in /usr/bin, the kael-orchestrate mod
#                                in /usr/share/kael/mods. Needs dpkg-deb and rpmbuild.
#   macos-x86_64, macos-aarch64  kael-<tag>-<platform>.pkg: the programs in /usr/local/bin,
#                                the mod in /usr/local/share/kael/mods. Needs pkgbuild and
#                                productbuild (Xcode command line tools). The same file is also
#                                written as jev-code-<tag>-<platform>.pkg, which the /update of
#                                1.58 and earlier looks for on macOS.
# Windows installers are built by scripts/package-msi.ps1.
#
# The programs are kael, kael-ask, kael-delegate-mcp, kael-chat, kael-gateway, kael-claude and kael-grep, and
# each older jev-* name is a link to its program, so scripts from before the rename keep working.
# The .deb and .rpm are the package `kael`, which takes the place of the older `jev-code` package
# when installed over it. The macOS package keeps its identifier dev.jev.code, so an install
# from before the rename and its update share one receipt (`pkgutil --forget dev.jev.code`).
#
# Each package also installs <prefix>/share/kael/package naming its kind, so `/update`
# leaves a package-owned copy to the package manager (crates/common/tui/src/app/release_update.rs).
#
# macOS signing is optional and driven by the environment: with APPLE_INSTALLER_SIGNING_IDENTITY
# set (a "Developer ID Installer" identity in the default keychain) the .pkg is signed, and with
# APPLE_ID, APPLE_PASSWORD (an app-specific password) and APPLE_TEAM_ID also set it is notarized
# and stapled. The programs themselves are signed before packaging (release.yml).
set -euo pipefail
cd "$(dirname "$0")/.."
tag="${1:?usage: package-installer.sh <tag> <platform> [dist-dir]}"
platform="${2:?usage: package-installer.sh <tag> <platform> [dist-dir]}"
dist="${3:-dist}"
dist="$(cd "$dist" && pwd)"
name="kael-$tag-$platform"
old_name="jev-code-$tag-$platform"
archive="$dist/$name.tar.gz"
[ -f "$archive" ] || { echo "no $archive; run scripts/package-release.sh first" >&2; exit 1; }

# Package versions cannot hold `-`; `~` sorts a pre-release before its release in both dpkg and rpm.
version="${tag#v}"
version="${version//-/\~}"
summary="Terminal coding agent that routes each turn across Claude, Codex, Gemini, Grok and DeepSeek"
homepage="https://github.com/putraridho/kael"
maintainer="putraridho <putraridho@users.noreply.github.com>"
programs=(kael kael-ask kael-delegate-mcp kael-chat kael-gateway kael-claude kael-grep)
old_programs=(jev-code jev-ask jev-delegate-mcp jev-chat jev-gateway jev-claude jev-grep)

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
tar -xzf "$archive" -C "$work"
src="$work/$name"

checksum() {
  (
    cd "$dist"
    if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi > "$1.sha256"
  )
  echo "wrote $dist/$1 and $1.sha256"
}

# Lay the release out under <root><prefix>: bin/, share/kael/{mods,package}, share/doc.
stage() {
  local root="$1" prefix="$2" kind="$3"
  install -d "$root$prefix/bin" "$root$prefix/share/kael/mods" "$root$prefix/share/doc/kael"
  local i
  for i in "${!programs[@]}"; do
    install -m755 "$src/${programs[$i]}" "$root$prefix/bin/${programs[$i]}"
    ln -s "${programs[$i]}" "$root$prefix/bin/${old_programs[$i]}"
  done
  cp -R "$src/mods/kael-orchestrate" "$root$prefix/share/kael/mods/kael-orchestrate"
  printf '%s\n' "$kind" > "$root$prefix/share/kael/package"
  chmod 644 "$root$prefix/share/kael/package"
  install -m644 README.md "$root$prefix/share/doc/kael/README.md"
  install -m644 CHANGELOG.md "$root$prefix/share/doc/kael/CHANGELOG.md"
  install -m644 "$src/LICENSE" "$root$prefix/share/doc/kael/LICENSE"
  install -m644 "$src/NOTICE" "$root$prefix/share/doc/kael/NOTICE"
  cat > "$root$prefix/share/doc/kael/copyright" <<EOF
Kael $tag (formerly jev-code)
Source: $homepage
Copyright: 2026 Ridho (putraridho)
License: Apache-2.0
EOF
  chmod 644 "$root$prefix/share/doc/kael/copyright"
}

# The newest glibc symbol version the programs use: the oldest glibc they run on.
glibc_floor() {
  local f
  for f in "${programs[@]}"; do
    [ "$f" = kael-claude ] && continue
    objdump -T "$src/$f" 2>/dev/null | grep -o 'GLIBC_[0-9][0-9.]*' || true
  done | sed 's/GLIBC_//' | sort -uV | tail -n 1
}

build_deb() {
  local arch="$1" root="$work/deb" glibc deps size out
  stage "$root" /usr deb
  glibc="$(glibc_floor)"
  deps="libc6${glibc:+ (>= $glibc)}, libgcc-s1, curl, tar"
  size="$(du -sk "$root/usr" | cut -f1)"
  install -d "$root/DEBIAN"
  cat > "$root/DEBIAN/control" <<EOF
Package: kael
Version: $version
Architecture: $arch
Maintainer: $maintainer
Installed-Size: $size
Depends: $deps
Provides: jev-code
Conflicts: jev-code
Replaces: jev-code
Recommends: git
Section: devel
Priority: optional
Homepage: $homepage
Description: $summary
 Kael (the kael command) picks a provider CLI (claude, codex, agy, grok) or API per task,
 fails over when one hits its limit, and can hand a big task to a planner that splits it
 across workers. Also installs kael-claude (Claude Code behind a per-turn model-switching
 gateway) and the kael-orchestrate mod it loads. The older jev-* program names still work,
 and installing it removes the jev-code package it replaces.
EOF
  # A running gateway keeps the old binary; stopping it lets the next kael-claude start the new.
  cat > "$root/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = configure ]; then pkill -x kael-gateway 2>/dev/null || true; pkill -x jev-gateway 2>/dev/null || true; fi
exit 0
EOF
  chmod 755 "$root/DEBIAN/postinst"
  out="$name.deb"
  dpkg-deb --root-owner-group -Zxz --build "$root" "$dist/$out" >/dev/null
  dpkg-deb --info "$dist/$out"
  dpkg-deb --contents "$dist/$out" | awk '{print $NF}' | grep -E '/(bin/|share/kael/package|share/doc/kael/(LICENSE|NOTICE))' || true
  checksum "$out"
}

build_rpm() {
  local arch="$1" top="$work/rpm" out
  stage "$top/root" /usr rpm
  install -d "$top/SPECS" "$top/RPMS"
  # Prebuilt programs: no build step, no stripping or debuginfo, and no build-id links that
  # would clash with other packages. Library requirements (glibc) are found automatically.
  cat > "$top/SPECS/kael.spec" <<EOF
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
Name:           kael
Version:        $version
Release:        1
Provides:       jev-code = $version-1
Obsoletes:      jev-code < $version-1
Summary:        $summary
License:        Apache-2.0
URL:            $homepage
Packager:       $maintainer
BuildArch:      $arch
Requires:       curl
Requires:       tar
Recommends:     git

%description
Kael (the kael command) picks a provider CLI (claude, codex, agy, grok) or API per task, fails
over when one hits its limit, and can hand a big task to a planner that splits it across
workers. Also installs kael-claude (Claude Code behind a per-turn model-switching gateway) and
the kael-orchestrate mod it loads. The older jev-* program names still work, and installing it
replaces the jev-code package.

%install
cp -a "$top/root/." "%{buildroot}/"

%post
pkill -x kael-gateway 2>/dev/null || true
pkill -x jev-gateway 2>/dev/null || true

%files
%attr(0755,root,root) /usr/bin/kael
%attr(0755,root,root) /usr/bin/kael-ask
%attr(0755,root,root) /usr/bin/kael-delegate-mcp
%attr(0755,root,root) /usr/bin/kael-chat
%attr(0755,root,root) /usr/bin/kael-gateway
%attr(0755,root,root) /usr/bin/kael-claude
%attr(0755,root,root) /usr/bin/kael-grep
/usr/bin/jev-code
/usr/bin/jev-ask
/usr/bin/jev-delegate-mcp
/usr/bin/jev-chat
/usr/bin/jev-gateway
/usr/bin/jev-claude
/usr/bin/jev-grep
/usr/share/kael
%doc /usr/share/doc/kael
EOF
  rpmbuild -bb --quiet --define "_topdir $top" --define "_rpmdir $top/RPMS" --target "$arch" "$top/SPECS/kael.spec"
  out="$name.rpm"
  mv "$top"/RPMS/*/kael-*.rpm "$dist/$out"
  rpm -qip "$dist/$out"
  rpm -qlp "$dist/$out" | grep -E '/(bin/|share/kael/package|share/doc/kael/(LICENSE|NOTICE))' || true
  checksum "$out"
}

build_pkg() {
  local host_arch="$1" min_os="$2" root="$work/pkg/root" scripts="$work/pkg/scripts" out
  stage "$root" /usr/local pkg
  install -d "$scripts" "$work/pkg/resources"
  cat > "$scripts/postinstall" <<'EOF'
#!/bin/sh
pkill -x kael-gateway 2>/dev/null || true
pkill -x jev-gateway 2>/dev/null || true
exit 0
EOF
  chmod 755 "$scripts/postinstall"
  pkgbuild --root "$root" --identifier dev.jev.code --version "$version" --install-location / \
    --scripts "$scripts" --ownership recommended "$work/pkg/kael-component.pkg"
  cat > "$work/pkg/resources/conclusion.html" <<'EOF'
<html><body style="font-family: -apple-system, sans-serif">
<p>kael, kael-claude and their helpers are installed in <code>/usr/local/bin</code>, each also
under its older jev-* name.</p>
<p>Next: run <code>kael</code> in Terminal. It asks once for a Jev API key, which is optional;
<code>kael key</code> adds or changes it later, and <code>kael doctor</code> checks the setup.</p>
<p>To update later, install the newer .pkg from the releases page.</p>
</body></html>
EOF
  cat > "$work/pkg/distribution.xml" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
  <title>Kael ${tag#v}</title>
  <conclusion file="conclusion.html" mime-type="text/html"/>
  <options customize="never" require-scripts="false" hostArchitectures="$host_arch"/>
  <domains enable_localSystem="true"/>
  <volume-check><allowed-os-versions><os-version min="$min_os"/></allowed-os-versions></volume-check>
  <choices-outline><line choice="default"><line choice="dev.jev.code"/></line></choices-outline>
  <choice id="default"/>
  <choice id="dev.jev.code" visible="false"><pkg-ref id="dev.jev.code"/></choice>
  <pkg-ref id="dev.jev.code" version="$version" onConclusion="none">kael-component.pkg</pkg-ref>
</installer-gui-script>
EOF
  out="$name.pkg"
  local sign=()
  if [ -n "${APPLE_INSTALLER_SIGNING_IDENTITY:-}" ]; then
    sign=(--sign "$APPLE_INSTALLER_SIGNING_IDENTITY")
  fi
  productbuild --distribution "$work/pkg/distribution.xml" --resources "$work/pkg/resources" \
    --package-path "$work/pkg" ${sign[@]+"${sign[@]}"} "$dist/$out"
  if [ ${#sign[@]} -gt 0 ] && [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_PASSWORD:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ]; then
    xcrun notarytool submit "$dist/$out" --apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID" --wait
    xcrun stapler staple "$dist/$out"
  elif [ ${#sign[@]} -eq 0 ]; then
    echo "note: $out is unsigned (no APPLE_INSTALLER_SIGNING_IDENTITY); macOS asks to allow it in System Settings > Privacy & Security"
  fi
  pkgutil --payload-files "$work/pkg/kael-component.pkg" | grep -E '/(bin/|share/kael/package|share/doc/kael/(LICENSE|NOTICE))' || true
  checksum "$out"
  cp "$dist/$out" "$dist/$old_name.pkg"
  checksum "$old_name.pkg"
}

case "$platform" in
  linux-x86_64) build_deb amd64; build_rpm x86_64 ;;
  linux-aarch64) build_deb arm64; build_rpm aarch64 ;;
  macos-x86_64) build_pkg x86_64 10.13 ;;
  macos-aarch64) build_pkg arm64 11.0 ;;
  *) echo "no native installer for $platform here (Windows: scripts/package-msi.ps1)" >&2; exit 1 ;;
esac

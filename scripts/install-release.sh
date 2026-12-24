#!/bin/sh
# Install the newest Kael release (no Rust needed): download, check the SHA-256, install.
#
#   curl -fsSL https://raw.githubusercontent.com/putraridho/kael/main/scripts/install-release.sh | sh
#   sh install-release.sh [--portable] [dest]
#   sh install-release.sh --uninstall [--portable] [dest]
#
# By default it installs the native package for this system, asking for sudo: the .deb on
# Debian/Ubuntu (apt), the .rpm on Fedora/RHEL/openSUSE (dnf, yum or zypper), the .pkg on macOS.
# The programs then live in /usr/bin (/usr/local/bin on macOS) and the package manager owns
# them: update by running this script again. With --portable or a dest folder, or when no
# package fits or sudo is unavailable, it unpacks the archive into dest instead (default
# ~/.local/bin, no root needed), and `kael update` (or /update inside kael) keeps it current.
# To build from a clone instead, use scripts/install.sh.
#
# The programs are kael, kael-ask, kael-delegate-mcp, kael-chat, kael-gateway, kael-claude and kael-grep;
# each older jev-* name is a link to its program. The package is called kael, and installing it
# replaces the jev-code package of a release from before the rename. A release from before the rename (1.58 and earlier) has only the jev-* programs and the
# jev-orchestrate mod: those are installed as that release expects, and `jev-code` runs it.
#
# `--uninstall` removes what this script installed: the native package, the portable programs
# and the kael-orchestrate mod. With --portable it removes only the portable copy. Your settings,
# API key, sessions and audit log are left alone.
set -eu
repo="putraridho/kael"
programs="kael kael-ask kael-delegate-mcp kael-chat kael-gateway kael-claude kael-grep"
old_programs="jev-code jev-ask jev-delegate-mcp jev-chat jev-gateway jev-claude jev-grep"
mode=install
portable=no
dest_given=no
dest=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --uninstall) mode=uninstall ;;
    --portable) portable=yes ;;
    -*) echo "usage: install-release.sh [--uninstall] [--portable] [dest]" >&2; exit 1 ;;
    *)
      [ "$dest_given" = no ] || { echo "usage: install-release.sh [--uninstall] [--portable] [dest]" >&2; exit 1; }
      dest="$1"
      dest_given=yes
      ;;
  esac
  shift
done
[ "$dest_given" = yes ] && portable=yes
[ -n "$dest" ] || dest="$HOME/.local/bin"
os="$(uname -s)"
arch="$(uname -m)"

# How to run a command as root, or nothing when that is not possible without a terminal prompt.
as_root() {
  if [ "$(id -u)" = 0 ]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  else
    return 127
  fi
}

# Remove the portable copy and the mod, and the native package unless --portable was given.
if [ "$mode" = uninstall ]; then
  pkill -x kael-gateway 2>/dev/null || true
  pkill -x jev-gateway 2>/dev/null || true
  status=0
  if [ "$portable" = no ]; then
    case "$os" in
      Linux)
        # The package is kael, or jev-code when it came from a release from before the rename.
        for package in kael jev-code; do
          if command -v dpkg-query >/dev/null 2>&1 && dpkg-query -W -f='${Status}' "$package" 2>/dev/null | grep -q 'install ok installed'; then
            as_root apt-get remove -y "$package" || status=1
            echo "uninstalled the $package .deb package"
          elif command -v rpm >/dev/null 2>&1 && rpm -q "$package" >/dev/null 2>&1; then
            if command -v dnf >/dev/null 2>&1; then as_root dnf remove -y "$package" || status=1
            elif command -v yum >/dev/null 2>&1; then as_root yum remove -y "$package" || status=1
            else as_root zypper --non-interactive remove "$package" || status=1
            fi
            echo "uninstalled the $package .rpm package"
          fi
        done
        ;;
      Darwin)
        if command -v pkgutil >/dev/null 2>&1 && pkgutil --pkg-info dev.jev.code >/dev/null 2>&1; then
          for p in $programs $old_programs; do as_root rm -f -- "/usr/local/bin/$p" || status=1; done
          as_root rm -rf -- /usr/local/share/kael /usr/local/share/jev-router || status=1
          as_root rm -rf -- /usr/local/share/doc/kael /usr/local/share/doc/jev-code || status=1
          as_root pkgutil --forget dev.jev.code >/dev/null 2>&1 || status=1
          echo "uninstalled the Kael .pkg"
        fi
        ;;
    esac
  fi
  mods="${XDG_DATA_HOME:-$HOME/.local/share}/kael/mods"
  old_mods="${XDG_DATA_HOME:-$HOME/.local/share}/jev-router/mods"
  for p in $programs $old_programs; do
    rm -f -- "$dest/$p" "$dest/.$p.new" "$dest/.$p.old" || status=1
  done
  rm -rf -- "$mods/kael-orchestrate" "$mods/kael-orchestrate.new" "$old_mods/jev-orchestrate" "$old_mods/jev-orchestrate.new" || status=1
  echo "removed the portable Kael programs from $dest and the kael-orchestrate mod from $mods"
  echo "kept your settings, API key, sessions and audit log (~/.kael.env and ~/.local/state/kael)"
  exit "$status"
fi

case "$os-$arch" in
  Linux-x86_64) platform=linux-x86_64 ;;
  Linux-aarch64 | Linux-arm64) platform=linux-aarch64 ;;
  Darwin-x86_64) platform=macos-x86_64 ;;
  Darwin-arm64) platform=macos-aarch64 ;;
  *) echo "no prebuilt Kael for $os-$arch; build it with scripts/install.sh" >&2; exit 1 ;;
esac
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
release="$(curl -fsSL "https://api.github.com/repos/$repo/releases/latest")" || release=""
tag="$(printf '%s\n' "$release" | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)"
case "$tag" in v[0-9]*) ;; *) echo "could not find the newest release of $repo" >&2; exit 1 ;; esac
# A release's files are named kael-*; one from before the rename named them jev-code-*.
name="kael-$tag-$platform"
case "$release" in
  *"\"$name."*) ;;
  *) name="jev-code-$tag-$platform" ;;
esac
base="https://github.com/$repo/releases/download/$tag"

# Download <file> and its .sha256 into $work and check it; fails (returns 1) if either is missing.
fetch_verified() {
  curl -fsSL --proto '=https' -o "$work/$1" "$base/$1" 2>/dev/null || return 1
  curl -fsSL --proto '=https' -o "$work/$1.sha256" "$base/$1.sha256" 2>/dev/null || return 1
  want="$(cut -d ' ' -f 1 "$work/$1.sha256")"
  if command -v sha256sum >/dev/null 2>&1; then got="$(sha256sum "$work/$1" | cut -d ' ' -f 1)"; else got="$(shasum -a 256 "$work/$1" | cut -d ' ' -f 1)"; fi
  [ "$want" = "$got" ] || { echo "checksum mismatch for $1 (expected $want, got $got); nothing was installed" >&2; exit 1; }
}

# The native package kind and the command that installs a local file of it, for this system.
native=""
if [ "$portable" = no ]; then
  case "$platform" in
    linux-*)
      if command -v apt-get >/dev/null 2>&1 && command -v dpkg >/dev/null 2>&1; then native=deb
      elif command -v rpm >/dev/null 2>&1 && { command -v dnf >/dev/null 2>&1 || command -v yum >/dev/null 2>&1 || command -v zypper >/dev/null 2>&1; }; then native=rpm
      fi ;;
    macos-*) native=pkg ;;
  esac
  if [ -n "$native" ] && [ "$(id -u)" != 0 ] && ! command -v sudo >/dev/null 2>&1; then
    echo "note: installing the .$native needs root and sudo is missing; using the portable archive"
    native=""
  fi
fi

if [ -n "$native" ]; then
  echo "downloading Kael $tag for $platform (.$native)"
  if fetch_verified "$name.$native"; then
    file="$work/$name.$native"
    case "$native" in
      deb) as_root apt-get install -y "$file" ;;
      rpm)
        if command -v dnf >/dev/null 2>&1; then as_root dnf install -y "$file"
        elif command -v yum >/dev/null 2>&1; then as_root yum install -y "$file"
        else as_root zypper --non-interactive install --allow-unsigned-rpm "$file"
        fi ;;
      pkg) as_root installer -pkg "$file" -target / ;;
    esac
    prefix=/usr
    [ "$native" = pkg ] && prefix=/usr/local
    command_name=kael
    [ -e "$prefix/bin/kael" ] || command_name=jev-code
    echo "installed Kael $tag from the .$native in $prefix/bin (update by running this script again)"
    # An earlier archive install would shadow the package: its programs on PATH, its mod first.
    for old_mod in "${XDG_DATA_HOME:-$HOME/.local/share}/kael/mods/kael-orchestrate" "${XDG_DATA_HOME:-$HOME/.local/share}/jev-router/mods/jev-orchestrate"; do
      [ -d "$old_mod" ] && rm -rf "$old_mod" && echo "removed the older mod copy in $old_mod"
    done
    if [ -e "$HOME/.local/bin/kael" ] || [ -e "$HOME/.local/bin/jev-code" ]; then
      echo "note: an older portable copy is in $HOME/.local/bin and may come first on PATH; remove it with:"
      echo "  curl -fsSL https://raw.githubusercontent.com/$repo/main/scripts/install-release.sh | sh -s -- --uninstall --portable"
    fi
    echo "next: run $command_name (it asks once for a Jev key, which is optional; $command_name key adds or changes it later), or $command_name doctor to check the setup"
    exit 0
  fi
  echo "note: release $tag has no .$native for $platform; using the portable archive"
fi

echo "downloading Kael $tag for $platform"
fetch_verified "$name.tar.gz" || { echo "could not download $base/$name.tar.gz" >&2; exit 1; }
tar -xzf "$work/$name.tar.gz" -C "$work"
mkdir -p "$dest"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
if [ -f "$work/$name/kael" ]; then
  for p in $programs; do
    if [ -f "$work/$name/$p" ]; then
      install -m 755 "$work/$name/$p" "$dest/.$p.new"
      mv -f "$dest/.$p.new" "$dest/$p"
    fi
  done
  set -- $programs
  for old in $old_programs; do
    if [ -f "$work/$name/$1" ]; then
      ln -sfn "$1" "$dest/.$old.new"
      mv -f "$dest/.$old.new" "$dest/$old"
    fi
    shift
  done
  mods="$data/kael/mods"
  mkdir -p "$mods"
  rm -rf "$mods/kael-orchestrate.new" "$mods/kael-orchestrate"
  cp -r "$work/$name/mods/kael-orchestrate" "$mods/kael-orchestrate"
  rm -rf "$data/jev-router/mods/jev-orchestrate"
  command_name=kael
  echo "installed Kael $tag in $dest (each program also under its older jev-* name), and the kael-orchestrate mod in $mods"
else
  # A release from before the rename: its programs under their jev-* names, its mod where its
  # jev-claude looks. Programs of a newer install that it does not replace are moved aside, so
  # `kael` does not run something newer than what was just installed.
  for old in $old_programs; do
    if [ -f "$work/$name/$old" ]; then
      install -m 755 "$work/$name/$old" "$dest/.$old.new"
      mv -f "$dest/.$old.new" "$dest/$old"
    fi
  done
  for p in $programs; do
    if [ -e "$dest/$p" ] || [ -L "$dest/$p" ]; then mv -f "$dest/$p" "$dest/.$p.old"; fi
  done
  mods="$data/jev-router/mods"
  mkdir -p "$mods"
  rm -rf "$mods/jev-orchestrate.new" "$mods/jev-orchestrate"
  cp -r "$work/$name/mods/jev-orchestrate" "$mods/jev-orchestrate"
  rm -rf "$data/kael/mods/kael-orchestrate"
  command_name=jev-code
  echo "installed $tag in $dest (from before the rename: its programs are jev-code, jev-claude and the rest), and the jev-orchestrate mod in $mods"
fi
pkill -x kael-gateway 2>/dev/null || true
pkill -x jev-gateway 2>/dev/null || true
case ":$PATH:" in
  *":$dest:"*) ;;
  *) echo "note: $dest is not on your PATH; add it to run $command_name from anywhere" ;;
esac
echo "next: run $command_name (it asks once for a Jev key, which is optional; $command_name key adds or changes it later), or $command_name doctor to check the setup"

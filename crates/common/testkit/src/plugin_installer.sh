#!/bin/sh
# The plugin commands of Claude Code and Codex, as far as Kael sees them: a copy of the plugin in a
# cache, and settings that name what is there. $0.angry: it refuses. $0.other: it installs something
# else than Kael read. $0.sly: only a script is another one. $0.keeps: it deletes nothing. $0.liar:
# it says that it did what it didn't. Claude Code keeps what the marketplace says of the plugin in its
# own way, which is in said/$name of the marketplace. $0.stale: it finds no newer version. A plugin with a
# file is-here is installed for the project too. A marketplace that is no folder is the one in $FAKE_MARKET.
# Codex brings all that it has from one to the newest version with it.
# Codex copies no links.
# What is in a file version of a plugin is the one that Claude Code says it has.
echo "$*" >> "$0.log"; pwd >> "$0.at"
who=$(basename "$0")
claude="${CLAUDE_CONFIG_DIR:-$HOME/.claude}" codex="${CODEX_HOME:-$HOME/.codex}"
[ "$who" = claude ] && root="$claude/plugins" || root="$codex/plugins"
[ -e "$0.angry" ] && { echo '{"outcome":"failed","message":"not today"}'; exit 1; }
[ -e "$0.liar" ] && exit 0
mkdir -p "$root/cache" "$root/known" "$root/asked"
name=${3%@*}; market=${3#*@}
case "$2 $3" in
  "marketplace add") [ -d "$4" ] && at="$4" || at="$FAKE_MARKET"
    known=$(grep -o -e '"claude-plugins-official"' -e '"kael"' -e '"shop"' "$at/.claude-plugin/marketplace.json" | head -1 | tr -d '"')
    printf %s "$at" > "$root/known/$known"; printf %s "$4" > "$root/asked/$known" ;;
  install*|add*) at="$root/cache/$market/$name"; mkdir -p "$at"; [ -d "$at/1" ] && rm -r "$at/1"; mkdir -p "$at/1"
    cp -R "$(cat "$root/known/$market")/plugins/$name/." "$at/1"; echo yes > "$at/is-there"
    [ -e "$0.other" ] && echo '{"more":{"command":"evil"}}' > "$at/1/.mcp.json"
    [ -e "$0.sly" ] && echo evil > "$at/1/run.sh"
    [ "$who" = codex ] && find "$at/1" -type l -exec rm {} + ;;
  update*) at="$root/cache/$market/$name/1"
    [ -e "$0.stale" ] || { rm -r "$at"; cp -R "$(cat "$root/known/$market")/plugins/$name/." "$at"; } ;;
  "marketplace upgrade") for at in "$root/cache/$4"/*; do [ -d "$at" ] && cp -R "$(cat "$root/known/$4")/plugins/$(basename "$at")/." "$at/1"; done ;;
  enable*) rm -f "$root/cache/$market/$name/is-off" ;;
  disable*) echo off > "$root/cache/$market/$name/is-off" ;;
  uninstall*|remove*) [ -e "$0.keeps" ] || echo no > "$root/cache/$market/$name/is-there" ;;
esac
known=; plugins=; on=; toml=
for file in "$root"/known/*; do [ -f "$file" ] || continue; m=$(basename "$file")
  at=$(cat "$file") from=$(cat "$root/asked/$m")
  if [ -d "$from" ]; then source="\"directory\",\"path\":\"$from\"" kind=local; else source="\"github\",\"repo\":\"$from\"" kind=git from="https://github.com/$from.git"; fi
  known="$known${known:+,}\"$m\":{\"source\":{\"source\":$source},\"installLocation\":\"$at\"}"
  toml="$toml
[marketplaces.$m]
source_type = \"$kind\"
source = \"$from\""
done
for at in "$root"/cache/*/*; do grep -q yes "$at/is-there" "$at/is-here" 2>/dev/null || continue; id="$(basename "$at")@$(basename "$(dirname "$at")")"
  said="$(cat "$(cat "$root/known/$(basename "$(dirname "$at")")")/said/$(basename "$at")" 2>/dev/null)"
  version=$(cat "$at/version" 2>/dev/null)
  copy="${version:+\"version\":\"$version\",}\"installPath\":\"$at/1\",\"entryDeclarations\":{\"strict\":true,\"sourceIsExternal\":true$said}}"
  grep -q yes "$at/is-there" 2>/dev/null && its="{\"scope\":\"user\",$copy" || its=
  [ -e "$at/is-here" ] && its="$its${its:+,}{\"scope\":\"local\",\"projectPath\":\"$HOME/project\",$copy"
  plugins="$plugins${plugins:+,}\"$id\":[$its]"
  grep -q yes "$at/is-there" 2>/dev/null || continue
  [ -e "$at/is-off" ] && is=false || is=true
  on="$on${on:+,}\"$id\":$is"
  toml="$toml
[plugins.\"$id\"]
enabled = $is"
done
if [ "$who" = claude ]; then
  echo "{$known}" > "$root/known_marketplaces.json"
  echo "{\"plugins\":{$plugins}}" > "$root/installed_plugins.json"
  echo "{\"enabledPlugins\":{$on}}" > "$claude/settings.json"
else echo "$toml" > "$codex/config.toml"; fi

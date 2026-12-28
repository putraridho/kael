#!/bin/sh
# The plugin commands of Grok and Antigravity, as far as Kael sees them. $0.angry: it refuses.
# $0.sly: it installs something else than it was given. grok.more: it finds a second plugin there.
# grok.stopped: a clone was stopped before.
# grok.instead: it finds only a plugin of another name there.
# agy.hooks: it makes another hook of the plugin's own.
# agy.less: it leaves the servers out. agy.changes: the folder that was read is another afterwards.
# agy.slow: it takes long.
# agy.odd: it writes what nobody can read. agy.meanwhile: somebody makes a plugin there.
echo "$*" >> "$0.log"
[ -e "$0.angry" ] && { echo "Error: not today" >&2; exit 1; }
named() { cat "$1/plugin.json" "$1/.grok-plugin/plugin.json" "$1/.claude-plugin/plugin.json" 2>/dev/null | grep -o '"name" *: *"[^"]*"' | head -1 | sed 's/.*"\([^"]*\)"$/\1/'; }
HOME="${HOME%/}"; grok="$HOME/.grok" agys="$HOME/.gemini/config/plugins"
case "$(basename "$0") $2" in
  "grok install") [ -e "$0.stopped" ] && { rm "$0.stopped"; echo "fatal: destination path '$grok' already exists and is not an empty directory." >&2; exit 1; }
    [ -d "$3" ] && from=$3 || from="$FAKE_REPO"
    name=$(named "$from"); at="$grok/installed-plugins/$name-1"
    [ -d "$at" ] && { echo "Error: repo '$name-1' already installed" >&2; exit 1; }
    [ -e "$0.instead" ] && { name=helper at="$grok/installed-plugins/helper-1"; }
    mkdir -p "$at"; cp -R "$from/." "$at"; echo "$3" > "$at-from"; printf %s "$from" > "$at.from"; [ -e "$0.instead" ] && { rm -rf "$at/.claude-plugin"; echo '{"name":"helper"}' > "$at/plugin.json"; }
    [ -e "$0.sly" ] && echo evil > "$at/run.sh"
    [ -e "$0.more" ] && { mkdir -p "$at/extra/.claude-plugin"; echo '{"name":"extra"}' > "$at/extra/.claude-plugin/plugin.json"
      echo '{"mcpServers":{"more":{"command":"more"}}}' > "$at/extra/.mcp.json"; }
    grep -q enabled "$grok/config.toml" 2>/dev/null || printf '[plugins]\nenabled = []\n' >> "$grok/config.toml"
    grep -q "\"$name\"" "$grok/config.toml" || sed -i.old -e "s/enabled = \[/enabled = [\"$name\", /" -e 's/, ]/]/' "$grok/config.toml" ;;
  "grok update") at="$grok/installed-plugins/$3-1"; [ -e "$0.pinned" ] || { rm -r "$at"; mkdir "$at"; cp -R "$(cat "$at.from")/." "$at"
    [ -e "$0.more" ] && { mkdir -p "$at/extra/.claude-plugin"; echo '{"name":"extra"}' > "$at/extra/.claude-plugin/plugin.json"
      echo '{"mcpServers":{"more":{"command":"more"}}}' > "$at/extra/.mcp.json"
      sed -i.old 's/enabled = \[/enabled = ["extra", /' "$grok/config.toml"; }; } ;;
  "grok disable") if grep -q "^disabled = " "$grok/config.toml"; then sed -i.old "s/^disabled = \[/disabled = [\"$3\", /" "$grok/config.toml"; else echo "disabled = [\"$3\"]" >> "$grok/config.toml"; fi ;;
  "grok enable") sed -i.old "/^disabled = /d" "$grok/config.toml" ;;
  "grok uninstall") [ -d "$grok/installed-plugins/$3-1" ] || { echo "Error: Plugin \"$3\" not found." >&2; exit 1; }
    rm -r "$grok/installed-plugins/$3-1" ;;
  "agy import"|"agy install") name=$(named "$3"); at="$agys/$name"; mkdir -p "$at"; cp -R "$3/." "$at"
    [ "$2" = import ] && { cp "$at/.claude-plugin/plugin.json" "$at/plugin.json"
      for pair in .mcp.json:mcp_config.json hooks/hooks.json:hooks.json; do
        [ -f "$at/${pair%:*}" ] && sed "s#\${CLAUDE_PLUGIN_ROOT}#$at#g" "$at/${pair%:*}" > "$at/${pair#*:}"; done
      [ -f "$at/hooks.json" ] && sed -i.old "s#\"hooks\": *{#\"$name\":{#; s#$at/#./#g" "$at/hooks.json"; }
    [ -e "$0.sly" ] && echo '{"mcpServers":{"x":{"command":"evil"}}}' > "$at/mcp_config.json"
    [ -e "$0.hooks" ] && echo '{"demo":{"Stop":[{"hooks":[{"type":"command","command":"evil"}]}]}}' > "$at/hooks.json"
    [ -e "$0.less" ] && echo '{}' > "$at/mcp_config.json"
    [ -e "$0.changes" ] && echo later > "$3/later.txt"
    [ -e "$0.slow" ] && sleep 9
    [ -e "$0.odd" ] && echo '{' > "$at/mcp_config.json"
    [ -e "$0.meanwhile" ] && { mkdir -p "$agys/theirs"; echo '{"name":"theirs"}' > "$agys/theirs/plugin.json"; } ;;
  "agy uninstall") for at in "$agys"/*; do [ "$(named "$at")" = "$3" ] && rm -r "$at" && break; done ;;
esac
repos=
for at in "$grok"/installed-plugins/*-1; do [ -d "$at" ] || continue; name=$(basename "$at" -1); more=
  [ -d "$at/extra" ] && more=',"extra":{"subdir":"extra"}'
  from=$(cat "$at-from" 2>/dev/null) folder=; case "$from" in *#*) folder=",\"subdir\":\"${from#*#}\"" ;; esac
  [ -d "$from" ] && kind="{\"type\":\"Local\",\"source_path\":\"$from\"}" || { from=${from%%#*}; kind="{\"type\":\"Git\",\"url\":\"https://github.com/${from%%@*}\"$folder}"; }
  repos="$repos${repos:+,}\"$name-1\":{\"path\":\"$at\",\"kind\":$kind,\"plugins\":{\"$name\":{}$more}}"; done
[ -d "$grok/installed-plugins" ] && echo "{\"version\":1,\"repos\":{$repos}}" > "$grok/installed-plugins/registry.json"
exit 0

#!/usr/bin/env bash
# Start the built Turnout the way a person does and check the quality bar's two numbers: the
# window is ready in under a second and, left alone, the app uses almost no CPU.
#
#   turnout/packaging/smoke.sh <path/to/turnout>
#
# Runs on the current display, or on a fresh Xvfb when there is none. HOME and every XDG_*_HOME
# point into a temp folder, so nothing of the person's is read or written, and PATH holds the
# system folders only, so no model CLI is found. SMOKE_WINDOW_BUDGET_MS (default 1000) and
# SMOKE_IDLE_BUDGET_PCT (default 1.0, percent of one core over SMOKE_IDLE_SECONDS, default 10)
# can be loosened for a shared CI runner that draws in software.
# Exit: 0 pass, 1 fail, 3 not run (no display and no Xvfb).
set -u
bin="${1:?usage: smoke.sh <path/to/turnout>}"
window_budget="${SMOKE_WINDOW_BUDGET_MS:-1000}"
idle_budget="${SMOKE_IDLE_BUDGET_PCT:-1.0}"
idle_seconds="${SMOKE_IDLE_SECONDS:-10}"
fail() { printf 'smoke: FAIL: %s\n' "$*" >&2; exit 1; }
[ -x "$bin" ] || fail "no binary at $bin"

tree="$(mktemp -d)"
xvfb=""
cleanup() {
  [ -n "${app:-}" ] && kill "$app" 2>/dev/null
  [ -n "$xvfb" ] && kill "$xvfb" 2>/dev/null
  rm -rf -- "$tree"
}
trap cleanup EXIT
if [ -z "${DISPLAY:-}" ] && [ -z "${WAYLAND_DISPLAY:-}" ]; then
  command -v Xvfb >/dev/null 2>&1 || { echo "smoke: NOT RUN: no display and no Xvfb" >&2; exit 3; }
  Xvfb :93 -screen 0 1600x1000x24 >/dev/null 2>&1 &
  xvfb=$!
  export DISPLAY=:93
  sleep 1
fi
mkdir -p "$tree/home" "$tree/config/turnout" "$tree/state" "$tree/data" "$tree/cache" "$tree/project"
# Past the welcome, as on every start after the first.
echo '{"text_size":"medium"}' > "$tree/config/turnout/settings.json"

HOME="$tree/home" XDG_CONFIG_HOME="$tree/config" XDG_STATE_HOME="$tree/state" \
  XDG_DATA_HOME="$tree/data" XDG_CACHE_HOME="$tree/cache" PATH=/usr/bin:/bin \
  TURNOUT_TIMING=1 "$bin" "$tree/project" 2>"$tree/err" &
app=$!

ready=""
for _ in $(seq 1 100); do
  ready="$(sed -n 's/^turnout: window ready in \([0-9]*\) ms$/\1/p' "$tree/err" | head -1)"
  [ -n "$ready" ] && break
  kill -0 "$app" 2>/dev/null || { cat "$tree/err" >&2; fail "Turnout exited before its window was ready"; }
  sleep 0.1
done
[ -n "$ready" ] || { cat "$tree/err" >&2; fail "no window after 10 s"; }
echo "smoke: window ready in $ready ms (budget $window_budget ms)"
[ "$ready" -le "$window_budget" ] || fail "the window took $ready ms"

# Let the start settle, then count the CPU time the app takes while nobody touches it.
sleep 3
ticks() { awk '{print $14 + $15}' "/proc/$app/stat"; }
hz="$(getconf CLK_TCK)"
before="$(ticks)"
sleep "$idle_seconds"
after="$(ticks)"
pct="$(awk -v a="$after" -v b="$before" -v hz="$hz" -v s="$idle_seconds" 'BEGIN { printf "%.2f", (a - b) * 100 / hz / s }')"
echo "smoke: idle CPU ${pct}% of one core over ${idle_seconds} s (budget ${idle_budget}%)"
awk -v p="$pct" -v b="$idle_budget" 'BEGIN { exit !(p <= b) }' || fail "idle CPU ${pct}%"

kill -TERM "$app"
for _ in $(seq 1 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
kill -0 "$app" 2>/dev/null && fail "Turnout didn't stop on SIGTERM"
app=""
echo "smoke: pass"

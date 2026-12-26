#!/usr/bin/env bash
# Mid-task failover stress test: each trial pins Claude, lets the real Claude work for N seconds,
# cuts it off with Claude's usage-limit message, and lets Kael fail over to Codex. Every trial gets
# a fresh copy of the seed project and a throwaway Kael state folder; your real state is untouched.
#
# usage: scripts/stress/failover-midtask/run.sh <results_dir> <seconds>...
#   e.g. STRESS_VENV=/tmp/venv-with-pytest run.sh /tmp/kael-stress 20 40 60 90 120
# STRESS_OFF lists the providers switched off (default: all but claude and codex). The fallback
# must have a model fit for feature work, or Kael ends the turn with "no route" instead.
set -u
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?results dir}
shift
mkdir -p "$out"
task=$(cat "$here/task.txt")

n=0
for secs in "$@"; do
  n=$((n + 1))
  trial="$out/trial-$(printf %02d "$n")-cut${secs}s"
  rm -rf "$trial"
  mkdir -p "$trial/state/kael"
  cp -r "$here/seed" "$trial/work"
  printf '%s\n' ${STRESS_OFF:-deepseek antigravity grok opencode-go oathbreaker nanogpt} > "$trial/state/kael/providers-off"
  (cd "$trial/work" && git init -q && git add -A && git -c user.name=stress -c user.email=stress@localhost commit -qm seed)
  echo "== trial $n: cut after ${secs}s ($(date +%H:%M:%S))"
  (
    cd "$trial/work" || exit 1
    export PATH="$here/bin:${STRESS_VENV:+$STRESS_VENV/bin:}$PATH"
    export XDG_STATE_HOME="$trial/state"
    export CODE_ALLOWED_TOOLS='Bash(python3:*) Bash(python:*) Bash(pytest:*)'
    export STRESS_MARK="$trial/mark" STRESS_SNAP="$trial/snap" STRESS_KILL_AFTER="$secs"
    timeout 1800 kael -p "$task" -m claude --mode auto --output-format json --no-color > "$trial/out.json" 2> "$trial/stderr.log"
    echo $? > "$trial/exit"
  )
  "${STRESS_VENV:+$STRESS_VENV/bin/}python3" -I "$here/analyze.py" "$trial" "$here/hidden" | tee "$trial/result.json"
done

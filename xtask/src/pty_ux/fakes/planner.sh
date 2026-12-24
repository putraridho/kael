#!/bin/bash
# The fake planner's side of an orchestrated turn: attach to the delegate server named in the
# `--mcp-config` file, as Claude Code does, and call its tools.
#   planner.sh <config> hand-out   hands out two pieces, then asks for them at once
#   planner.sh <config> collect    collects what the workers did; with $FAKE_PIDS/planner-checks
#                                  there it then hands out a check of it
# What the tools answered is left in $FAKE_PIDS/planner-<step>.jsonl.
config=$(cat "$1")
printf '%s' "$config" > "$FAKE_PIDS/planner-$2.config"
command=$(printf '%s' "$config" | sed -n 's/.*"command":"\([^"]*\)".*/\1/p')
args=$(printf '%s' "$config" | sed -n 's/.*"args":\[\([^]]*\)\].*/\1/p' | sed 's/","/\n/g' | tr -d '"')
log="$FAKE_PIDS/planner-$2.jsonl"
: > "$log"
mapfile -t argv <<< "$args"
coproc SERVER { "$command" "${argv[@]}" 2>> "$FAKE_PIDS/planner.err"; }
id=0
call() {
  id=$((id + 1))
  printf '{"jsonrpc":"2.0","id":%s,"method":"%s","params":%s}\n' "$id" "$1" "$2" >&"${SERVER[1]}"
  IFS= read -r -t 60 reply <&"${SERVER[0]}"
  printf '%s\n' "$reply" >> "$log"
}
# Ask for the results until every piece ended, as a real planner does: its CLI says so each time.
collect_all() {
  while :; do
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"w1","name":"mcp__kael__wait","input":{}}]}}'
    call tools/call '{"name":"wait","arguments":{}}'
    case "$reply" in *'Call wait again'*) ;; *) return ;; esac
  done
}
call initialize '{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fake","version":"1"}}'
call tools/list '{}'
case "$2" in
  hand-out)
    echo $$ > "$FAKE_PIDS/handing-out"
    call tools/call '{"name":"delegate","arguments":{"brief":"WORKERPIECE one: write one.txt","part":"the first file","step":"s1"}}'
    call tools/call '{"name":"delegate","arguments":{"brief":"WORKERPIECE two: write two.txt","part":"the swarm file","step":"s2"}}'
    # Its workers go on once it has the answer, or is waiting for theirs.
    { sleep 1; : > "$FAKE_PIDS/handing-out"; } < /dev/null > /dev/null 2>&1 &
    collect_all
    ;;
  only-wait)
    call tools/call '{"name":"wait","arguments":{}}'
    ;;
  collect)
    call tools/call '{"name":"wait","arguments":{}}'
    if [ -s "$FAKE_PIDS/planner-checks" ]; then
      : > "$FAKE_PIDS/planner-checks"
      call tools/call '{"name":"delegate","arguments":{"brief":"look at what was made and accept or reject it","part":"the check","read_only":true}}'
    fi
    # The scenario leaves Kael here, with the results handed over and nothing done with them.
    if [ -s "$FAKE_PIDS/planner-slow" ]; then
      : > "$FAKE_PIDS/planner-slow"
      echo there > "$FAKE_PIDS/planner-waits"
      sleep 30
      exit 0
    fi
    # Work kept by a server that is gone is merged by hand.
    for worker in $(printf '%s' "$reply" | sed -n '/their changes are kept/s/\\n- /\n- /gp' | sed -n 's/^- \(w[^:"]*\).*/\1/p'); do
      call tools/call "{\"name\":\"show_diff\",\"arguments\":{\"worker_id\":\"$worker\"}}"
      call tools/call "{\"name\":\"merge\",\"arguments\":{\"worker_id\":\"$worker\"}}"
    done
    ;;
esac
exec {SERVER[1]}>&-

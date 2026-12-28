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
  party-orchestrate)
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"ps1","name":"mcp__kael__party_start","input":{"title":"Child One","prompt":"child one work"}}]}}'
    call tools/call '{"name":"party_start","arguments":{"title":"Child One","prompt":"child one work"}}'
    k1=$(printf '%s' "$reply" | sed -n 's/.*started party chat \[\([^]]*\)\].*/\1/p')
    [ -n "$k1" ] || exit 1
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"ps2","name":"mcp__kael__party_start","input":{"title":"Child Two","prompt":"child two work"}}]}}'
    call tools/call '{"name":"party_start","arguments":{"title":"Child Two","prompt":"child two work"}}'
    k2=$(printf '%s' "$reply" | sed -n 's/.*started party chat \[\([^]]*\)\].*/\1/p')
    [ -n "$k2" ] || exit 1
    printf '%s\n' "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"pw1\",\"name\":\"mcp__kael__party_wait\",\"input\":{\"tasks\":[\"$k1\",\"$k2\"]}}]}}"
    call tools/call "{\"name\":\"party_wait\",\"arguments\":{\"tasks\":[\"$k1\",\"$k2\"]}}"
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"pl1","name":"mcp__kael__party_list","input":{}}]}}'
    call tools/call '{"name":"party_list","arguments":{}}'
    printf '%s\n' "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"pr1\",\"name\":\"mcp__kael__party_read\",\"input\":{\"task\":\"$k1\"}}]}}"
    call tools/call "{\"name\":\"party_read\",\"arguments\":{\"task\":\"$k1\"}}"
    printf '%s\n' "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"prs1\",\"name\":\"mcp__kael__party_resolve\",\"input\":{\"task\":\"$k1\"}}]}}"
    call tools/call "{\"name\":\"party_resolve\",\"arguments\":{\"task\":\"$k1\"}}"
    printf '%s\n' "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"prs2\",\"name\":\"mcp__kael__party_resolve\",\"input\":{\"task\":\"$k2\"}}]}}"
    call tools/call "{\"name\":\"party_resolve\",\"arguments\":{\"task\":\"$k2\"}}"
    ;;
  party-plan-check)
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"pl1","name":"mcp__kael__party_list","input":{}}]}}'
    call tools/call '{"name":"party_list","arguments":{}}'
    printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"ps1","name":"mcp__kael__party_start","input":{"title":"Blocked","prompt":"should fail"}}]}}'
    call tools/call '{"name":"party_start","arguments":{"title":"Blocked","prompt":"should fail"}}'
    ;;
  party-steer-stop)
    call tools/call '{"name":"party_start","arguments":{"title":"Steerable","prompt":"first step"}}'
    ks=$(printf '%s' "$reply" | sed -n 's/.*started party chat \[\([^]]*\)\].*/\1/p')
    [ -n "$ks" ] || exit 1
    call tools/call "{\"name\":\"party_wait\",\"arguments\":{\"tasks\":[\"$ks\"]}}"
    call tools/call "{\"name\":\"party_send\",\"arguments\":{\"task\":\"$ks\",\"text\":\"second step\"}}"
    call tools/call "{\"name\":\"party_wait\",\"arguments\":{\"tasks\":[\"$ks\"]}}"
    call tools/call "{\"name\":\"party_read\",\"arguments\":{\"task\":\"$ks\"}}"
    call tools/call '{"name":"party_start","arguments":{"title":"Slow Child","prompt":"lingering slow child"}}'
    kl=$(printf '%s' "$reply" | sed -n 's/.*started party chat \[\([^]]*\)\].*/\1/p')
    [ -n "$kl" ] || exit 1
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      call tools/call '{"name":"party_list","arguments":{}}'
      case "$reply" in *"$kl"*"working"*) break ;; esac
      sleep 0.1
    done
    call tools/call "{\"name\":\"party_stop\",\"arguments\":{\"task\":\"$kl\"}}"
    call tools/call "{\"name\":\"party_resolve\",\"arguments\":{\"task\":\"$ks\"}}"
    call tools/call "{\"name\":\"party_resolve\",\"arguments\":{\"task\":\"$kl\"}}"
    ;;
esac
exec {SERVER[1]}>&-

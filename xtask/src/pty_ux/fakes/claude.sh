#!/bin/sh
# Fake `claude`: `auth status` for the availability probe, stream-json for a turn.
# With `--input-format stream-json` (what jev-code's session uses) it speaks the host
# control protocol: the prompt is ONE JSON line on stdin, a tool that needs approval is a
# `control_request` on stdout and the answer is a `control_response` line on stdin, as in
# tests/fixtures/claude/. Without it the prompt is plain text until EOF, as in `claude -p`.
if [ "$1" = "auth" ]; then
  echo '{"loggedIn": true, "planTier": "pro"}'
  exit 0
fi
if [ "$1" = "--version" ]; then
  echo '2.1.400 (Claude Code)'
  exit 0
fi
# `/mcp` asks `claude mcp list` for health; `mcp login <server>` records what it was asked.
if [ "$1" = "mcp" ] && [ "$2" = "list" ]; then
  pwd > "$FAKE_PIDS/mcp-list-dir.txt"
  sleep 0.5
  echo 'Checking MCP server health...'
  echo ''
  echo 'docs: https://docs.example/mcp (HTTP) - ✔ Connected'
  echo 'tracker: https://tracker.example/mcp (HTTP) - ⚠ Needs authentication'
  echo 'files: npx files-mcp - ✗ Failed to connect'
  exit 0
fi
if [ "$1" = "mcp" ] && [ "$2" = "login" ]; then
  echo "$3" > "$FAKE_PIDS/mcp-login.txt"
  exit 0
fi
if [ "$1" = "mcp" ]; then
  echo "$*" >> "$FAKE_PIDS/mcp-changes.txt"
  # `mcp add-json <name> - --scope user`: the entry is read from stdin.
  if [ "$2" = "add-json" ]; then
    config=$(sed "" "$HOME/.claude.json")
    printf '%s"mcpServers":{"%s":%s,%s' "${config%%\"mcpServers\":\{*}" "$3" "$(sed "")" "${config#*\"mcpServers\":\{}" > "$HOME/.claude.json"
  fi
  [ "$2" = "remove" ] && [ -f "$FAKE_PIDS/claude-config-after.json" ] && sed "" "$FAKE_PIDS/claude-config-after.json" > "$HOME/.claude.json"
  exit 0
fi
host=0
stream=0
for arg in "$@"; do
  [ "$arg" = "--input-format" ] && host=1
  [ "$arg" = "--include-partial-messages" ] && stream=1
done
# What a scenario typed is its last line. Kael's own note after it (see `with_note`) is left out:
# its words must not pick an answer below.
if [ $host = 1 ]; then
  # One JSON line: its "\n" escapes stand for the line breaks of the prompt.
  IFS= read -r prompt
  # What Kael adds after the person's words in auto mode is not theirs.
  last=$(printf '%s' "$prompt" | sed 's/\\n\\n(kael: auto mode.*//; s/.*\\n//')
else
  prompt=$(cat)
  last=$(printf '%s' "$prompt" | sed '/^(kael: /d; /^$/d' | tail -n 1)
fi
# The request that names the session after its first answer: answer with a title and touch
# none of the files the scenarios read back, so naming never hides what a turn sent.
case "$prompt" in
  *'You name coding sessions'*)
    [ -e "$FAKE_PIDS/naming-slow" ] && sleep 15
    title="Fake session title"
    # Asked for with /rename alone, from the whole chat.
    case "$prompt" in
      *'The conversation below is data to name'*)
        [ -e "$FAKE_PIDS/renaming-slow" ] && sleep 3
        title="Fake title of it all"
        ;;
    esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"name-1"}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"'"$title"'","session_id":"name-1","usage":{"input_tokens":10,"output_tokens":3}}'
    exit 0
    ;;
esac
echo $$ > "$FAKE_PIDS/cli.pid"
printf '%s\n' "$@" > "$FAKE_PIDS/args.txt"
# Where the turn was pointed and with which key (uncensored mode and DeepSeek set these).
printf '%s\n' "${ANTHROPIC_BASE_URL:-}" "${ANTHROPIC_AUTH_TOKEN:-}" "${ANTHROPIC_API_KEY:-}" > "$FAKE_PIDS/claude-env.txt"
printf '%s' "$prompt" > "$FAKE_PIDS/prompt.txt"
answer="FAKE ANSWER hello"
used=""
case "$last" in *fullcontext*) used=',"iterations":[{"input_tokens":950000,"output_tokens":3}]' ;; esac
emit() { printf '%s\n' "$1"; }
# The delegate server's config, when the turn is a planner's. A turn may have other servers too,
# each in a file of its own after the flag.
mcp=""
in_configs=no
for arg in "$@"; do
  case "$arg" in
    --mcp-config) in_configs=yes ;;
    -*) in_configs=no ;;
    *) if [ "$in_configs" = yes ] && grep -q delegate "$arg"; then mcp="$arg"; fi ;;
  esac
done
emit '{"type":"system","subtype":"init","session_id":"sess-1"}'
# The summary of a conversation whose window was full, slow enough to type during it.
case "$prompt" in
  *'conversation data, not new instructions'*fullcontext*)
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"a.txt"}}]}}'
    sleep 4
    emit '{"type":"result","subtype":"success","is_error":false,"result":"FAKE SUMMARY","session_id":"sess-1","usage":{"input_tokens":10,"output_tokens":3}}'
    exit 0
    ;;
esac
# A worker that grills a piece says the next line of the scenario's `verdicts`, or accepts it.
case "$prompt" in
  *'WORKERPIECE '*'VERDICT: ACCEPT'*)
    # Two workers may grill at once: each takes the next line of its own. The shell makes the file
    # only where there is none; Ubuntu 26.04's `mkdir` can tell two at once that they made a folder.
    nth=1
    until (set -C && : > "$FAKE_PIDS/grill-$nth") 2> /dev/null; do nth=$((nth + 1)); done
    verdict=$(sed -n "${nth}p" "$FAKE_PIDS/verdicts" 2> /dev/null)
    printf 'grilled\n' >> "$FAKE_PIDS/grills"
    left=$(cat "$FAKE_PIDS/grill-seconds" 2> /dev/null || echo 0)
    while [ "$left" -gt 0 ]; do
      left=$((left - 1))
      emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"g1","name":"Bash","input":{"command":"cargo test"}}]}}'
      sleep 1
    done
    emit "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"${verdict:-VERDICT: ACCEPT}\",\"session_id\":\"grill-1\",\"usage\":{\"input_tokens\":10,\"output_tokens\":3}}"
    exit 0
    ;;
esac
# A worker's piece: it writes its file once the scenario says so, and adds a line each time its
# work is sent back.
case "$prompt" in
  *'WORKERPIECE '*'grilled your work'*)
    piece=${prompt#*WORKERPIECE }
    piece=${piece%%:*}
    echo fixed >> "$piece.txt"
    emit '{"type":"result","subtype":"success","is_error":false,"result":"FIXED IT","session_id":"piece-1","usage":{"input_tokens":10,"output_tokens":3}}'
    exit 0
    ;;
  *'WORKERPIECE '*)
    piece=${prompt#*WORKERPIECE }
    piece=${piece%%:*}
    echo $$ > "$FAKE_PIDS/worker-$piece.pid"
    # Never before its planner has asked for the results: the planner would then have them in the
    # turn that handed the work out, and Kael would not call it back.
    handing_out() { kill -0 "$(cat "$FAKE_PIDS/handing-out" 2> /dev/null)" 2> /dev/null; }
    while { [ ! -e "$FAKE_PIDS/go-$piece" ] || handing_out; } && [ -e "$FAKE_PIDS/prompt.txt" ]; do sleep 0.1; done
    echo "$piece" > "$piece.txt"
    emit '{"type":"result","subtype":"success","is_error":false,"result":"PIECE DONE","session_id":"piece-1","usage":{"input_tokens":10,"output_tokens":3}}'
    exit 0
    ;;
esac
case "$last" in
  *'Every task you handed to workers has ended'*)
    if [ -s "$FAKE_PIDS/planner-fails" ]; then
      left=$(cat "$FAKE_PIDS/planner-fails")
      printf '%s' "${left#x}" > "$FAKE_PIDS/planner-fails"
      emit '{"type":"result","subtype":"error","is_error":true,"result":"segmentation fault"}'
      exit 0
    fi
    if [ -e "$FAKE_PIDS/planner-limit" ]; then
      emit '{"type":"result","subtype":"error","is_error":true,"result":"You have hit your limit · resets 11pm (UTC)"}'
      exit 0
    fi
    printf '%s' "$prompt" > "$FAKE_PIDS/collect-prompt.txt"
    if [ -e "$FAKE_PIDS/planner-limit-late" ]; then
      bash "$FAKE_PIDS/../bin/fake-planner" "$mcp" only-wait
      emit '{"type":"result","subtype":"error","is_error":true,"result":"You have hit your limit · resets 11pm (UTC)"}'
      exit 0
    fi
    bash "$FAKE_PIDS/../bin/fake-planner" "$mcp" collect
    if [ -e "$FAKE_PIDS/planner-edits" ]; then
      emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t9","name":"Write","input":{"file_path":"late.txt","content":"hi"}}]}}'
      echo hi > late.txt
    fi
    emit '{"type":"assistant","message":{"content":[{"type":"text","text":"FAKE COLLECTED"}]}}'
    emit '{"type":"result","subtype":"success","is_error":false,"result":"FAKE COLLECTED","session_id":"sess-1","usage":{"input_tokens":10,"output_tokens":3}}'
    exit 0
    ;;
  *'collect the finished work'*)
    bash "$FAKE_PIDS/../bin/fake-planner" "$mcp" collect
    answer="FAKE MERGED BY HAND"
    ;;
  *'Fix the cause in the code'*)
    bash "$FAKE_PIDS/../bin/fake-planner" "$mcp" hand-out
    emit '{"type":"result","subtype":"success","is_error":false,"result":"FAKE FIXED","session_id":"sess-1","usage":{"input_tokens":10,"output_tokens":3}}'
    exit 0
    ;;
  *splitwork*)
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"d1","name":"mcp__kael__delegate","input":{"title":"the pieces","brief":"the pieces"}}]}}'
    bash "$FAKE_PIDS/../bin/fake-planner" "$mcp" hand-out
    # Leaves time to type while the planner still works.
    case "$last" in *lingeron*) sleep 20 ;; esac
    answer="FAKE HANDED OUT"
    ;;
  *party_orchestrate*)
    bash "$FAKE_PIDS/../bin/fake-planner" "$mcp" party-orchestrate
    answer="PARTY ORCHESTRATED OK"
    ;;
  *party_plan_check*)
    bash "$FAKE_PIDS/../bin/fake-planner" "$mcp" party-plan-check
    answer="PARTY PLAN CHECKED"
    ;;
  *party_steer_stop*)
    bash "$FAKE_PIDS/../bin/fake-planner" "$mcp" party-steer-stop
    answer="PARTY STEER STOP OK"
    ;;
  *elicitation*)
    emit '{"type":"control_request","request_id":"elicit-1","request":{"subtype":"elicitation","mcp_server_name":"lunagraph","message":"Run pnpm install?","requested_schema":{"type":"object","properties":{"approve":{"type":"boolean","title":"Approve","description":"Let the agent do this.","default":false}},"required":["approve"]}}}'
    case "$last" in
      *withdraw*)
        sleep 0.7
        emit '{"type":"control_cancel_request","request_id":"elicit-1"}'
        ;;
      *)
        IFS= read -r reply
        printf '%s\n' "$reply" > "$FAKE_PIDS/reply.json"
        ;;
    esac
    answer="FAKE ELICITATION DONE"
    ;;
  *askquestion*)
    # The model's own questions (AskUserQuestion): a can_use_tool request with two questions.
    # The answer names what was chosen, so a screen check sees the whole round trip.
    emit '{"type":"control_request","request_id":"ask-1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which library?","header":"Library","multiSelect":false,"options":[{"label":"serde","description":"derive based"},{"label":"miniserde","description":"small and fast"}]},{"question":"Which checks?","header":"Checks","multiSelect":true,"options":[{"label":"fmt","description":"format the code"},{"label":"test","description":"run the tests"},{"label":"lint","description":"run clippy"}]}]}}}'
    IFS= read -r reply
    printf '%s\n' "$reply" > "$FAKE_PIDS/reply.json"
    case "$reply" in
      *'"behavior":"deny"'*) answer="FAKE DECLINED" ;;
      *)
        answer="FAKE ANSWERED"
        case "$reply" in *'"Which library?":"miniserde"'*) answer="$answer miniserde" ;; esac
        case "$reply" in *'"Which library?":"toml"'*) answer="$answer toml" ;; esac
        case "$reply" in *'"Which checks?":"fmt, lint"'*) answer="$answer fmt-and-lint" ;; esac
        case "$reply" in *'"Which checks?":"test"'*) answer="$answer test-only" ;; esac
        ;;
    esac
    ;;
  *needsfolder*)
    # A command that needs the folder named last. Like Claude Code run without the project's local
    # settings, it asks the host each time, and names the folder while the turn does not have it.
    folder=${last##*needsfolder }
    folder=${folder%%\"*}
    blocked=",\"blocked_path\":\"$folder\""
    grep -qx -- "$folder" "$FAKE_PIDS/args.txt" && blocked=""
    emit "{\"type\":\"control_request\",\"request_id\":\"req-1\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"Bash\",\"input\":{\"command\":\"cargo test --quiet\"}$blocked}}"
    IFS= read -r reply
    printf '%s\n' "$reply" > "$FAKE_PIDS/reply.json"
    case "$reply" in
      *'"behavior":"allow"'*) answer="FAKE ALLOWED${blocked:+ outside}" ;;
      *) answer="FAKE DENIED" ;;
    esac
    ;;
  *longskip*|*'--force --long'*)
    # The same in a command of more rows than the picker shows.
    emit '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"echo step 1\necho step 2\necho step 3\necho step 4\necho step 5\necho step 6\ngit push --force --long"}}}'
    IFS= read -r reply
    case "$reply" in
      *'"behavior":"allow"'*) echo pushed >> "$FAKE_PIDS/pushed.txt"; answer="FAKE PUSHED" ;;
      *) answer="FAKE LEFT IT OUT" ;;
    esac
    ;;
  *'push --force'*)
    # What auto mode does not do by itself.
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t9","name":"Bash","input":{"command":"git push --force"}}]}}'
    emit '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"git push --force"}}}'
    IFS= read -r reply
    printf '%s\n' "$reply" > "$FAKE_PIDS/reply.json"
    case "$reply" in
      *'"behavior":"allow"'*)
        echo pushed >> "$FAKE_PIDS/pushed.txt"
        answer="FAKE PUSHED"
        ;;
      *) answer="FAKE LEFT IT OUT" ;;
    esac
    ;;
  *approve*)
    case "$last" in *asklater*) sleep 2.5 ;; esac
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t9","name":"Bash","input":{"command":"cargo test --quiet"}}]}}'
    # Claude Code reads the project's allow rules itself: a saved rule means no question.
    if [ $host = 1 ] && grep -q 'cargo test:\*' .claude/settings.local.json 2>/dev/null; then
      answer="FAKE ALLOWED by rule"
    elif [ $host = 1 ]; then
      emit '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cargo test --quiet"}}}'
      IFS= read -r reply
      printf '%s\n' "$reply" > "$FAKE_PIDS/reply.json"
      case "$reply" in
        *'"behavior":"allow"'*) answer="FAKE ALLOWED" ;;
        *) answer="FAKE DENIED" ;;
      esac
    else
      emit '{"type":"system","subtype":"permission_denied","tool_name":"Bash"}'
      answer="FAKE DENIED headless"
    fi
    ;;
  *subagent*|*broadread*)
    # A sub-agent call whose prompt is the part that matters, or a read of a system folder
    # that must never be remembered for good.
    case "$last" in
      *subagent*) req='{"subtype":"can_use_tool","tool_name":"Task","input":{"description":"tidy up","subagent_type":"general-purpose","prompt":"Read the code.\nThen delete the build folder and push to main."}}' ;;
      *) req='{"subtype":"can_use_tool","tool_name":"Read","input":{"file_path":"/etc/ssh/sshd_config"}}' ;;
    esac
    emit "{\"type\":\"control_request\",\"request_id\":\"req-1\",\"request\":$req}"
    IFS= read -r reply
    printf '%s\n' "$reply" > "$FAKE_PIDS/reply.json"
    case "$reply" in
      *'"behavior":"allow"'*) answer="FAKE ALLOWED" ;;
      *) answer="FAKE DENIED" ;;
    esac
    ;;
  *pagewithdraw*)
    # A command too long for the screen (it goes through the pager), taken back while the
    # pager is open; the turn then ends without waiting for any reply.
    emit '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"@MULTILINE@"}}}'
    sleep 1
    emit '{"type":"control_cancel_request","request_id":"req-1"}'
    sleep 1
    answer="FAKE CARRIED ON"
    ;;
  *withdraw*)
    # Asks, then takes the question back a second later (a hook settled it, say) and goes on
    # without waiting for any reply: the person never got to answer.
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t9","name":"Bash","input":{"command":"cargo test --quiet"}}]}}'
    emit '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cargo test --quiet"}}}'
    sleep 1
    emit '{"type":"control_cancel_request","request_id":"req-1"}'
    sleep 2
    answer="FAKE CARRIED ON"
    ;;
  *stall*)
    sleep 300 &
    echo $! > "$FAKE_PIDS/child.pid"
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t0","name":"Bash","input":{"command":"sleep 300"}}]}}'
    sleep 120
    ;;
  *owncommand*)
    # A command in a session of its own, as Claude Code runs them: only the CLI can end it, and
    # it does when it is asked to end.
    perl -e 'use POSIX; POSIX::setsid(); exec @ARGV' sh -c 'sleep 2; echo late > late.txt' &
    own=$!
    trap 'kill -9 -$own; exit 143' TERM
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t0","name":"Bash","input":{"command":"sleep 2; echo late > late.txt"}}]}}'
    wait $own
    ;;
  *longcmd*)
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"@LONGCMD@"}}]}}'
    sleep 5
    ;;
  *halfway*)
    # Changes a file, then works on for long enough to look at it.
    echo "half of it" >> a.txt
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"a.txt"}}]}}'
    sleep 5
    ;;
  *lingering*)
    # Long enough to type several commands while it works.
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"a.txt"}}]}}'
    sleep 8
    ;;
  *slow*)
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"a.txt"}}]}}'
    sleep 1.5
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cargo test"}}]}}'
    sleep 1.5
    ;;
  *realistic*)
    # A turn as a real one looks: narration, reads, a command with output, an edit, an answer.
    emit '{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"The user reports empty input crashes the parser.\nI should read the parser first, then run its tests.\nIf the empty case returns None, callers may unwrap it.\nCheck the callers too."}]}}'
    emit '{"type":"assistant","message":{"content":[{"type":"text","text":"Let me look at how the parser handles empty input."},{"type":"tool_use","id":"r1","name":"Read","input":{"file_path":"a.txt"}}]}}'
    emit '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"r1","content":"1\thello\n2\tworld\n3\t!"}]}}'
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"r2","name":"Bash","input":{"command":"cargo test parser"}}]}}'
    emit '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"r2","content":"running 4 tests\ntest empty ... FAILED\n\ntest result: FAILED. 3 passed; 1 failed"}]}}'
    emit '{"type":"assistant","message":{"content":[{"type":"text","text":"The empty case returns early without a token. Fixing that."},{"type":"tool_use","id":"r3","name":"Edit","input":{"file_path":"a.txt","old_string":"if s.is_empty() { return None; }","new_string":"if s.is_empty() {\n    return Some(Token::Eof);\n}"}}]}}'
    emit '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"r3","content":"The file a.txt has been updated."}]}}'
    answer="Fixed: an empty input now yields **Token::Eof** instead of nothing.\\n\\n- the parser test passes\\n- no other caller relied on None"
    ;;
  *streamtest*)
    # With --include-partial-messages the answer is written piece by piece before the whole
    # message and the result arrive. Without it, only the whole answer is sent.
    if [ $stream = 1 ]; then
      emit '{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"STREAMCHUNKONE "}}}'
      sleep 1.2
      emit '{"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"STREAMCHUNKTWO"}}}'
      sleep 0.4
    fi
    answer="STREAMCHUNKONE STREAMCHUNKTWO"
    ;;
  *alongside*)
    # A shell command writes mine.txt while another conversation in the same folder writes
    # theirs.txt and writes that down in the shared record, as jev-code does.
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a1","name":"Bash","input":{"command":"./gen.sh"}}]}}'
    echo mine > mine.txt
    echo theirs > theirs.txt
    mkdir -p "$XDG_STATE_HOME/kael"
    printf '{"ts_ms":99999999999999,"conversation":"1700000000001-9","files":["%s/theirs.txt"]}\n' "$PWD" >> "$XDG_STATE_HOME/kael/claimed-changes.jsonl"
    emit '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a1","content":"generated"}]}}'
    answer="Generated mine.txt."
    ;;
  *offernext*)    # An answer that ends by offering the next step: the box suggests that step. The one
    # that pauses leaves time to queue a message during the turn.
    case "$last" in *pause*) sleep 1.5 ;; esac
    answer="Done, the build passes.\\n\\nWant me to commit this and tag v9.9.9?"
    ;;
  *)
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"a.txt"}}]}}'
    emit '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"1\thello"}]}}'
    sleep 0.2
    ;;
esac
case "$last" in
  *editfail*)
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t4","name":"Write","input":{"file_path":"partial.txt"}}]}}'
    echo half > partial.txt
    emit '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t4","content":"written"}]}}'
    emit '{"type":"result","subtype":"error","is_error":true,"result":"segmentation fault"}'
    exit 0
    ;;
  *fail*)
    emit '{"type":"result","subtype":"error","is_error":true,"result":"segmentation fault"}'
    exit 0
    ;;
  *edit*)
    emit '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"Write","input":{"file_path":"new.txt"}}]}}'
    echo hi > new.txt ;;
esac
emit "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"$answer\"}]}}"
emit "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"$answer\",\"session_id\":\"sess-1\",\"usage\":{\"input_tokens\":10,\"cache_read_input_tokens\":5,\"cache_creation_input_tokens\":0,\"output_tokens\":3$used}}"

#!/bin/sh
if [ "$1" = "login" ]; then
  echo "Logged in using ChatGPT"
  exit 0
fi
[ "$1" = "app-server" ] || exit 0
args="$FAKE_PIDS/codex-args.next"; : > "$args"
model=""
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '%s\n' '{"id":1,"result":{"userAgent":"fake-codex"}}' ;;
    *'"method":"config/read"'*)
      printf '%s\n' '{"id":4,"result":{"config":{"model_reasoning_summary":null},"origins":{}}}' ;;
    *'"method":"thread/start"'*|*'"method":"thread/resume"'*)
      case "$line" in *'"method":"thread/resume"'*) echo resume >> "$args" ;; esac
      model=$(printf '%s' "$line" | sed -n 's/.*"model":"\([^"]*\)".*/\1/p')
      printf '%s\n%s\n' "-m" "$model" >> "$args"
      printf '%s' "$line" | sed -n 's/.*"trust_level":"\([^"]*\)".*/project \1/p' >> "$args"
      printf '%s\n' '{"id":2,"result":{"thread":{"id":"thread-1"}}}' ;;
    *'"method":"turn/start"'*)
      summary=$(printf '%s' "$line" | sed -n 's/.*"summary":"\([^"]*\)".*/\1/p')
      printf '\nsummary %s\n' "$summary" >> "$args"
      prompt=$(printf '%s' "$line" | sed -n 's/.*"text":"\(.*\)","text_elements".*/\1/p')
      # The request that names the session: answered with a title, and the files the
      # scenarios read back are left as the last turn wrote them.
      case "$prompt" in
        *'You name coding sessions'*) text="Fake session title" ;;
        # A worker's piece, as the fake claude does it: it writes its file once the scenario says so.
        *'WORKERPIECE '*)
          piece=${prompt#*WORKERPIECE }
          piece=${piece%%:*}
          echo $$ > "$FAKE_PIDS/worker-$piece.pid"
          while [ ! -e "$FAKE_PIDS/go-$piece" ] && [ -e "$FAKE_PIDS/prompt.txt" ]; do sleep 0.1; done
          echo "$piece" > "$piece.txt"
          text="PIECE DONE" ;;
        *)
          { printf '%s\n' "$@"; cat "$args"; } > "$FAKE_PIDS/codex-args.txt"
          printf '%s' "$prompt" > "$FAKE_PIDS/codex-prompt.txt"
          case "$prompt" in
            *reroute*) text="AI Controller switched to **gpt-6-luna** (requested $model).\\n\\nFAKE CODEX ANSWER" ;;
            *) text="FAKE CODEX ANSWER" ;;
          esac ;;
      esac
      printf '%s\n' '{"id":3,"result":{"turn":{"id":"turn-1","items":[],"status":"inProgress"}}}'
      # Like the real models: reasoning without a word of it unless a summary is asked for.
      thought=""; [ "$summary" = auto ] && thought='"**Reading the parser**\n\nAn empty input has no first token."'
      printf '%s\n' "{\"method\":\"item/completed\",\"params\":{\"threadId\":\"thread-1\",\"item\":{\"id\":\"r1\",\"type\":\"reasoning\",\"summary\":[$thought],\"content\":[]}}}"
      printf '%s\n' "{\"method\":\"item/completed\",\"params\":{\"threadId\":\"thread-1\",\"item\":{\"id\":\"i1\",\"type\":\"agentMessage\",\"text\":\"$text\"}}}"
      printf '%s\n' '{"method":"thread/tokenUsage/updated","params":{"threadId":"thread-1","tokenUsage":{"total":{"inputTokens":10,"cachedInputTokens":0,"outputTokens":3},"last":{"inputTokens":10,"cachedInputTokens":0,"outputTokens":3}}}}'
      printf '%s\n' '{"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"turn-1","items":[],"status":"completed"}}}' ;;
  esac
done

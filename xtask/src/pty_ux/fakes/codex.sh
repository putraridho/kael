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
    *'"method":"thread/start"'*|*'"method":"thread/resume"'*)
      case "$line" in *'"method":"thread/resume"'*) echo resume >> "$args" ;; esac
      model=$(printf '%s' "$line" | sed -n 's/.*"model":"\([^"]*\)".*/\1/p')
      printf '%s\n%s\n' "-m" "$model" >> "$args"
      printf '%s\n' '{"id":2,"result":{"thread":{"id":"thread-1"}}}' ;;
    *'"method":"turn/start"'*)
      prompt=$(printf '%s' "$line" | sed -n 's/.*"text":"\(.*\)","text_elements".*/\1/p')
      # The request that names the session: answered with a title, and the files the
      # scenarios read back are left as the last turn wrote them.
      case "$prompt" in
        *'You name coding sessions'*) text="Fake session title" ;;
        *)
          { printf '%s\n' "$@"; cat "$args"; } > "$FAKE_PIDS/codex-args.txt"
          printf '%s' "$prompt" > "$FAKE_PIDS/codex-prompt.txt"
          case "$prompt" in
            *reroute*) text="AI Controller switched to **gpt-6-luna** (requested $model).\\n\\nFAKE CODEX ANSWER" ;;
            *) text="FAKE CODEX ANSWER" ;;
          esac ;;
      esac
      printf '%s\n' '{"id":3,"result":{"turn":{"id":"turn-1","items":[],"status":"inProgress"}}}'
      printf '%s\n' "{\"method\":\"item/completed\",\"params\":{\"threadId\":\"thread-1\",\"item\":{\"id\":\"i1\",\"type\":\"agentMessage\",\"text\":\"$text\"}}}"
      printf '%s\n' '{"method":"thread/tokenUsage/updated","params":{"threadId":"thread-1","tokenUsage":{"total":{"inputTokens":10,"cachedInputTokens":0,"outputTokens":3},"last":{"inputTokens":10,"cachedInputTokens":0,"outputTokens":3}}}}'
      printf '%s\n' '{"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"turn-1","items":[],"status":"completed"}}}' ;;
  esac
done

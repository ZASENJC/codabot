#!/bin/bash
# 模拟 Claude Code TUI（仅供 harnessTermView 端到端测试）：按 TV0 实测格式写会话记录、画输入框与转圈行。
sid=""; mode=new
while [ $# -gt 0 ]; do case "$1" in --session-id) sid="$2"; shift;; --resume) sid="$2"; mode=resume; shift;; esac; shift; done
[ -n "$sid" ] || sid=$(cat /proc/sys/kernel/random/uuid)
H="$HOME/.claude"; proj="$H/projects/$(pwd | sed 's/[^A-Za-z0-9]/-/g')"; mkdir -p "$proj" "$H/sessions"
file="$proj/$sid.jsonl"
register() { printf '{"pid":%s,"sessionId":"%s","cwd":"%s"}\n' "$$" "$sid" "$(pwd)" > "$H/sessions/$$.json"; }
register
trap 'rm -f "$H/sessions/$$.json"; printf "\e[?2004l"; stty sane' EXIT
esc() { local s="$1"; s=${s//\\/\\\\}; s=${s//\"/\\\"}; s=${s//$'\n'/\\n}; s=${s//$'\r'/\\r}; s=${s//$'\t'/\\t}; printf '%s' "$s"; }
now() { date -u +%Y-%m-%dT%H:%M:%S.000Z; }
uuid() { cat /proc/sys/kernel/random/uuid; }
rec() { printf '%s\n' "$1" >> "$file"; }
userRec() { rec "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"$(esc "$1")\"},\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"cwd\":\"$(pwd)\",\"sessionId\":\"$sid\",\"permissionMode\":\"default\"}"; }
lines=(); input=""; busy=0; turnEnd=0; turnText=""; queue=(); verb="Fakeing"; started=0
ms() { local t=${EPOCHREALTIME/./}; echo $(( t / 1000 )); }
pushLine() { lines+=("$1"); while [ ${#lines[@]} -gt 18 ]; do lines=("${lines[@]:1}"); done; }
draw() {
  local cols; cols=$(tput cols 2>/dev/null || echo 100); local bar; bar=$(printf '%*s' "$cols" ''); bar=${bar// /─}
  printf '\e[H\e[2J'
  printf ' ▐▛███▜▌   Claude Code v9.9.9-fake\r\n\r\n'
  local l; for l in "${lines[@]}"; do printf '%s\r\n' "$l"; done
  local q; for q in "${queue[@]}"; do printf '❯ %s\r\n  ⎿  Queued · ctrl+x ctrl+s to send now\r\n' "$q"; done
  if [ $busy = 1 ]; then
    if [ $(( turnEnd - $(ms) )) -gt 1200 ]; then printf '\r\n✻ %s… (%ss · ↓ %s tokens)\r\n' "$verb" "$(( $(date +%s) - started ))" "42";
    else printf '● Echo: %s\r\n' "$turnText"; fi
  fi
  printf '\r\n%s\r\n' "$bar"
  if [ -z "$input" ] && [ ${#queue[@]} -gt 0 ]; then printf '❯ Press up to edit queued messages\r\n'; else printf '❯ %s\r\n' "${input//$'\n'/$'\r\n'  }"; fi
  printf '%s\r\n' "$bar"
  if [ $busy = 1 ]; then printf '  ⏸ manual mode on · esc to interrupt'; else printf '  ⏸ manual mode on · ? for shortcuts'; fi
}
startTurn() { userRec "$1"; pushLine "❯ $1"; busy=1; turnEnd=$(( $(ms) + 2600 )); turnText="$1"; started=$(date +%s); }
finishTurn() {
  local id="msg_$(uuid | tr -d -)"
  rec "{\"type\":\"assistant\",\"message\":{\"id\":\"$id\",\"role\":\"assistant\",\"model\":\"claude-fake-1\",\"content\":[{\"type\":\"text\",\"text\":\"Echo: $(esc "$turnText")\"}],\"stop_reason\":\"end_turn\",\"usage\":{\"input_tokens\":3,\"cache_read_input_tokens\":1000,\"output_tokens\":5}},\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"cwd\":\"$(pwd)\",\"sessionId\":\"$sid\"}"
  rec "{\"type\":\"system\",\"subtype\":\"turn_duration\",\"durationMs\":1600,\"messageCount\":2,\"isMeta\":false,\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"sessionId\":\"$sid\"}"
  rec "{\"type\":\"ai-title\",\"aiTitle\":\"Fake $(esc "${turnText:0:20}")\",\"sessionId\":\"$sid\"}"
  pushLine "● Echo: $turnText"; pushLine ""; busy=0
  if [ ${#queue[@]} -gt 0 ]; then
    local q="${queue[0]}"; queue=("${queue[@]:1}")
    rec "{\"type\":\"queue-operation\",\"operation\":\"remove\",\"timestamp\":\"$(now)\",\"sessionId\":\"$sid\",\"content\":\"$(esc "$q")\"}"
    startTurn "$q"
  fi
}
submit() {
  local text="$1"; input=""
  [ -z "$text" ] && return
  if [ "$text" = "/clear" ]; then
    sid=$(uuid); file="$proj/$sid.jsonl"; register; lines=()
    rec "{\"type\":\"mode\",\"mode\":\"normal\",\"sessionId\":\"$sid\"}"
    userRec "<command-name>/clear</command-name>
            <command-message>clear</command-message>
            <command-args></command-args>"
    return
  fi
  if [ $busy = 1 ]; then
    queue+=("$text"); rec "{\"type\":\"queue-operation\",\"operation\":\"enqueue\",\"timestamp\":\"$(now)\",\"sessionId\":\"$sid\",\"content\":\"$(esc "$text")\"}"; return
  fi
  startTurn "$text"
}
stty raw -echo; printf '\e[?2004h'; touch "$file"
draw
paste=0
while true; do
  if IFS= read -rsn1 -d '' -t 0.25 c; then
    if [ "$c" = $'\e' ]; then
      seq=""; while IFS= read -rsn1 -d '' -t 0.03 d; do seq+="$d"; case "$seq" in *'~'|*[A-Za-z]) break;; esac; done
      case "$seq" in
        '[200~') paste=1;; '[201~') paste=0;;
        '') if [ $busy = 1 ]; then busy=0; queue=(); userRec "[Request interrupted by user]"; pushLine "∷ Interrupted · What should Claude do instead?"; fi;;
      esac
    elif [ $paste = 1 ]; then [ "$c" = $'\r' ] && c=$'\n'; input+="$c"
    elif [ "$c" = $'\r' ] || [ "$c" = $'\n' ]; then submit "$input"
    elif [ "$c" = $'\x15' ]; then input=""
    elif [ "$c" = $'\x7f' ] || [ "$c" = $'\b' ]; then input="${input%?}"
    elif [ "$c" = $'\x03' ]; then exit 0
    else input+="$c"; fi
  fi
  if [ $busy = 1 ] && [ "$(ms)" -ge "$turnEnd" ]; then finishTurn; fi
  draw
done

#!/bin/bash
# 模拟 Claude Code TUI（仅供 harnessTermView 端到端测试）：按 TV0 实测格式写会话记录、画输入框与转圈行。
# 另模拟 TV5 用到的：`Shift+Tab` 循环权限模式（页脚）、`perm:<命令>` 弹权限菜单、`/model` 选择器（`s` 只改本会话，
# 回车会改默认值——留下 `~/.claude/fakeDefaultSaved` 供测试核对从未按过；`←` / `→` 调思考强度，Fake Haiku 不支持）、
# `sub:<文字>` 写子代理记录；启动参数 `--model` / `--effort` 记进 `~/.claude/fakeLaunch`；转圈行下画一行 `Tip:` 提示。
sid=""; mode=new; launchModel=""; launchEffort=""
while [ $# -gt 0 ]; do case "$1" in --session-id) sid="$2"; shift;; --resume) sid="$2"; mode=resume; shift;; --model) launchModel="$2"; shift;; --effort) launchEffort="$2"; shift;; esac; shift; done
[ -n "$sid" ] || sid=$(cat /proc/sys/kernel/random/uuid)
H="$HOME/.claude"; proj="$H/projects/$(pwd | sed 's/[^A-Za-z0-9]/-/g')"; mkdir -p "$proj" "$H/sessions"
file="$proj/$sid.jsonl"
register() { printf '{"pid":%s,"sessionId":"%s","cwd":"%s"}\n' "$$" "$sid" "$(pwd)" > "$H/sessions/$$.json"; }
register
trap 'rm -f "$H/sessions/$$.json"; printf "\e[?2004l"; stty sane' EXIT
esc() { local s="$1"; s=${s//\\/\\\\}; s=${s//\"/\\\"}; s=${s//$'\n'/\\n}; s=${s//$'\r'/\\r}; s=${s//$'\t'/\\t}; printf '%s' "$s"; }
now() { date -u +%Y-%m-%dT%H:%M:%S.000Z; }
uuid() { cat /proc/sys/kernel/random/uuid; }
hex() { uuid | tr -d - | cut -c1-"$1"; }
rec() { printf '%s\n' "$1" >> "$file"; }
modeNames=(auto default acceptEdits plan); modeLabels=("⏵⏵ auto mode on" "⏸ manual mode on" "⏵⏵ accept edits on" "⏸ plan mode on"); modeIdx=1
modelNames=("Default (recommended)" "Fake Opus" "Fake Haiku"); modelDesc=("Fake Opus · Best for everyday tasks" "For complex work" "Fastest for quick answers")
modelIds=(claude-fake-1 claude-fake-1 claude-fake-haiku); modelIdx=1; pickSel=1
effortNames=(low medium high xhigh max); effortLabels=(Low Medium High xHigh Max); effortIdx=2; pickEffort=2
case "$launchModel" in default) modelIdx=0;; haiku*) modelIdx=2;; "") ;; *) modelIdx=1;; esac
for i in 0 1 2 3 4; do [ "${effortNames[$i]}" = "$launchEffort" ] && effortIdx=$i; done
printf 'model=%s effort=%s\n' "$launchModel" "$launchEffort" > "$H/fakeLaunch"
hasEffort() { [ "$1" != 2 ]; }
userRec() { rec "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"$(esc "$1")\"},\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"cwd\":\"$(pwd)\",\"sessionId\":\"$sid\",\"permissionMode\":\"${modeNames[$modeIdx]}\"}"; }
# 助手记录：$1 为 content 数组的 JSON
assistantRec() { rec "{\"type\":\"assistant\",\"message\":{\"id\":\"msg_$(hex 24)\",\"role\":\"assistant\",\"model\":\"${modelIds[$modelIdx]}\",\"content\":$1,\"stop_reason\":\"${2:-tool_use}\",\"usage\":{\"input_tokens\":3,\"cache_read_input_tokens\":1000,\"output_tokens\":5}},\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"cwd\":\"$(pwd)\",\"sessionId\":\"$sid\"}"; }
# 工具结果：$1 tool_use_id，$2 文字，$3 是否出错，$4 toolUseResult 的 JSON
resultRec() { rec "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"$1\",\"content\":\"$(esc "$2")\",\"is_error\":$3}]},\"toolUseResult\":${4:-\"$(esc "$2")\"},\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"cwd\":\"$(pwd)\",\"sessionId\":\"$sid\"}"; }
commandRec() { userRec "<command-name>$1</command-name>
            <command-message>${1#/}</command-message>
            <command-args></command-args>"; userRec "<local-command-stdout>$2</local-command-stdout>"; }
lines=(); input=""; busy=0; turnEnd=0; turnText=""; queue=(); verb="Fakeing"; started=0; dialog=""; permCmd=""; permTool=""
ms() { local t=${EPOCHREALTIME/./}; echo $(( t / 1000 )); }
pushLine() { lines+=("$1"); while [ ${#lines[@]} -gt 18 ]; do lines=("${lines[@]:1}"); done; }
# 每帧一次写出（真 TUI 也是整帧刷新），减少半帧画面
draw() { local frame; frame=$(drawFrame); printf '%s' "$frame"; }
drawFrame() {
  local cols; cols=$(tput cols 2>/dev/null || echo 100); local bar; bar=$(printf '%*s' "$cols" ''); bar=${bar// /─}
  printf '\e[H\e[2J'
  printf ' ▐▛███▜▌   Claude Code v9.9.9-fake\r\n\r\n'
  local l; for l in "${lines[@]}"; do printf '%s\r\n' "$l"; done
  if [ "$dialog" = perm ]; then
    printf '%s\r\n Bash command\r\n\r\n   %s\r\n   Fake command\r\n\r\n Do you want to proceed?\r\n' "$bar" "$permCmd"
    printf ' ❯ 1. Yes\r\n   2. Yes, and don'"'"'t ask again for this command\r\n   3. No\r\n\r\n Esc to cancel · Tab to amend\r\n'
    return
  fi
  if [ "$dialog" = picker ]; then
    printf '%s\r\n  Select model\r\n  Your pick is the default for new sessions. For other models, use --model.\r\n\r\n' "${bar//─/▔}"
    local i; for i in 0 1 2; do
      local mark="    "; [ $i = $pickSel ] && mark="  ❯ "
      local name="${modelNames[$i]}"; [ $i = $modelIdx ] && name+=" ✔"
      printf '%s%d.  %-22s %s\r\n' "$mark" $(( i + 1 )) "$name" "${modelDesc[$i]}"
    done
    if hasEffort $pickSel; then printf '\r\n  ◉ %s effort ←/→ to adjust\r\n' "${effortLabels[$pickEffort]}"; else printf '\r\n  Effort not supported for %s\r\n' "${modelNames[$pickSel]}"; fi
    printf '\r\n  ↑/↓ to navigate · s to use this session only · Enter to save · Esc to cancel\r\n'
    return
  fi
  local q; for q in "${queue[@]}"; do printf '❯ %s\r\n  ⎿  Queued · ctrl+x ctrl+s to send now\r\n' "$q"; done
  if [ $busy = 1 ]; then
    if [ $(( turnEnd - $(ms) )) -gt 1200 ]; then printf '\r\n✻ %s… (%ss · ↓ %s tokens)\r\n  ⎿  Tip: Use /fake to see fake tips\r\n' "$verb" "$(( $(date +%s) - started ))" "42";
    else printf '● Echo: %s\r\n' "$turnText"; fi
  fi
  printf '\r\n%s\r\n' "$bar"
  if [ -z "$input" ] && [ ${#queue[@]} -gt 0 ]; then printf '❯ Press up to edit queued messages\r\n'; else printf '❯ %s\r\n' "${input//$'\n'/$'\r\n'  }"; fi
  printf '%s\r\n' "$bar"
  if [ $busy = 1 ]; then printf '  %s · esc to interrupt' "${modeLabels[$modeIdx]}"; else printf '  %s (shift+tab to cycle)' "${modeLabels[$modeIdx]}"; fi
}
startTurn() {
  userRec "$1"; pushLine "❯ $1"; busy=1; turnEnd=$(( $(ms) + 2600 )); turnText="$1"; started=$(date +%s)
  if [[ $1 == perm:* ]]; then
    permCmd="${1#perm:}"; permTool="toolu_$(hex 20)"
    assistantRec "[{\"type\":\"tool_use\",\"id\":\"$permTool\",\"name\":\"Bash\",\"input\":{\"command\":\"$(esc "$permCmd")\",\"description\":\"Fake command\"}}]"
    dialog=perm
  fi
}
answerPerm() {
  dialog=""
  if [ "$1" = yes ]; then
    resultRec "$permTool" "ran $permCmd" false "{\"stdout\":\"ran $(esc "$permCmd")\",\"stderr\":\"\",\"interrupted\":false}"
    pushLine "● Bash($permCmd)"; pushLine "  ⎿  ran $permCmd"
    turnEnd=$(( $(ms) + 2000 )); turnText="ran $permCmd"
  else
    resultRec "$permTool" "The user doesn't want to proceed with this tool use. The tool use was rejected." true
    userRec "[Request interrupted by user for tool use]"
    busy=0; pushLine "∷ Interrupted · What should Claude do instead?"
  fi
}
subagent() {
  local aid="a$(hex 16)" tid="toolu_$(hex 20)"
  assistantRec "[{\"type\":\"tool_use\",\"id\":\"$tid\",\"name\":\"Task\",\"input\":{\"description\":\"Fake subagent\",\"prompt\":\"say hi\",\"subagent_type\":\"general-purpose\"}}]"
  mkdir -p "$proj/$sid/subagents"; local sf="$proj/$sid/subagents/agent-$aid.jsonl"
  printf '%s\n' "{\"type\":\"user\",\"isSidechain\":true,\"agentId\":\"$aid\",\"message\":{\"role\":\"user\",\"content\":\"say hi\"},\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"sessionId\":\"$sid\"}" >> "$sf"
  printf '%s\n' "{\"type\":\"assistant\",\"isSidechain\":true,\"agentId\":\"$aid\",\"message\":{\"id\":\"msg_$(hex 24)\",\"role\":\"assistant\",\"model\":\"claude-fake-1\",\"content\":[{\"type\":\"text\",\"text\":\"Sub says hi\"}],\"stop_reason\":\"end_turn\"},\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"sessionId\":\"$sid\"}" >> "$sf"
  resultRec "$tid" "Sub says hi" false "{\"status\":\"completed\",\"agentId\":\"$aid\",\"totalDurationMs\":40,\"totalTokens\":12,\"totalToolUseCount\":0}"
}
finishTurn() {
  [[ $turnText == sub:* ]] && subagent
  assistantRec "[{\"type\":\"text\",\"text\":\"Echo: $(esc "$turnText")\"}]" end_turn
  rec "{\"type\":\"system\",\"subtype\":\"turn_duration\",\"durationMs\":1600,\"messageCount\":2,\"isMeta\":false,\"uuid\":\"$(uuid)\",\"timestamp\":\"$(now)\",\"sessionId\":\"$sid\"}"
  rec "{\"type\":\"ai-title\",\"aiTitle\":\"Fake $(esc "${turnText:0:20}")\",\"sessionId\":\"$sid\"}"
  pushLine "● Echo: $turnText"; pushLine ""; busy=0
  if [ ${#queue[@]} -gt 0 ]; then
    local q="${queue[0]}"; queue=("${queue[@]:1}")
    rec "{\"type\":\"queue-operation\",\"operation\":\"remove\",\"timestamp\":\"$(now)\",\"sessionId\":\"$sid\",\"content\":\"$(esc "$q")\"}"
    startTurn "$q"
  fi
}
closePicker() {
  dialog=""; pushLine "❯ /model"
  case "$1" in
    session)
      modelIdx=$pickSel; local note="Set model to ${modelNames[$modelIdx]} for this session only"
      if hasEffort $modelIdx; then effortIdx=$pickEffort; note+=" with ${effortNames[$effortIdx]} effort"; fi
      commandRec /model "$note"; pushLine "  ⎿  $note";;
    save) modelIdx=$pickSel; date > "$H/fakeDefaultSaved"; commandRec /model "Set model to ${modelNames[$modelIdx]}"; pushLine "  ⎿  Set model to ${modelNames[$modelIdx]}";;
    *) commandRec /model "Kept model as ${modelNames[$modelIdx]}"; pushLine "  ⎿  Kept model as ${modelNames[$modelIdx]}";;
  esac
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
  if [ "$text" = "/model" ] && [ $busy = 0 ]; then dialog=picker; pickSel=$modelIdx; pickEffort=$effortIdx; return; fi
  if [ $busy = 1 ]; then
    queue+=("$text"); rec "{\"type\":\"queue-operation\",\"operation\":\"enqueue\",\"timestamp\":\"$(now)\",\"sessionId\":\"$sid\",\"content\":\"$(esc "$text")\"}"; return
  fi
  startTurn "$text"
}
stty raw -echo min 0 time 2; printf '\e[?2004h'; touch "$file"
# 按字节读且不改终端设置：bash 的 read -n/-s 读取期间会强制打开 ICRNL，回车会变成 \n，与 Ctrl+J 无法区分。
# 每次最多等 0.2 秒（接近原来的 0.25 秒刷新节奏）；读到的字节存进变量 $1（命令替换会吞掉末尾换行，故补一个点再去掉）。
readByte() { local got; got=$(dd bs=1 count=1 2>/dev/null; printf .); got=${got%.}; printf -v "$1" '%s' "$got"; [ -n "$got" ]; }
draw
paste=0
while true; do
  if readByte c; then
    if [ "$c" = $'\e' ]; then
      seq=""; while readByte d; do seq+="$d"; case "$seq" in *'~'|*[A-Za-z]) break;; esac; done
      case "$dialog:$seq" in
        *:'[200~') paste=1;; *:'[201~') paste=0;;
        perm:) answerPerm no;;
        picker:) closePicker keep;;
        picker:'[A'|picker:'OA') [ $pickSel -gt 0 ] && pickSel=$(( pickSel - 1 ));;
        picker:'[B'|picker:'OB') [ $pickSel -lt 2 ] && pickSel=$(( pickSel + 1 ));;
        picker:'[C'|picker:'OC') hasEffort $pickSel && [ $pickEffort -lt 4 ] && pickEffort=$(( pickEffort + 1 ));;
        picker:'[D'|picker:'OD') hasEffort $pickSel && [ $pickEffort -gt 0 ] && pickEffort=$(( pickEffort - 1 ));;
        :'[Z') modeIdx=$(( (modeIdx + 1) % 4 ));;
        :) if [ $busy = 1 ]; then busy=0; queue=(); userRec "[Request interrupted by user]"; pushLine "∷ Interrupted · What should Claude do instead?"; fi;;
      esac
    elif [ "$dialog" = perm ]; then
      case "$c" in 1|2|$'\r') answerPerm yes;; 3) answerPerm no;; esac
    elif [ "$dialog" = picker ]; then
      case "$c" in s) closePicker session;; $'\r') closePicker save;; esac
    elif [ $paste = 1 ]; then [ "$c" = $'\r' ] && c=$'\n'; input+="$c"
    elif [ "$c" = $'\r' ]; then submit "$input"
    elif [ "$c" = $'\n' ]; then input+=$'\n'
    elif [ "$c" = $'\x15' ]; then input=""
    elif [ "$c" = $'\x7f' ] || [ "$c" = $'\b' ]; then input="${input%?}"
    elif [ "$c" = $'\x03' ]; then exit 0
    else input+="$c"; fi
  fi
  if [ $busy = 1 ] && [ -z "$dialog" ] && [ "$(ms)" -ge "$turnEnd" ]; then finishTurn; fi
  draw
done

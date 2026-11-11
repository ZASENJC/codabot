#!/usr/bin/env bash
set -euo pipefail

export NODE_ENV="${NODE_ENV:-production}"
export CODA_CONTAINER="1"
export CODA_REMOTE_SERVE="${CODA_REMOTE_SERVE:-1}"
export CODA_DATA_DIR="${CODA_DATA_DIR:-/app/data}"
export CODA_SERVER_PORT="${CODA_SERVER_PORT:-3000}"
# 容器内监听全部网卡，由宿主机 docker 端口映射控制是否仅限 127.0.0.1 访问。
export CODA_SERVER_HOST="${CODA_SERVER_HOST:-0.0.0.0}"
export CODA_MOBILE_LINK_PORT="${CODA_MOBILE_LINK_PORT:-43123}"

mkdir -p "$CODA_DATA_DIR/workspaces" "$HOME/.coda"

generateRandomPassword() {
  local pwd=""
  if command -v openssl >/dev/null 2>&1; then
    pwd="$(openssl rand -base64 24 | LC_ALL=C tr -dc 'A-Za-z0-9' | cut -c1-16)"
  fi
  if [ "${#pwd}" -lt 12 ] && [ -r /dev/urandom ]; then
    pwd="$(dd if=/dev/urandom bs=64 count=1 2>/dev/null | LC_ALL=C tr -dc 'A-Za-z0-9' | cut -c1-16)"
  fi
  if [ "${#pwd}" -lt 12 ]; then
    echo "[错误] 无法生成随机 VNC 密码，请显式设置 CODA_VNC_PASSWORD。" >&2
    exit 1
  fi
  printf '%s' "$pwd"
}

if [ "${CODA_DESKTOP_GUI:-0}" = "1" ]; then
  if ! command -v Xvfb >/dev/null 2>&1; then
    echo "[错误] 当前容器镜像未包含桌面组件，请使用带桌面选项（WITH_DESKTOP=1）重新安装。" >&2
    exit 1
  fi
  export DISPLAY="${DISPLAY:-:1}"
  displayNum="${DISPLAY#:}"
  rm -f "/tmp/.X${displayNum}-lock" "/tmp/.X11-unix/X${displayNum}"
  mkdir -p /tmp/.X11-unix

  if command -v dbus-daemon >/dev/null 2>&1; then
    mkdir -p /run/dbus
    dbus-daemon --system --fork >/dev/null 2>&1 || true
  fi

  Xvfb "$DISPLAY" -screen 0 "${CODA_SCREEN_RESOLUTION:-1280x800x24}" -ac +extension GLX +render -noreset >/tmp/xvfb.log 2>&1 &
  sleep 0.5

  if command -v openbox >/dev/null 2>&1; then
    openbox >/tmp/openbox.log 2>&1 &
  fi

  vncPort="${CODA_VNC_PORT:-5900}"
  novncPort="${CODA_NOVNC_PORT:-6080}"
  vncPasswordFile="$CODA_DATA_DIR/vncPassword"
  vncPassword="${CODA_VNC_PASSWORD:-}"
  if [ -z "$vncPassword" ] && [ -s "$vncPasswordFile" ]; then
    vncPassword="$(tr -d '\r\n' < "$vncPasswordFile")"
  fi
  if [ -z "$vncPassword" ]; then
    vncPassword="$(generateRandomPassword)"
    (umask 077 && printf '%s\n' "$vncPassword" > "$vncPasswordFile")
    chmod 600 "$vncPasswordFile"
    echo "[容器桌面] 未设置 CODA_VNC_PASSWORD，已自动生成随机密码并保存至 $vncPasswordFile（只打印一次）：$vncPassword"
  else
    (umask 077 && printf '%s\n' "$vncPassword" > "$vncPasswordFile")
    chmod 600 "$vncPasswordFile"
  fi
  unset CODA_VNC_PASSWORD
  x11vnc -display "$DISPLAY" -forever -shared -rfbport "$vncPort" -localhost -passwd "$vncPassword" -quiet >/tmp/x11vnc.log 2>&1 &

  if command -v websockify >/dev/null 2>&1 && [ -d /usr/share/novnc ]; then
    websockify --web=/usr/share/novnc/ "$novncPort" "127.0.0.1:${vncPort}" >/tmp/novnc.log 2>&1 &
    echo "[容器桌面已启动]: http://localhost:${novncPort}/vnc.html?autoconnect=true&resize=scale"
  fi

  (
    for _ in $(seq 1 60); do
      if curl -fsS "http://127.0.0.1:${CODA_SERVER_PORT}/" >/dev/null 2>&1; then
        browserBin=""
        for candidate in chromium chromium-browser google-chrome; do
          if command -v "$candidate" >/dev/null 2>&1; then
            browserBin="$candidate"
            break
          fi
        done
        if [ -n "$browserBin" ]; then
          "$browserBin" \
            --no-sandbox \
            --disable-setuid-sandbox \
            --disable-dev-shm-usage \
            --no-first-run \
            --no-default-browser-check \
            --window-position=20,20 \
            --window-size=1240,760 \
            --app="http://127.0.0.1:${CODA_SERVER_PORT}/?desktop=1" >/tmp/codaDesktopWindow.log 2>&1 &
        fi
        break
      fi
      sleep 0.5
    done
  ) &
fi

exec bun /app/build/server/index.js

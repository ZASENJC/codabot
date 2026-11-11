#!/usr/bin/env bash
set -euo pipefail

scriptDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
projectDir="$(cd "$scriptDir/../../../.." && pwd)"
containerName="${CODA_CONTAINER_NAME:-coda-bot}"
dataRoot="${CODA_LINUX_DATA_ROOT:-$HOME/.coda-container}"
codaHome="${CODA_BOT_HOME:-$HOME/.coda}"
serverPort="${CODA_SERVER_PORT:-3000}"
mobileLinkPort="${CODA_MOBILE_LINK_PORT:-43123}"
novncPort="${CODA_NOVNC_PORT:-6080}"
bindAddress="${CODA_BIND_ADDRESS:-127.0.0.1}"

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

detectHostIps() {
  if command -v hostname >/dev/null 2>&1 && hostname -I >/dev/null 2>&1; then
    hostname -I | tr ' ' '\n' | grep -E '^(10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.|100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.)' | paste -sd, - || true
  elif command -v ip >/dev/null 2>&1; then
    ip -4 -o addr show scope global | awk '{split($4, a, "/"); print a[1]}' | grep -E '^(10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.|100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.)' | paste -sd, - || true
  fi
}

printPairInfo() {
  local targetUrl="${1:-}"
  for _ in $(seq 1 30); do
    if docker exec "$containerName" curl -fsS "http://127.0.0.1:${serverPort}/" >/dev/null 2>&1; then
      break
    fi
    sleep 1
  done
  if [ -n "$targetUrl" ]; then
    docker exec "$containerName" bun /app/build/server/remotePair.js "$targetUrl"
  else
    docker exec "$containerName" bun /app/build/server/remotePair.js
  fi
}

runContainerInstall() {
  local withDesktop="$1"
  if ! command -v docker >/dev/null 2>&1; then
    echo "[错误] 未检测到 docker，请先安装 Docker Engine。" >&2
    exit 1
  fi

  if [ "$bindAddress" = "localhost" ]; then bindAddress="127.0.0.1"; fi
  local portHost="$bindAddress"
  if [[ "$portHost" == *:* && "$portHost" != \[*\] ]]; then portHost="[$portHost]"; fi

  local imageTag="coda-bot:headless"
  local modeLabel="仅后端服务（远程连接版）"
  if [ "$withDesktop" = "1" ]; then
    imageTag="coda-bot:desktop"
    modeLabel="完整桌面环境（容器桌面 + 远程连接版）"
  fi

  echo "========================================"
  echo "正在构建 Coda Bot Linux 容器镜像：${modeLabel}"
  echo "========================================"
  docker build \
    -f "$scriptDir/linuxContainer.dockerfile" \
    --build-arg "WITH_DESKTOP=${withDesktop}" \
    --build-arg "CODA_DESKTOP_ACCOUNT_ORIGIN=${CODA_DESKTOP_ACCOUNT_ORIGIN:-https://auth.codabot.app}" \
    --build-arg "CODA_DESKTOP_GATEWAY_ORIGIN=${CODA_DESKTOP_GATEWAY_ORIGIN:-https://gateway.codabot.app}" \
    --build-arg "CODA_DESKTOP_WORKBENCH_ORIGIN=${CODA_DESKTOP_WORKBENCH_ORIGIN:-https://web.codabot.app}" \
    -t "$imageTag" \
    "$projectDir"

  mkdir -p "$dataRoot/data/workspaces" "$codaHome"
  local hostAddress="${CODA_HOST_ADDRESS:-$(detectHostIps)}"
  if [ -z "$hostAddress" ]; then
    hostAddress="127.0.0.1"
  fi

  if [ "$bindAddress" != "127.0.0.1" ] && [ "$bindAddress" != "::1" ] && [ "$bindAddress" != "[::1]" ]; then
    echo "========================================" >&2
    echo "[安全警告] CODA_BIND_ADDRESS=${bindAddress} 已将 Web 界面（${serverPort}）$(if [ "$withDesktop" = "1" ]; then printf "与 noVNC 桌面（%s）" "$novncPort"; fi)暴露到非本机网卡！" >&2
    echo "[安全警告] 3000 端口 Web 界面不含登录认证，6080 端口连接容器内桌面管理会话；请仅在严格受控的可信网络或带鉴权的反向代理后使用。" >&2
    echo "========================================" >&2
  fi

  local vncPassword="${CODA_VNC_PASSWORD:-}"
  local generatedVncPassword="0"
  local vncPasswordFile="$dataRoot/data/vncPassword"
  if [ "$withDesktop" = "1" ]; then
    if [ -z "$vncPassword" ]; then
      vncPassword="$(generateRandomPassword)"
      generatedVncPassword="1"
    fi
    # 密码由新容器入口在启动后保存；创建失败时不能覆盖仍在运行的旧容器凭据。
  fi

  local portArgs=(
    -p "${portHost}:${serverPort}:3000"
    -p "${mobileLinkPort}:43123"
  )
  if [ "$withDesktop" = "1" ]; then
    portArgs+=(-p "${portHost}:${novncPort}:6080")
  fi

  # 先创建但不启动替代容器，让 Docker 校验地址、端口和挂载；失败时旧容器继续运行。
  local replacementId
  replacementId="$(docker create \
    --restart unless-stopped \
    --shm-size=1g \
    "${portArgs[@]}" \
    -e "CODA_DESKTOP_GUI=${withDesktop}" \
    -e "CODA_REMOTE_SERVE=1" \
    -e "CODA_HOST_ADDRESS=${hostAddress}" \
    -e "CODA_MOBILE_LINK_PUBLIC_URL=${CODA_MOBILE_LINK_PUBLIC_URL:-}" \
    -e "CODA_VNC_PASSWORD=${vncPassword}" \
    -v "$dataRoot/data:/app/data" \
    -v "$codaHome:/root/.coda" \
    "$imageTag")"

  if docker ps -a --format '{{.Names}}' | grep -Fxq "$containerName"; then
    echo "正在停止并移除已有容器 $containerName（保留持久化数据目录）..."
    if ! docker rm -f "$containerName" >/dev/null; then
      docker rm "$replacementId" >/dev/null
      return 1
    fi
  fi
  if ! docker rename "$replacementId" "$containerName"; then
    docker rm "$replacementId" >/dev/null
    return 1
  fi
  docker start "$containerName" >/dev/null

  echo "容器 $containerName 已启动，正在生成远程连接配对信息..."
  printPairInfo || true

  local primaryIp="${hostAddress%%,*}"
  local webHost="$bindAddress"
  if [ "$webHost" = "0.0.0.0" ] || [ "$webHost" = "::" ] || [ "$webHost" = "[::]" ]; then
    webHost="$primaryIp"
  fi
  if [[ "$webHost" == *:* && "$webHost" != \[*\] ]]; then webHost="[$webHost]"; fi
  echo ""
  echo "持久化目录："
  echo "  应用数据与工作区: $dataRoot/data"
  echo "  Coda 专属工作区:  $codaHome"
  echo "访问入口："
  echo "  Web 界面:         http://${webHost}:${serverPort}"
  echo "  设备互联端口:     https://${primaryIp}:${mobileLinkPort}"
  if [ "$withDesktop" = "1" ]; then
    echo "  容器桌面(noVNC):  http://${webHost}:${novncPort}/vnc.html?autoconnect=true&resize=scale"
    if [ "$generatedVncPassword" = "1" ]; then
      echo "  noVNC 初始密码:   ${vncPassword}（只打印一次，已保存至 $vncPasswordFile，权限 0600）"
    else
      echo "  noVNC 密码文件:   $vncPasswordFile（权限 0600）"
    fi
  fi
  echo "常用管理命令："
  echo "  重新生成配对码:   $0 pair [可选公网HTTPS地址]"
  echo "  查看容器状态:     $0 status"
  echo "  停止容器:         $0 stop"
}

runNativeDesktopInstall() {
  if [ "$(uname -s)" != "Linux" ]; then
    echo "[错误] 原生 Linux 桌面版必须在 Linux 系统上构建与安装。" >&2
    exit 1
  fi
  echo "========================================"
  echo "正在构建并打包原生 Linux 桌面版 Coda Bot"
  echo "========================================"
  cd "$projectDir"
  export CODA_DESKTOP_ACCOUNT_ORIGIN="${CODA_DESKTOP_ACCOUNT_ORIGIN:-https://auth.codabot.app}"
  export CODA_DESKTOP_GATEWAY_ORIGIN="${CODA_DESKTOP_GATEWAY_ORIGIN:-https://gateway.codabot.app}"
  export CODA_DESKTOP_WORKBENCH_ORIGIN="${CODA_DESKTOP_WORKBENCH_ORIGIN:-https://web.codabot.app}"
  bun run package:desktop
  local debFile
  debFile="$(find "$projectDir/build/desktop/artifacts" -maxdepth 2 -name '*.deb' | head -n 1 || true)"
  if [ -n "$debFile" ] && command -v dpkg >/dev/null 2>&1; then
    echo "已生成安装包: $debFile"
    if [ "$(id -u)" -eq 0 ]; then
      apt-get install -y "$debFile" || dpkg -i "$debFile"
    elif command -v sudo >/dev/null 2>&1; then
      sudo apt-get install -y "$debFile" || sudo dpkg -i "$debFile"
    else
      echo "请使用 root 权限安装: dpkg -i \"$debFile\""
    fi
  else
    echo "构建完成，产物位于: $projectDir/build/desktop/artifacts"
  fi
}

cmd="${1:-}"
case "$cmd" in
  --headless|headless)
    runContainerInstall "0"
    ;;
  --desktop|desktop)
    runContainerInstall "1"
    ;;
  --native|native)
    runNativeDesktopInstall
    ;;
  pair)
    printPairInfo "${2:-}"
    ;;
  status)
    docker ps -f "name=^/${containerName}$"
    if [ -f "$dataRoot/data/vncPassword" ]; then
      echo "noVNC 密码文件: $dataRoot/data/vncPassword（权限 0600，可执行 cat \"$dataRoot/data/vncPassword\" 查看）"
    fi
    ;;
  stop)
    docker stop "$containerName"
    ;;
  uninstall)
    docker rm -f "$containerName"
    echo "已移除容器 $containerName（数据目录 $dataRoot 与 $codaHome 已保留）。"
    ;;
  *)
    echo "========================================"
    echo "  Coda Bot Linux 安装向导"
    echo "========================================"
    echo "请选择安装版本（参考 GrokBot 容器化与桌面选装）："
    echo "  1) 容器版 · 仅后端服务（用于远程连接：设备互联 / 云端接力，不安装桌面环境）"
    echo "  2) 容器版 · 安装桌面环境（内置虚拟桌面 + noVNC 网页桌面 + 远程连接）"
    echo "  3) 原生 Linux 桌面安装版（在本机直接构建并安装桌面客户端 .deb）"
    printf "请输入选项 [1/2/3，默认 1]: "
    read -r choice
    case "${choice:-1}" in
      1) runContainerInstall "0" ;;
      2) runContainerInstall "1" ;;
      3) runNativeDesktopInstall ;;
      *) echo "无效选项: $choice" >&2; exit 1 ;;
    esac
    ;;
esac

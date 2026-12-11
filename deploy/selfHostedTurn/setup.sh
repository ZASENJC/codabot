#!/usr/bin/env bash
set -euo pipefail
shopt -u patsub_replacement 2>/dev/null || true

scriptDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
templateFile="${scriptDir}/turnserverTemplate.conf"
configFile="${scriptDir}/turnserver.conf"
tlsOverrideFile="${scriptDir}/compose.override.yaml"
tlsDir="${scriptDir}/tls"
tmpConfig=""

cleanupTmp() {
  if [[ -n "${tmpConfig}" && -f "${tmpConfig}" ]]; then
    rm -f "${tmpConfig}"
  fi
}
trap cleanupTmp EXIT

publicIp=""
localIp=""
port="3478"
tlsDomain=""
tlsPort="5349"
certPath=""
pkeyPath=""
noTcp="0"

usage() {
  cat <<'EOF'
用法：bash setup.sh [选项]

选项：
  --public-ip <IP>     公网 IPv4（无法从云元数据自动探测时必填）
  --local-ip <IP>      本机内网 IPv4（默认自动识别出网网卡 IP）
  --port <端口>        STUN/TURN 监听端口（默认 3478）
  --tls-domain <域名>  可选：TURN over TLS 域名（需同时传 --cert 与 --pkey）
  --tls-port <端口>    可选：TLS 监听端口（默认 5349）
  --cert <路径>        可选：PEM 证书路径（容器内或宿主机挂载路径，仅与 --tls-domain 联用）
  --pkey <路径>        可选：PEM 私钥路径
  --no-tcp             关闭 TCP 3478 监听（连接串附带 &tcp=0）
  -h, --help           显示此帮助
EOF
}

requireArgValue() {
  if [[ "$1" -lt 2 || -z "${3:-}" ]]; then
    echo "选项 $2 缺少参数值" >&2
    usage >&2
    exit 1
  fi
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --public-ip)
      requireArgValue "$#" "$1" "${2:-}"
      publicIp="$2"
      shift 2
      ;;
    --local-ip)
      requireArgValue "$#" "$1" "${2:-}"
      localIp="$2"
      shift 2
      ;;
    --port)
      requireArgValue "$#" "$1" "${2:-}"
      port="$2"
      shift 2
      ;;
    --tls-domain)
      requireArgValue "$#" "$1" "${2:-}"
      tlsDomain="$2"
      shift 2
      ;;
    --tls-port)
      requireArgValue "$#" "$1" "${2:-}"
      tlsPort="$2"
      shift 2
      ;;
    --cert)
      requireArgValue "$#" "$1" "${2:-}"
      certPath="$2"
      shift 2
      ;;
    --pkey)
      requireArgValue "$#" "$1" "${2:-}"
      pkeyPath="$2"
      shift 2
      ;;
    --no-tcp)
      noTcp="1"
      shift 1
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "未知参数：$1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

if [[ "${EUID}" -ne 0 ]]; then
  echo "请用 root 运行：sudo bash setup.sh（需要把含密钥的配置文件交给容器用户只读，并调用 Docker）。" >&2
  exit 1
fi

isValidIpv4() {
  local ip="$1"
  [[ "${ip}" =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]] || return 1
  local o1 o2 o3 o4
  IFS='.' read -r o1 o2 o3 o4 <<<"${ip}"
  for octet in "${o1}" "${o2}" "${o3}" "${o4}"; do
    [[ "${octet}" =~ ^(0|[1-9][0-9]{0,2})$ ]] || return 1
    (( 10#${octet} <= 255 )) || return 1
  done
  return 0
}

isValidPort() {
  local p="$1"
  [[ "${p}" =~ ^[1-9][0-9]{0,4}$ ]] || return 1
  (( 10#${p} <= 65535 ))
}

isValidDomain() {
  local d="$1"
  [[ "${#d}" -ge 1 && "${#d}" -le 253 ]] || return 1
  [[ ! "${d}" =~ [[:cntrl:][:space:]] ]] || return 1
  [[ "${d}" =~ ^([A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?\.)+[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?$ ]]
}

isSafeFilePath() {
  local p="$1"
  [[ "${p}" == /* ]] || return 1
  [[ ! "${p}" =~ [[:cntrl:]] ]] || return 1
  [[ -f "${p}" ]]
}

generateSecretHex() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 32
    return
  fi
  if command -v od >/dev/null 2>&1; then
    od -An -tx1 -N32 /dev/urandom | tr -d ' \n'
    echo
    return
  fi
  echo "缺少 openssl 或 od，无法生成安全随机密钥" >&2
  exit 1
}

detectLocalIp() {
  if command -v ip >/dev/null 2>&1; then
    local routeIp
    routeIp="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for(i=1;i<=NF;i++) if($i=="src") {print $(i+1); exit}}' || true)"
    if isValidIpv4 "${routeIp}"; then
      echo "${routeIp}"
      return
    fi
  fi
  if command -v hostname >/dev/null 2>&1; then
    local hostIp
    hostIp="$(hostname -I 2>/dev/null | awk '{print $1}' || true)"
    if isValidIpv4 "${hostIp}"; then
      echo "${hostIp}"
      return
    fi
  fi
  return 1
}

detectPublicIp() {
  if command -v curl >/dev/null 2>&1; then
    local tcIp
    tcIp="$(curl -fsS --max-time 2 http://metadata.tencentyun.com/latest/meta-data/public-ipv4 2>/dev/null || true)"
    if isValidIpv4 "${tcIp}"; then
      echo "${tcIp}"
      return
    fi
  fi
  return 1
}

if ! isValidPort "${port}"; then
  echo "端口无效：${port}" >&2
  exit 1
fi

if [[ -n "${tlsDomain}" ]]; then
  if ! isValidDomain "${tlsDomain}"; then
    echo "TLS 域名格式无效：${tlsDomain}" >&2
    exit 1
  fi
  if ! isValidPort "${tlsPort}"; then
    echo "TLS 端口无效：${tlsPort}" >&2
    exit 1
  fi
  if [[ -z "${certPath}" || -z "${pkeyPath}" ]]; then
    echo "启用 --tls-domain 时必须同时指定 --cert 与 --pkey" >&2
    exit 1
  fi
  if ! isSafeFilePath "${certPath}"; then
    echo "TLS 证书文件不存在或路径无效（须为绝对路径）：${certPath}" >&2
    exit 1
  fi
  if ! isSafeFilePath "${pkeyPath}"; then
    echo "TLS 私钥文件不存在或路径无效（须为绝对路径）：${pkeyPath}" >&2
    exit 1
  fi
fi

if [[ -z "${localIp}" ]]; then
  localIp="$(detectLocalIp || true)"
fi
if ! isValidIpv4 "${localIp}"; then
  echo "未能自动识别内网 IPv4，请通过 --local-ip 显式传入。" >&2
  exit 1
fi

if [[ -z "${publicIp}" ]]; then
  publicIp="$(detectPublicIp || true)"
fi
if ! isValidIpv4 "${publicIp}"; then
  echo "未能从云元数据探测公网 IPv4，请传入 --public-ip <公网IP>。" >&2
  exit 1
fi

if [[ ! -f "${templateFile}" ]]; then
  echo "未找到配置模板：${templateFile}" >&2
  exit 1
fi

secretHex="$(generateSecretHex)"
extraLines=""
if [[ "${noTcp}" == "1" ]]; then
  extraLines="${extraLines}no-tcp"$'\n'
fi
if [[ -n "${tlsDomain}" ]]; then
  if [[ -L "${tlsDir}" ]]; then
    echo "TLS 目录路径不安全（不可为符号链接）：${tlsDir}" >&2
    exit 1
  fi
  (umask 077 && mkdir -p "${tlsDir}")
  if ! chown 0:65534 "${tlsDir}"; then
    echo "无法设置 ${tlsDir} 属主，已中止。" >&2
    exit 1
  fi
  chmod 750 "${tlsDir}"
  (umask 077 && cp -L "${certPath}" "${tlsDir}/cert.pem" && cp -L "${pkeyPath}" "${tlsDir}/pkey.pem")
  if ! chown 0:65534 "${tlsDir}/cert.pem" "${tlsDir}/pkey.pem"; then
    echo "无法设置 TLS 证书文件属主，已中止。" >&2
    exit 1
  fi
  chmod 640 "${tlsDir}/cert.pem" "${tlsDir}/pkey.pem"

  cat > "${tlsOverrideFile}" <<'EOF'
services:
  coturn:
    volumes:
      - ./tls:/etc/coturn/tls:ro
EOF
  chmod 644 "${tlsOverrideFile}"

  extraLines="${extraLines}tls-listening-port=${tlsPort}"$'\n'
  extraLines="${extraLines}cert=/etc/coturn/tls/cert.pem"$'\n'
  extraLines="${extraLines}pkey=/etc/coturn/tls/pkey.pem"$'\n'
else
  rm -f "${tlsOverrideFile}"
  extraLines="${extraLines}no-tls"$'\n'
  extraLines="${extraLines}no-dtls"$'\n'
fi

content="$(cat "${templateFile}")"
content="${content//__LISTENING_PORT__/${port}}"
content="${content//__PUBLIC_IP__/${publicIp}}"
content="${content//__LOCAL_IP__/${localIp}}"
content="${content//__TURN_SECRET__/${secretHex}}"
content="${content//__EXTRA_OPTIONS__/${extraLines}}"

if [[ -L "${configFile}" ]]; then
  echo "配置文件路径不安全（不可为符号链接）：${configFile}" >&2
  exit 1
fi

# 配置文件含共享密钥：新建临时文件以 600 写入，交给 root 与容器内 coturn 运行用户 nobody 所在组（65534）只读后再原子替换，其他用户不可读。
tmpConfig="$(umask 077 && mktemp "${scriptDir}/.turnserver.conf.XXXXXX")"
printf '%s\n' "${content}" > "${tmpConfig}"
if ! chown 0:65534 "${tmpConfig}"; then
  echo "无法设置 ${configFile} 的属主，已中止（文件含共享密钥，不放宽为所有用户可读）。" >&2
  exit 1
fi
chmod 640 "${tmpConfig}"
mv -f "${tmpConfig}" "${configFile}"
tmpConfig=""

cd "${scriptDir}"
if docker compose version >/dev/null 2>&1; then
  docker compose up -d --force-recreate
elif command -v docker-compose >/dev/null 2>&1; then
  docker-compose up -d --force-recreate
else
  echo "未检测到 docker compose / docker-compose，请先安装 Docker Compose 后在 ${scriptDir} 执行 docker compose up -d --force-recreate" >&2
  exit 1
fi

connStr="coda-turn://${secretHex}@${publicIp}"
if [[ "${port}" != "3478" ]]; then
  connStr="${connStr}:${port}"
fi
query=""
if [[ -n "${tlsDomain}" ]]; then
  query="tls=${tlsDomain}:${tlsPort}"
fi
if [[ "${noTcp}" == "1" ]]; then
  query="${query:+${query}&}tcp=0"
fi
if [[ -n "${query}" ]]; then
  connStr="${connStr}?${query}"
fi

echo
echo "自建 TURN 服务已启动。请确认云安全组与系统防火墙已放行以下入站端口："
echo "  - UDP ${port}（主通道）"
if [[ "${noTcp}" != "1" ]]; then
  echo "  - TCP ${port}（UDP 受限网络备用）"
fi
echo "  - UDP 49160-49200（媒体中转端口段）"
if [[ -n "${tlsDomain}" ]]; then
  echo "  - TCP ${tlsPort}（TURN over TLS）"
fi
echo
echo "将下面整行连接串粘贴到需要被远控的 Coda 桌面端（设置 -> 设备互联 -> 远程控制 -> 自建服务器）："
echo
echo "  ${connStr}"
echo

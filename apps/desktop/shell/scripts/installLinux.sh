#!/usr/bin/env bash
set -euo pipefail

case "${1:---native}" in
  --native|native) ;;
  *) echo '用法：installLinux.sh [--native]' >&2; exit 1 ;;
esac
if [[ "$(uname -s)" != Linux || "$(uname -m)" != x86_64 ]]; then
  echo '原生桌面安装包需要 Linux x64。' >&2
  exit 1
fi

scriptDir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$scriptDir/../../../.."
export CODA_DESKTOP_ACCOUNT_ORIGIN="${CODA_DESKTOP_ACCOUNT_ORIGIN:-https://auth.codabot.app}"
export CODA_DESKTOP_GATEWAY_ORIGIN="${CODA_DESKTOP_GATEWAY_ORIGIN:-https://gateway.codabot.app}"
export CODA_DESKTOP_WORKBENCH_ORIGIN="${CODA_DESKTOP_WORKBENCH_ORIGIN:-https://web.codabot.app}"

preferFormat=""
if [[ -f /etc/debian_version ]] && { command -v apt-get >/dev/null 2>&1 || command -v apt >/dev/null 2>&1 || command -v dpkg >/dev/null 2>&1; }; then
  preferFormat="deb"
elif command -v dnf >/dev/null 2>&1 || command -v zypper >/dev/null 2>&1; then
  preferFormat="rpm"
elif command -v apt-get >/dev/null 2>&1 || command -v apt >/dev/null 2>&1; then
  preferFormat="deb"
elif command -v rpm >/dev/null 2>&1 && [[ ! -f /etc/debian_version ]]; then
  preferFormat="rpm"
elif command -v dpkg >/dev/null 2>&1; then
  preferFormat="deb"
elif command -v rpm >/dev/null 2>&1; then
  preferFormat="rpm"
fi

# 本机开发机若未装齐跨发行版打包工具（如 Fedora 未装 dpkg-deb，或 Ubuntu 未装 rpmbuild/flatpak），仅构建当前系统安装所需的目标包格式。
if [[ -z "${CODA_LINUX_PACKAGE_FORMATS:-}" && -n "$preferFormat" ]]; then
  if ! command -v dpkg-deb >/dev/null 2>&1 || ! command -v rpmbuild >/dev/null 2>&1 || ! command -v flatpak >/dev/null 2>&1; then
    export CODA_LINUX_PACKAGE_FORMATS="$preferFormat"
  fi
fi

bun run package:desktop
IFS=$'\t' read -r slug version < <(
  bun -e 'import config from "./apps/desktop/shell/scripts/desktopConfig"; console.log(`${config.app.slug}\t${config.app.version}`)'
)
if [[ -z "$slug" || -z "$version" ]]; then
  echo "无法解析桌面产品标识或版本号。" >&2
  exit 1
fi
artifactDir="$PWD/build/desktop/tauri/linuxX64/artifacts"
debFile="${artifactDir}/${slug}-${version}-linux-x64.deb"
rpmFile="${artifactDir}/${slug}-${version}-linux-x64.rpm"

runAsRoot() {
  if [[ "$(id -u)" == 0 ]]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  else
    printf '安装包已生成，请以 root 身份运行：'
    printf '%q ' "$@"
    printf '\n'
    return 0
  fi
}

installCmd=()
targetFile=""
if [[ "$preferFormat" == "deb" ]]; then
  targetFile="$debFile"
  if command -v apt-get >/dev/null 2>&1; then
    installCmd=(apt-get install -y --reinstall --allow-downgrades "$debFile")
  elif command -v apt >/dev/null 2>&1; then
    installCmd=(apt install -y --reinstall --allow-downgrades "$debFile")
  else
    installCmd=(dpkg -i "$debFile")
  fi
elif [[ "$preferFormat" == "rpm" ]]; then
  targetFile="$rpmFile"
  if command -v dnf >/dev/null 2>&1; then
    dnfAction="install"
    if command -v rpm >/dev/null 2>&1; then
      rpmNevra="$(rpm -qp --qf '%{NEVRA}' "$rpmFile" 2>/dev/null || true)"
      if [[ -n "$rpmNevra" ]] && rpm -q "$rpmNevra" >/dev/null 2>&1; then
        dnfAction="reinstall"
      fi
    fi
    if [[ -n "${CODA_LINUX_GPG_KEY_ID:-}" ]]; then
      installCmd=(dnf "$dnfAction" -y --allow-downgrade "$rpmFile")
    else
      installCmd=(dnf "$dnfAction" -y --allow-downgrade --nogpgcheck "$rpmFile")
    fi
  elif command -v zypper >/dev/null 2>&1; then
    if [[ -n "${CODA_LINUX_GPG_KEY_ID:-}" ]]; then
      installCmd=(zypper --non-interactive install --force "$rpmFile")
    else
      installCmd=(zypper --non-interactive install --force --allow-unsigned-rpm "$rpmFile")
    fi
  else
    installCmd=(rpm -Uvh --replacepkgs --oldpackage "$rpmFile")
  fi
fi

if [[ -n "$targetFile" ]]; then
  if [[ ! -s "$targetFile" ]]; then
    echo "缺少安装包：$targetFile" >&2
    exit 1
  fi
  runAsRoot "${installCmd[@]}"
else
  if [[ ! -s "$debFile" && ! -s "$rpmFile" ]]; then
    echo "未在 ${artifactDir} 中找到已生成的安装包。" >&2
    exit 1
  fi
  echo "安装包已生成，位于 ${artifactDir}"
fi

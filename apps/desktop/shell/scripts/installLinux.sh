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
bun run package:desktop
version="$(bun -e 'import config from "./apps/desktop/shell/scripts/desktopConfig"; console.log(config.app.version)')"
debFile="$PWD/build/desktop/tauri/linuxX64/artifacts/coda-${version}-linux-x64.deb"
test -s "$debFile"
if ! command -v apt-get >/dev/null; then
  echo "安装包已生成，DEB、RPM 和 Flatpak 位于 $(dirname "$debFile")"
elif [[ "$(id -u)" == 0 ]]; then
  apt-get install -y "$debFile"
elif command -v sudo >/dev/null; then
  sudo apt-get install -y "$debFile"
else
  echo "安装包已生成，请以 root 身份运行 apt-get install '$debFile'"
fi

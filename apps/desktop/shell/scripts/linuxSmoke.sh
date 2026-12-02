#!/bin/bash
# Linux 发布前启动检查：在干净容器里只靠 deb 的依赖声明安装，再用虚拟显示启动一次。
# 依赖声明漏掉的运行库会在这里暴露，而不是到用户机器上才发现。
# 用法（仓库只读挂载到 /app）：bash /app/apps/desktop/shell/scripts/linuxSmoke.sh <版本号>
set -euo pipefail
version="${1:?用法：linuxSmoke.sh <版本号>}"
product="${CODA_APP_PRODUCT:-bot}"
case "$product" in
  bot|"") slug="coda"; optDir="codaBot"; releasePrefix="/app/build/desktop/releases/linuxX64/$version" ;;
  work) slug="coda-work"; optDir="CodaForWork"; releasePrefix="/app/build/desktop/releases/work/linuxX64/$version" ;;
  harness) slug="coda-harness"; optDir="CodaHarness"; releasePrefix="/app/build/desktop/releases/harness/linuxX64/$version" ;;
  science) slug="coda-science"; optDir="CodaForScience"; releasePrefix="/app/build/desktop/releases/science/linuxX64/$version" ;;
  *) echo "不支持的 CODA_APP_PRODUCT：$product" >&2; exit 1 ;;
esac
deb="$releasePrefix/$slug-$version-linux-x64.deb"
test -f "$deb"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends dbus-daemon xvfb xauth "$deb" > /dev/null
cd /app
runuser -u bun -- dbus-run-session -- xvfb-run -a env CODA_APP_PRODUCT="$product" bun apps/desktop/shell/scripts/smokeLaunch.ts --installed "/opt/$optDir" --version "$version"

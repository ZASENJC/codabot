#!/bin/bash
# Linux 发布前启动检查：在干净容器里只靠 deb 的依赖声明安装，再用虚拟显示启动一次。
# 依赖声明漏掉的运行库会在这里暴露，而不是到用户机器上才发现。
# 用法（仓库只读挂载到 /app）：bash /app/apps/desktop/shell/scripts/linuxSmoke.sh <版本号>
set -euo pipefail
version="${1:?用法：linuxSmoke.sh <版本号>}"
deb="/app/build/desktop/releases/linuxX64/$version/coda-$version-linux-x64.deb"
test -f "$deb"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends dbus-daemon xvfb xauth "$deb" > /dev/null
cd /app
runuser -u bun -- dbus-run-session -- xvfb-run -a bun apps/desktop/shell/scripts/smokeLaunch.ts --installed /opt/codaBot --version "$version"

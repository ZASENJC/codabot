#!/bin/bash
# Linux x64 发布构建：在原生 amd64 的 oven/bun 容器中运行（镜像版本取根 package.json 的 packageManager，仓库挂载到 /app）。
# 自构建链路由 selfBuild.ts 在 Linux 构建机上调用；不能在 Apple Silicon 本机经 Rosetta 模拟构建。
# 用法：bash /app/apps/desktop/shell/scripts/linuxRelease.sh <版本号> [--auto|--initial]
# 产物：/app/build/desktop/releases/linuxX64/<版本号>/
set -euo pipefail
version="${1:?用法：linuxRelease.sh <版本号> [--auto|--initial]}"
mode="${2:---auto}"
export appVersion="$version"
export CODA_DESKTOP_ACCOUNT_ORIGIN="${CODA_DESKTOP_ACCOUNT_ORIGIN:-https://auth.codabot.app}"
export CODA_DESKTOP_GATEWAY_ORIGIN="${CODA_DESKTOP_GATEWAY_ORIGIN:-https://gateway.codabot.app}"
export CODA_DESKTOP_WORKBENCH_ORIGIN="${CODA_DESKTOP_WORKBENCH_ORIGIN:-https://web.codabot.app}"
export CODA_DESKTOP_UPDATE_URL="${CODA_DESKTOP_UPDATE_URL:-https://dl.codabot.app/desktop}"
if [[ "$(uname -m)" != x86_64 ]]; then echo "Linux 发布构建需要原生 x64 机器" >&2; exit 1; fi
export CARGO_HOME=/opt/cargo RUSTUP_HOME=/opt/rustup PATH="/opt/cargo/bin:$PATH"
# 非 root 构建时 selfBuild.ts 把 HOME 设为镜像里没有的 /tmp/home：先建好，缓存卷为空时首次安装 rustup 才写得了 shell 配置
[[ -n "${HOME:-}" ]] && mkdir -p "$HOME"
command -v rustup > /dev/null || curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable -q
cd /app
bun install --frozen-lockfile
bun run release:desktop "$version" "$mode"
if [[ "${CODA_APP_PRODUCT:-bot}" == "bot" ]]; then
  bun apps/desktop/shell/scripts/packCli.ts build --target linuxX64 --appVersion "$version" --outDir "/app/build/desktop/releases/linuxX64/$version"
fi

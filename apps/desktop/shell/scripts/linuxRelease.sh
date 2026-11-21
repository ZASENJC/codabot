#!/bin/bash
# Linux x64 发布构建：在原生 amd64 的 oven/bun 容器中运行（镜像版本取根 package.json 的 packageManager，仓库挂载到 /app）。
# 自构建链路由 selfBuild.ts 在 Linux 构建机 上调用；不能在 Apple Silicon 本机经 Rosetta 模拟构建。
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
apt-get update -qq
apt-get install -y -qq --no-install-recommends dpkg-dev rpm flatpak libayatana-appindicator3-1 zstd ca-certificates curl build-essential pkg-config libssl-dev > /dev/null
if [ "${CODA_DESKTOP_RUNTIME:-electrobun}" = tauri ]; then
  apt-get install -y -qq --no-install-recommends libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev > /dev/null
fi
# musicAudio 的 wasm 构建需要 Rust wasm32 目标与 wasm-bindgen 0.2.105（用官方预编译包，不现编）。
export CARGO_HOME=/opt/cargo RUSTUP_HOME=/opt/rustup PATH="/opt/cargo/bin:$PATH"
command -v rustup > /dev/null || curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable -q
rustup target add wasm32-unknown-unknown
if [ "$(wasm-bindgen --version 2>/dev/null)" != "wasm-bindgen 0.2.105" ]; then
  curl -fsSL -o /tmp/wasmBindgen.tar.gz https://github.com/rustwasm/wasm-bindgen/releases/download/0.2.105/wasm-bindgen-0.2.105-x86_64-unknown-linux-musl.tar.gz
  tar -xzf /tmp/wasmBindgen.tar.gz -C /tmp
  install -m755 /tmp/wasm-bindgen-0.2.105-x86_64-unknown-linux-musl/wasm-bindgen* /opt/cargo/bin/
fi
cd /app
bun install --frozen-lockfile
if [ "${CODA_DESKTOP_RUNTIME:-electrobun}" != tauri ]; then
  bun apps/desktop/shell/node_modules/electrobun/bin/electrobun.cjs prepare
fi
bun run release:desktop "$version" "$mode"

FROM oven/bun:1.4.4

WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl build-essential pkg-config libssl-dev ffmpeg \
    && rm -rf /var/lib/apt/lists/*

ENV CARGO_HOME=/opt/cargo
ENV RUSTUP_HOME=/opt/rustup
ENV PATH="/opt/cargo/bin:${PATH}"
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable \
    && rustup target add wasm32-unknown-unknown \
    && cargo install wasm-bindgen-cli --version 0.2.105 --locked

COPY . .

# ACT: 保留工作区与依赖以兼容运行时动态加载；需要缩减镜像时再拆分构建阶段。
RUN bun install --frozen-lockfile

# 轻量端（Web 工作台）：内置节点与扩展只读提供，页面由 build/webWorkbench 提供。
# ACT: Linux 上 Bun 的 --filter 遇到含大写字母的工作区目录（如 updateServer）会报 ENOENT，这里逐包用 --cwd 构建；Bun 修复后可改回 build:nodes / build:ext。
# 跳过没有 package.json 的目录（已删除插件的残留），否则 bun run 会向上落到根 build 脚本。
RUN bun run build:musicAudio \
    && for d in packages/nodes/*/ packages/ext/*/; do [ -f "$d/package.json" ] || continue; NODE_ENV=production bun run --cwd "$d" build || exit 1; done \
    && bun run build:webWorkbench \
    && bun run build:liteServer \
    && mkdir -p data \
    && chown -R bun:bun data

ENV NODE_ENV=production
ENV CODA_DATA_DIR=/app/data

USER bun
EXPOSE 3000

CMD ["bun", "build/liteServer/index.js"]

FROM oven/bun:1.4.4

WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates ffmpeg \
    && rm -rf /var/lib/apt/lists/*

COPY . .

# ACT: 保留工作区与依赖以兼容运行时动态加载；需要缩减镜像时再拆分构建阶段。
RUN bun install --frozen-lockfile

# 轻量端（线上 Web 仅含 Coda Cloud 与浏览器接力入口，不再构建工作台画布与节点/扩展）。
RUN bun run build:webWorkbench \
    && bun run build:liteServer \
    && mkdir -p data \
    && chown -R bun:bun data

ENV NODE_ENV=production
ENV CODA_DATA_DIR=/app/data

USER bun
EXPOSE 3000

CMD ["bun", "build/liteServer/index.js"]

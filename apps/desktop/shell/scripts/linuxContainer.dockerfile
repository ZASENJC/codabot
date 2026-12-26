# 原生 Linux x64 发布构建环境；自构建（selfBuild.ts）挂载同一提交，在一次性容器内构建。
ARG BUN_VERSION=1.4.4
FROM oven/bun:${BUN_VERSION}
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential binutils ca-certificates curl desktop-file-utils git pkg-config libssl-dev \
      libdbus-1-dev libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
      dpkg-dev rpm gnupg flatpak zstd \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
ENTRYPOINT ["bash", "/app/apps/desktop/shell/scripts/linuxRelease.sh"]

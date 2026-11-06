FROM oven/bun:1.3.14 AS builder

WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl build-essential pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*

ENV CARGO_HOME=/opt/cargo
ENV RUSTUP_HOME=/opt/rustup
ENV PATH="/opt/cargo/bin:${PATH}"
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable \
    && rustup target add wasm32-unknown-unknown \
    && cargo install wasm-bindgen-cli --version 0.2.105 --locked

COPY . .

ARG CODA_DESKTOP_ACCOUNT_ORIGIN=https://auth.codabot.app
ARG CODA_DESKTOP_GATEWAY_ORIGIN=https://gateway.codabot.app
ARG CODA_DESKTOP_WORKBENCH_ORIGIN=https://web.codabot.app
ENV CODA_DESKTOP_ACCOUNT_ORIGIN=${CODA_DESKTOP_ACCOUNT_ORIGIN}
ENV CODA_DESKTOP_GATEWAY_ORIGIN=${CODA_DESKTOP_GATEWAY_ORIGIN}
ENV CODA_DESKTOP_WORKBENCH_ORIGIN=${CODA_DESKTOP_WORKBENCH_ORIGIN}

RUN bun install --frozen-lockfile \
    && bun run build:musicAudio \
    && bun apps/desktop/server/scripts/buildStandalone.ts

FROM oven/bun:1.3.14 AS runtime

ARG WITH_DESKTOP=0

WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
      ca-certificates \
      curl \
      ffmpeg \
      git \
      $(if [ "$WITH_DESKTOP" = "1" ]; then echo "xvfb openbox x11vnc novnc websockify chromium dbus-x11 xdg-utils zenity fonts-noto-cjk"; fi) \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/build/web /app/build/web
COPY --from=builder /app/build/server /app/build/server
COPY --from=builder /app/build/tools /app/build/tools
COPY --from=builder /app/build/nodes /app/build/nodes
COPY --from=builder /app/build/ext /app/build/ext
COPY --from=builder /app/build/modules /app/build/modules
COPY --from=builder /app/build/skills /app/build/skills
COPY --from=builder /app/build/mcp /app/build/mcp
COPY apps/desktop/shell/scripts/linuxContainerEntrypoint.sh /usr/local/bin/codaEntrypoint.sh

RUN chmod +x /usr/local/bin/codaEntrypoint.sh \
    && mkdir -p /app/data/workspaces /root/.coda

ENV NODE_ENV=production
ENV CODA_CONTAINER=1
ENV CODA_REMOTE_SERVE=1
ENV CODA_DESKTOP_GUI=${WITH_DESKTOP}
ENV CODA_DATA_DIR=/app/data
ENV CODA_SERVER_PORT=3000
ENV CODA_MOBILE_LINK_PORT=43123
ENV CODA_NOVNC_PORT=6080
ENV CODA_DESKTOP_ACCOUNT_ORIGIN=https://auth.codabot.app
ENV CODA_DESKTOP_GATEWAY_ORIGIN=https://gateway.codabot.app
ENV CODA_DESKTOP_WORKBENCH_ORIGIN=https://web.codabot.app

EXPOSE 3000 43123 6080

ENTRYPOINT ["/usr/local/bin/codaEntrypoint.sh"]

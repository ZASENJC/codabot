export type TurnTransportKind = "udp" | "tcp" | "tls";

export type TurnProbeOutcome = "ok" | "authFailed" | "unreachable" | "privateRelayIp" | "skipped";

export type TurnTransportProbeResult = {
  transport: TurnTransportKind;
  url: string;
  outcome: TurnProbeOutcome;
  elapsedMs: number | null;
  relayAddress: string | null;
  errorCode: number | null;
  message: string;
};

type TurnProbeInput = {
  udpUrl?: string;
  tcpUrl?: string;
  tlsUrl?: string;
  username: string;
  credential: string;
  timeoutMs?: number;
};

const defaultProbeTimeoutMs = 5_000;

function isPrivateOrReservedIpv4(ip: string): boolean {
  const parts = ip.split(".");
  if (parts.length !== 4) return false;
  const octets = parts.map(part => Number(part));
  if (octets.some(n => !Number.isInteger(n) || n < 0 || n > 255)) return false;
  const [a, b] = octets as [number, number, number, number];
  if (a === 0 || a === 10 || a === 127) return true;
  if (a === 100 && b >= 64 && b <= 127) return true;
  if (a === 169 && b === 254) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 168) return true;
  return false;
}

function isPrivateOrReservedIp(ip: string): boolean {
  const normalized = ip.trim().replace(/^\[|\]$/g, "").toLowerCase();
  if (!normalized) return false;
  if (normalized.includes(".")) {
    return isPrivateOrReservedIpv4(normalized);
  }
  return (
    normalized === "::1" ||
    normalized === "::" ||
    normalized.startsWith("fe80:") ||
    normalized.startsWith("fc") ||
    normalized.startsWith("fd")
  );
}

function extractRelayCandidateAddress(candidateStr: string): string | null {
  const tokens = candidateStr.trim().split(/\s+/);
  // candidate:<foundation> <component> <protocol> <priority> <address> <port> typ <type> ...
  if (tokens.length < 8) return null;
  const typIndex = tokens.indexOf("typ");
  if (typIndex === -1 || tokens[typIndex + 1] !== "relay") return null;
  return tokens[4] || null;
}

export async function probeTurnUrl(
  transport: TurnTransportKind,
  url: string,
  username: string,
  credential: string,
  timeoutMs = defaultProbeTimeoutMs,
): Promise<TurnTransportProbeResult> {
  const startedAt = performance.now();
  let pc: RTCPeerConnection;
  try {
    pc = new RTCPeerConnection({
      iceServers: [{ urls: [url], username, credential }],
      iceTransportPolicy: "relay",
    });
  } catch (cause) {
    return {
      transport,
      url,
      outcome: "unreachable",
      elapsedMs: null,
      relayAddress: null,
      errorCode: null,
      message: cause instanceof Error ? cause.message : "浏览器无法创建 TURN 探测连接",
    };
  }

  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastErrorCode: number | null = null;

  try {
    return await new Promise<TurnTransportProbeResult>(resolve => {
      let settled = false;
      const finish = (result: TurnTransportProbeResult) => {
        if (settled) return;
        settled = true;
        if (timer !== undefined) {
          clearTimeout(timer);
          timer = undefined;
        }
        resolve(result);
      };

      timer = setTimeout(() => {
        if (lastErrorCode === 401 || lastErrorCode === 438) {
          finish({
            transport,
            url,
            outcome: "authFailed",
            elapsedMs: null,
            relayAddress: null,
            errorCode: lastErrorCode,
            message: "密钥不对（401）：请检查连接串，或确认服务器是否重新生成过密钥",
          });
        } else {
          finish({
            transport,
            url,
            outcome: "unreachable",
            elapsedMs: null,
            relayAddress: null,
            errorCode: lastErrorCode,
            message:
              lastErrorCode === 701
                ? "连不上服务器（701）：请检查安全组与系统防火墙入站端口"
                : "连接 TURN 服务器超时：请检查安全组、防火墙及服务运行状态",
          });
        }
      }, timeoutMs);

      pc.onicecandidate = event => {
        if (!event.candidate) {
          if (lastErrorCode === 401 || lastErrorCode === 438) {
            finish({
              transport,
              url,
              outcome: "authFailed",
              elapsedMs: null,
              relayAddress: null,
              errorCode: lastErrorCode,
              message: "密钥不对（401）：请检查连接串，或确认服务器是否重新生成过密钥",
            });
          } else {
            finish({
              transport,
              url,
              outcome: "unreachable",
              elapsedMs: null,
              relayAddress: null,
              errorCode: lastErrorCode,
              message:
                lastErrorCode === 701
                  ? "连不上服务器（701）：请检查安全组与系统防火墙入站端口"
                  : "未拿到可用中转候选：请检查安全组与 49160–49200 端口段",
            });
          }
          return;
        }
        const raw = event.candidate.candidate || "";
        const relayAddr = extractRelayCandidateAddress(raw);
        if (!relayAddr) return;

        const elapsedMs = Math.max(1, Math.round(performance.now() - startedAt));
        if (isPrivateOrReservedIp(relayAddr)) {
          finish({
            transport,
            url,
            outcome: "privateRelayIp",
            elapsedMs,
            relayAddress: relayAddr,
            errorCode: null,
            message: `服务器返回内网中转地址（${relayAddr}），请检查 coturn 配置 external-ip=<公网IP>/<内网IP>`,
          });
          return;
        }

        finish({
          transport,
          url,
          outcome: "ok",
          elapsedMs,
          relayAddress: relayAddr,
          errorCode: null,
          message: `可用（中转地址 ${relayAddr}，耗时 ${elapsedMs} ms）`,
        });
      };

      pc.onicecandidateerror = (event: Event) => {
        const errEv = event as RTCPeerConnectionIceErrorEvent;
        if (typeof errEv.errorCode === "number" && errEv.errorCode > 0) {
          lastErrorCode = errEv.errorCode;
          if (errEv.errorCode === 401 || errEv.errorCode === 438) {
            finish({
              transport,
              url,
              outcome: "authFailed",
              elapsedMs: null,
              relayAddress: null,
              errorCode: errEv.errorCode,
              message: "密钥不对（401）：请检查连接串，或确认服务器是否重新生成过密钥",
            });
          }
        }
      };

      pc.createDataChannel("turnProbe", { ordered: true });
      void pc
        .createOffer()
        .then(offer => pc.setLocalDescription(offer))
        .catch(() => {
          finish({
            transport,
            url,
            outcome: "unreachable",
            elapsedMs: null,
            relayAddress: null,
            errorCode: lastErrorCode,
            message: "发起 TURN 探测 Offer 失败",
          });
        });
    });
  } finally {
    if (timer !== undefined) clearTimeout(timer);
    try {
      pc.close();
    } catch {
      // 忽略探测连接关闭异常
    }
  }
}

export async function probeAllTurnTransports(input: TurnProbeInput): Promise<TurnTransportProbeResult[]> {
  const entries: Array<{ transport: TurnTransportKind; url?: string }> = [
    { transport: "udp", url: input.udpUrl },
    { transport: "tcp", url: input.tcpUrl },
    { transport: "tls", url: input.tlsUrl },
  ];
  const results: TurnTransportProbeResult[] = [];
  for (const item of entries) {
    if (!item.url) continue;
    results.push(await probeTurnUrl(item.transport, item.url, input.username, input.credential, input.timeoutMs));
  }
  return results;
}

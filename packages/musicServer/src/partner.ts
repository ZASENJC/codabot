import type { IdentitySession } from "@coda/identity/types";
import type { MusicIdentity } from "./identity";

type Options = { method?: string; body?: unknown | Uint8Array; contentType?: string; requestId?: string; signal?: AbortSignal };

const fail = (message: string, status = 503, code?: string) =>
  Object.assign(new Error(message), { status, ...(code ? { code } : {}) });

// 音乐伙伴接口（原 /api/sso/music/*）在 Rust 新后端不迁移，统一对外报告未配置并拒绝发起连接。
export function createMusicPartner(_identity: MusicIdentity) {
  return {
    configured: (_session: Pick<IdentitySession, "profile">) => false,
    async status(_session: IdentitySession): Promise<{ configured: boolean; connected: boolean; expiresAt?: number }> {
      return { configured: false, connected: false };
    },
    async start(_session: IdentitySession): Promise<{ authorizationUrl: string }> {
      throw fail("音乐伙伴连接暂未开放", 503);
    },
    async disconnect(_session: IdentitySession): Promise<void> {},
    async disconnectBySessionId(_id: string): Promise<void> {},
    async invalidateSession(_id: string): Promise<void> {},
    async publicRequest(_session: IdentitySession, _path: string, _options: Options = {}): Promise<Response> {
      throw fail("音乐伙伴服务暂未开放", 503);
    },
    async request(_session: IdentitySession, _path: string, _options: Options = {}): Promise<Response> {
      throw fail("音乐伙伴服务暂未开放", 503);
    },
  };
}

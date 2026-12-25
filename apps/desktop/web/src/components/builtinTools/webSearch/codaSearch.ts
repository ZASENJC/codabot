import { clientApi } from "@coda/contracts/clientApi";
import type { CodaSearchStatus } from "@coda/contracts/webSearch";
import axios from "axios";

const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

/** 当前所选的搜索服务，以及账号能否使用 Coda 搜索。 */
export async function loadCodaSearch(): Promise<{ provider: string; coda: CodaSearchStatus }> {
  const { data } = await axios.get<{ data: { provider: string; coda?: CodaSearchStatus } }>(
    clientApi.desktopWebSearch.path, { params: { coda: 1 }, headers, timeout: 20_000 },
  );
  return { provider: data.data.provider, coda: data.data.coda ?? { state: "unknown" } };
}

export async function switchToCodaSearch(): Promise<void> {
  await axios.post(clientApi.desktopWebSearchSave.path, { provider: "coda" }, { headers, timeout: 20_000 });
}

export function codaSearchHint(status: CodaSearchStatus): string {
  switch (status.state) {
    case "available": return status.price ? `每次搜索 ${status.price} 积分，搜索失败或没有结果不扣。` : "按次扣积分，搜索失败或没有结果不扣。";
    case "signedOut": return "登录 Coda 账号后可用，请先到「设置 → 账号」登录。";
    case "siteAccount": return "合作站点账号暂不支持 Coda 搜索。";
    case "notConfigured": return "Coda 搜索暂未开放。";
    default: return "暂时查不到价格，请检查网络后重试。";
  }
}

/** 当前账号能否使用 Coda 搜索；`price` 为每次所需积分。 */
export type CodaSearchStatus = {
  state: "available" | "signedOut" | "siteAccount" | "notConfigured" | "unknown";
  price?: string;
};

// 搜索失败且当前服务不是 Coda 时，工具错误里带这句提示。与 crates/codaRuntime/src/builtinTools/webSearch.rs 的 codaOffer 保持一致。
const codaSearchOffer = "可改用 Coda 搜索（按次扣积分）";

/** 对话里最近一次联网搜索是否失败并可改用 Coda 搜索；之后又搜索成功的不再提示。 */
export function offersCodaSearch(tool: { name: string; status: string; result?: unknown }): boolean {
  return tool.name === "web_search" && tool.status === "error" && typeof tool.result === "string" && tool.result.includes(codaSearchOffer);
}

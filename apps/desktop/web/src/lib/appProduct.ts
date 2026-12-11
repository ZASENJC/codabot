import type { ProductId } from "@coda/contracts/productModules";
import { moduleWindowId } from "@/lib/platform";

function resolveAppProduct(): ProductId {
  const raw = import.meta.env.VITE_CODA_PRODUCT;
  if (raw === "work" || raw === "harness" || raw === "science") return raw;
  // 模块独立窗口（docs/moduleSplitDesign.md MS-D8）在运行时按该模块的独立 App 形态运行：只挂这一个模块，没有导航轨与 Coda 页。
  if (moduleWindowId) return moduleWindowId;
  return "bot";
}

export const appProduct: ProductId = resolveAppProduct();
export const isStandaloneApp = appProduct !== "bot";
export const appProductName =
  appProduct === "work" ? "Coda for Work"
  : appProduct === "harness" ? "Coda Harness"
  : appProduct === "science" ? "Coda for Science"
  : appProduct === "news" ? "Coda News"
  : "Coda Bot";

import type { ProductId } from "@coda/contracts/productModules";

function resolveAppProduct(): ProductId {
  const raw = import.meta.env.VITE_CODA_PRODUCT;
  if (raw === "work" || raw === "harness" || raw === "science") return raw;
  return "bot";
}

export const appProduct: ProductId = resolveAppProduct();
export const isStandaloneApp = appProduct !== "bot";
export const appProductName =
  appProduct === "work" ? "Coda for Work"
  : appProduct === "harness" ? "Coda Harness"
  : appProduct === "science" ? "Coda for Science"
  : "Coda Bot";

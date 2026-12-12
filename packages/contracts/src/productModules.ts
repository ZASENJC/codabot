import { harnessHostVersion, newsHostVersion, scienceHostVersion, workbenchHostVersion } from "./desktop";

export const productIds = ["bot", "work", "harness", "science", "news"] as const;
export type ProductId = typeof productIds[number];

export const productModuleOrder = ["work", "harness", "science", "news"] as const;
export type ProductModuleId = typeof productModuleOrder[number];

export type PrimaryEntryId = "bot" | ProductModuleId;
export type ProductPlatform = "desktop";
export type ProductModuleBundleKind = "workbench" | "harness" | "science" | "news";
export type ProductModuleSettingsKey = "workbench" | "harness" | "science" | "news";

export type ProductModuleMeta = {
  id: ProductModuleId;
  entryLabel: "Work" | "Harness" | "Science" | "News";
  displayName: "Coda for Work" | "Coda Harness" | "Coda for Science" | "Coda News";
  bundleKind: ProductModuleBundleKind;
  settingsKey: ProductModuleSettingsKey;
  hostVersion: number;
  removable: true;
  platforms: readonly ProductPlatform[];
  relayClients: readonly "ios"[];
  webBundled: boolean;
};

// 产品系列模块注册表：固定一级入口模块顺序（Coda → Work → Harness → Science → News），供宿主前后端读取。
// Work 已发布的 @coda/workbench、kind: "workbench" 与 settings.workbench 保留不改。
export const productModules: Record<ProductModuleId, ProductModuleMeta> = {
  work: {
    id: "work",
    entryLabel: "Work",
    displayName: "Coda for Work",
    bundleKind: "workbench",
    settingsKey: "workbench",
    hostVersion: workbenchHostVersion,
    removable: true,
    platforms: ["desktop"] as const,
    relayClients: ["ios"],
    webBundled: false,
  },
  harness: {
    id: "harness",
    entryLabel: "Harness",
    displayName: "Coda Harness",
    bundleKind: "harness",
    settingsKey: "harness",
    hostVersion: harnessHostVersion,
    removable: true,
    platforms: ["desktop"] as const,
    relayClients: ["ios"],
    webBundled: false,
  },
  science: {
    id: "science",
    entryLabel: "Science",
    displayName: "Coda for Science",
    bundleKind: "science",
    settingsKey: "science",
    hostVersion: scienceHostVersion,
    removable: true,
    platforms: ["desktop"] as const,
    relayClients: ["ios"],
    webBundled: false,
  },
  news: {
    id: "news",
    entryLabel: "News",
    displayName: "Coda News",
    bundleKind: "news",
    settingsKey: "news",
    hostVersion: newsHostVersion,
    removable: true,
    platforms: ["desktop"] as const,
    relayClients: ["ios"],
    webBundled: false,
  },
};

export const productModuleList: readonly ProductModuleMeta[] = productModuleOrder.map(id => productModules[id]);

export function isProductModuleId(value: unknown): value is ProductModuleId {
  return typeof value === "string" && (productModuleOrder as readonly string[]).includes(value);
}

export function isPrimaryEntryId(value: unknown): value is PrimaryEntryId {
  return value === "bot" || isProductModuleId(value);
}

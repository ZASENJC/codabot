import { parseCustomModelKey, splitModelId } from "./customModel";

// 模型目录怎么分组、怎么命名、旧编号怎么对回条目：各模块、各内核和节点共用这一份，iOS 的 `modelCatalog.swift` 与它一致。

/** 条目里与分组、命名有关的字段。多数目录用 `modelId` 作编号，Science 与 News 的选项用 `id`。 */
export type CatalogEntry = {
  label: string;
  modelId?: string;
  id?: string;
  providerLabel?: string;
  customProviderId?: string;
  /** 站点和账号仅用于展示与筛选，调用时仍以完整 modelId 核对授权。 */
  sourceId?: string;
  sourceTenant?: string;
  sourceLabel?: string;
  sourceAccount?: string;
  sourceModelLabel?: string;
  category?: string;
  categoryOrder?: number;
  group?: string;
  vendor?: string;
  isPrimary?: boolean;
  upstreamModelId?: string;
};
type EntryKey = Pick<CatalogEntry, "modelId" | "id" | "customProviderId" | "group" | "isPrimary" | "upstreamModelId">;

const entryId = (entry: EntryKey) => entry.modelId ?? entry.id ?? "";
const customProviderOf = (entry: EntryKey) => entry.customProviderId || parseCustomModelKey(entryId(entry))?.providerId;
/** 不带供应商前缀和分组后缀的模型 ID。 */
const upstreamOf = (entry: EntryKey) => entry.upstreamModelId || splitModelId(entryId(entry)).modelId;

const linkedPrefix = "linked:";
/** 关联站点账号的模型，由那个账号付费。 */
export const isLinkedModel = (modelId: string) => modelId.trim().startsWith(linkedPrefix);
/** 没有人指定时能自动选用的模型。关联账号的只在主人亲自选过时用，默认值、预设和替补都不挑它们。 */
export const autoModels = <T extends EntryKey>(models: readonly T[]) => models.filter(item => !isLinkedModel(entryId(item)));
/** 编号里的关联部分，同一个关联账号的模型都相同；不是关联账号的返回空。 */
export const linkedAccountOf = (modelId: string) => /^linked:[^:]+:\d+:/.exec(modelId.trim())?.[0] ?? "";
/** 现在选的模型不支持某项操作、要另挑一个时的候选：选的是关联账号的，就只在那个账号里挑，其余同 `autoModels`。 */
export function peerModels<T extends EntryKey>(modelId: string, models: readonly T[]): T[] {
  const account = linkedAccountOf(modelId);
  return account ? models.filter(item => entryId(item).startsWith(account)) : autoModels(models);
}
/** 关联账号的分组名里带着站点与账号，旁边已经写了它们时只留分组。 */
export function groupCaption(group: string, model?: Omit<CatalogEntry, "label">) {
  if (!model?.sourceId) return group;
  const prefix = [model.sourceLabel, model.sourceAccount, ""].join(" · ");
  return group.startsWith(prefix) ? group.slice(prefix.length) : group;
}

export const offlineModelHint = "模型已下线，请重选";
export const offlineModelTag = "已下线";

/** 分组名：Coda 账号用网关给的分类名，合作站点的分组键就是它的正式名称，自定义供应商用供应商名。 */
export function modelGroupTitle(entry: Omit<CatalogEntry, "label">): string {
  return [entry.category, entry.providerLabel, entry.group, entry.vendor].map(item => item?.trim()).find(Boolean) ?? "站点模型";
}

export type ModelGroup<T> = { id: string; label: string; models: T[] };

/** 按分组归类：先按网关给的顺序，其余按首次出现。自定义供应商和账号分组重名时各列一组，前者注明「自定义」。 */
export function groupModels<T extends CatalogEntry>(models: readonly T[]): ModelGroup<T>[] {
  const groups = new Map<string, ModelGroup<T> & { custom: boolean; order: number }>();
  for (const model of models) {
    const label = modelGroupTitle(model);
    const provider = customProviderOf(model);
    const id = provider ? `custom:${provider}:${label}` : model.sourceId ? `${linkedPrefix}${model.sourceId}:${label}` : label;
    const order = Number.isFinite(model.categoryOrder) ? model.categoryOrder! : Infinity;
    const group = groups.get(id);
    if (group) {
      group.order = Math.min(group.order, order);
      group.models.push(model);
    } else {
      groups.set(id, { id, label, custom: Boolean(provider), order, models: [model] });
    }
  }
  const accountLabels = new Set([...groups.values()].filter(group => !group.custom).map(group => group.label));
  return [...groups.values()]
    .sort((left, right) => (left.order === right.order ? 0 : left.order - right.order))
    .map(({ id, label, custom, models: items }) => ({ id, label: custom && accountLabels.has(label) ? `${label}（自定义）` : label, models: items }));
}

export type ModelName = {
  name: string;
  /** 别的分组里有同名模型时，写所在的分组。 */
  group: string;
  /** 同一分组里还有同名模型时，写模型 ID。 */
  id: string;
  /** 写成一行：`名称 · 分组 · 模型 ID`，后两项只在需要区分时出现。 */
  text: string;
};
const nameOf = (name: string, group = "", id = ""): ModelName => ({ name, group, id, text: [name, group, id].filter(Boolean).join(" · ") });

/** 离开分组标题单独显示模型时用（选中后、消息旁、小票里）。`model` 为空表示它不在目录里，名称由编号推出。 */
export function createModelNamer<T extends CatalogEntry>(models: readonly T[]) {
  const countLabels = (items: readonly T[]) => {
    const counts = new Map<string, number>();
    for (const { label } of items) counts.set(label, (counts.get(label) ?? 0) + 1);
    return counts;
  };
  const total = countLabels(models);
  const names = new Map<string, ModelName>();
  for (const group of groupModels(models)) {
    const here = countLabels(group.models);
    for (const model of group.models) {
      const count = here.get(model.label)!;
      names.set(entryId(model), nameOf(model.label, total.get(model.label)! > count ? group.label : "", count > 1 ? upstreamOf(model) : ""));
    }
  }
  return (requested: string): ModelName & { model?: T } => {
    const model = resolveModelChoice(requested, models);
    if (model) return { ...names.get(entryId(model))!, model };
    if (isLinkedModel(requested)) return nameOf("关联账号或模型不可用");
    const { modelId, group } = splitModelId(requested.trim());
    if (parseCustomModelKey(requested.trim())) return nameOf(modelId);
    // 这个分组不再提供它，但别的分组还在：名称照目录写。
    const sibling = models.find(item => !customProviderOf(item) && !isLinkedModel(entryId(item)) && upstreamOf(item) === modelId);
    return nameOf(sibling?.label ?? modelId, group && groupTitleOf(group, models));
  };
}

/** 编号里的分组键怎么写：Coda 账号的键是内部编号，目录里有这个分组就用它的标题，没有才写键。 */
export function groupTitleOf(group: string, models: readonly Omit<CatalogEntry, "label">[]): string {
  const peer = models.find(item => !customProviderOf(item) && !isLinkedModel(entryId(item)) && item.group?.trim() === group);
  return peer ? modelGroupTitle(peer) : group;
}

/**
 * 已保存的编号对回目录条目，只在内存里解析，不改写用户文件：
 * 1) 原样命中；
 * 2) 旧版 `<模型>@<UUID>` 归到同模型的主条目；
 * 3) `<模型>@<分组>` 所在的分组成了主分组（主条目改用模型 ID，不再另列这一条），归到那条主条目。
 * 都对不上返回 undefined，由界面提示「模型已下线，请重选」。
 */
export function resolveModelChoice<T extends EntryKey>(requested: string, list: readonly T[]): T | undefined {
  const wanted = requested.trim();
  if (!wanted) return undefined;
  const exact = list.find(item => entryId(item) === wanted);
  if (exact || isLinkedModel(wanted) || parseCustomModelKey(wanted)) return exact;
  const { modelId, group } = splitModelId(wanted);
  if (modelId === wanted) return undefined;
  const same = list.filter(item => !customProviderOf(item) && !isLinkedModel(entryId(item)) && (item.upstreamModelId === modelId || entryId(item) === modelId));
  if (group) return same.find(item => item.isPrimary && item.group?.trim() === group);
  return same.find(item => item.isPrimary) ?? same.find(item => entryId(item) === modelId);
}

/**
 * 已保存的模型是不是下线了。列表里没有账号模型（没登录），或条目都不带分组（站点暂时没给），就分不清，不算下线。
 * 列表还没读到时由调用方先排除。
 */
export function isModelOffline(requested: string, models: readonly EntryKey[]): boolean {
  const wanted = requested.trim();
  if (!wanted || resolveModelChoice(wanted, models)) return false;
  if (isLinkedModel(wanted) || parseCustomModelKey(wanted)) return true;
  const online = models.filter(item => !customProviderOf(item));
  return splitModelId(wanted).group ? online.some(item => item.group?.trim()) : online.length > 0;
}

export type ModelRatio = { current: string; original: string; aria: string };

// 打折时按 6 位有效数字显示（折扣最细 0.01%，两个倍率必能区分，正值不会显示成 0），不用科学计数法。
const discountRatioFormat = new Intl.NumberFormat("en-US", { maximumSignificantDigits: 6, useGrouping: false });

/** 模型所在分组的倍率。打折时另给折扣前的倍率，界面上划线写在前面。 */
export function modelRatio(pricing?: { groupRatio?: number; originalGroupRatio?: number }): ModelRatio | undefined {
  const ratio = pricing?.groupRatio;
  if (typeof ratio !== "number" || !Number.isFinite(ratio) || ratio <= 0) return undefined;
  const before = pricing?.originalGroupRatio;
  const discounted = typeof before === "number" && Number.isFinite(before) && before > ratio;
  const format = (value: number) => `${discounted ? discountRatioFormat.format(value) : Number(value.toFixed(2))}x`;
  const current = format(ratio);
  const original = discounted ? format(before) : "";
  return { current, original, aria: original ? `分组倍率 ${current}，原倍率 ${original}` : `分组倍率 ${current}` };
}

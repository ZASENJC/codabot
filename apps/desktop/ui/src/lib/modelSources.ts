import { computed, ref, watch, type Ref } from "vue";
import type { CatalogEntry } from "@coda/contracts/modelCatalog";

export type SourceOption = { id: string; name: string; unavailable?: boolean };

// 来源展示只拆分服务器附加的关联短码，不用展示名或短码查找账号。
export function accountParts(value: string) {
  const suffix = / · ([a-f0-9]{6,32})$/.exec(value);
  return suffix ? { name: value.slice(0, suffix.index), code: suffix[1] } : { name: value, code: "" };
}

/** 只有紧凑位置缩写超长短码，账号菜单和辅助功能名称保留原文。 */
export function compactCode(value: string) {
  return value.length <= 8 ? value : value.slice(0, 2) + "…" + value.slice(-5);
}

/** 收起菜单时把短码留在可见的末端，名称与分组可在它之前省略。 */
export function selectedCaption(text: string, model?: CatalogEntry) {
  if (!model?.sourceAccount) return { text, code: "" };
  const { name, code } = accountParts(model.sourceAccount);
  const at = text.lastIndexOf(model.sourceAccount);
  if (!code || at < 0) return { text, code: "" };
  return { text: text.slice(0, at) + name + text.slice(at + model.sourceAccount.length), code: compactCode(code) };
}

function siteOf(item: CatalogEntry) {
  if (item.customProviderId) return "custom";
  return item.sourceId ? "site:" + (item.sourceTenant || item.sourceLabel || item.sourceId) : "coda";
}

/** 只收窄当前打开的菜单。切换筛选不写入会话，点选条目时仍使用完整的关联编号。 */
export function useModelSources<T extends CatalogEntry>(list: Readonly<Ref<readonly T[]>>, open: Readonly<Ref<boolean>>) {
  const site = ref("");
  const account = ref("");
  const sites = computed(() => {
    const options = new Map<string, string>();
    if (!site.value && !list.value.some(item => !!item.sourceId)) return [];
    for (const item of list.value) {
      const id = siteOf(item);
      options.set(id, id === "custom" ? "自定义供应商" : id === "coda" ? "Coda 官方" : item.sourceLabel || "合作站点");
    }
    const choices: SourceOption[] = Array.from(options, ([id, name]) => ({ id, name }));
    if (site.value && !options.has(site.value)) choices.unshift({ id: site.value, name: "原来源暂不可用", unavailable: true });
    return choices;
  });
  const accounts = computed(() => {
    const options = new Map<string, string>();
    if (!site.value) return [];
    for (const item of list.value) {
      if (siteOf(item) === site.value && item.sourceId) {
        options.set(item.sourceId, item.sourceAccount || item.sourceId.slice(0, 6));
      }
    }
    const choices: SourceOption[] = Array.from(options, ([id, name]) => ({ id, name }));
    if (account.value && !options.has(account.value)) {
      choices.unshift({ id: account.value, name: "原账号暂不可用", unavailable: true });
    }
    return choices;
  });
  const filtered = computed(() => !site.value ? list.value :
    list.value.filter(item => siteOf(item) === site.value && (!account.value || item.sourceId === account.value)));
  // 后台刷新不能放宽正在使用的筛选，防止回车选到同名的另一付费账号。
  watch(open, visible => {
    if (!visible) {
      site.value = "";
      account.value = "";
    }
  });
  return { site, account, sites, accounts, filtered };
}

import { clientApi } from "@coda/contracts/clientApi";
import axios from "axios";
import { normalizeLocale } from "@coda/i18n";
import { computed, nextTick, ref, watch } from "vue";
import { invalidateNodeModels, type NodeModelPricing } from "@coda/nodes-scaffold/nodeAi";
import { canvasShortcutFields, defaultCanvasShortcuts, getShortcutBindings, isShortcutAllowed, normalizeShortcut, type CanvasShortcuts } from "@coda/contracts/canvasShortcuts";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { normalizeNodeMenu, type StoredNodeMenuItem } from "@coda/contracts/nodeMenu";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { toast } from "@/components/ui/toast";
import { accountCacheRevision, currentAccountScopeKey, peekDesktopAccount, selectedSite } from "@/lib/cloudClient";
import { hostCapabilities, isWeb } from "@/lib/host";
import { mobileConnection } from "@/lib/mobile";
import { sessionUser } from "@/lib/webSession";
import { useWorkspaceStore } from "@/stores/workspace";
import { isCloudRelay, isLinux, isMacGlassWindow, isMobile, readMacSystemDark } from "@/lib/platform";

export const settings = ref<Record<string, unknown>>({});
// ACT: 页面在 loadSettings 完成后才挂载，加载标记仅保留在设置初始化与自动保存内部。
let settingsReady = false;
let saveQueue = Promise.resolve();
let applyingSettings = false;

export const settingsStorage = {
  getItem(key: string) {
    const stores = settings.value.stores as Record<string, unknown> | undefined;
    if (stores && Object.hasOwn(stores, key)) return JSON.stringify(stores[key]);
    // ACT: 只迁移当前来源可读取的旧缓存，保留原值；不同端口的 localStorage 不能互读。
    const value = localStorage.getItem(key);
    if (value !== null) settingsStorage.setItem(key, value);
    return value;
  },
  setItem(key: string, value: string) {
    settings.value.stores = { ...(settings.value.stores as Record<string, unknown> | undefined), [key]: JSON.parse(value) };
  },
};

export type UiFontPreset = "default" | "system" | "serif" | "kai" | "mono" | "custom";

const uiFontFallback = '-apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI Variable Text", "Segoe UI", system-ui, "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei UI", "Noto Sans CJK SC", sans-serif';

export const uiFontPresets: readonly {
  value: UiFontPreset;
  label: string;
  sample: string;
  stack: string;
}[] = [
  {
    value: "default",
    label: "默认",
    sample: "Aa 永",
    stack: `"Google Sans Flex", "Google Sans", "MiSans", ${uiFontFallback}`,
  },
  {
    value: "system",
    label: "系统无衬线",
    sample: "Aa 永",
    stack: uiFontFallback,
  },
  {
    value: "serif",
    label: "衬线体",
    sample: "Aa 永",
    stack: '"New York", "Iowan Old Style", Georgia, "Songti SC", "STSong", "Noto Serif CJK SC", "Source Han Serif SC", "SimSun", serif',
  },
  {
    value: "kai",
    label: "楷体",
    sample: "Aa 永",
    stack: isLinux
      ? '"Kaiti SC", "STKaiti", "LXGW WenKai", "KaiTi", "AR PL UKai CN", "FZKai-Z03", "FangSong", "Noto Serif CJK SC", Georgia, serif'
      : '"Kaiti SC", "STKaiti", "LXGW WenKai", "KaiTi", "FangSong", Georgia, serif',
  },
  {
    value: "mono",
    label: "等宽字体",
    sample: "Aa 永",
    stack: isLinux
      ? 'ui-monospace, "SF Mono", "JetBrains Mono", "Cascadia Mono", Menlo, Consolas, "DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono", "PingFang SC", "Microsoft YaHei UI", "Noto Sans Mono CJK SC", "Noto Sans CJK SC", monospace'
      : 'ui-monospace, "SF Mono", "JetBrains Mono", "Cascadia Mono", Menlo, Consolas, "PingFang SC", "Microsoft YaHei UI", monospace',
  },
  {
    value: "custom",
    label: "自定义",
    sample: "Aa 永",
    stack: "",
  },
];

const uiFontPresetSet = new Set<string>(uiFontPresets.map(item => item.value));

export function resolveUiFontStack(preset: UiFontPreset, customFontFamily = ""): string | null {
  if (preset === "default") return null;
  if (preset === "custom") {
    const names = customFontFamily
      .split(/[,，]/)
      .map(part => part.replace(/["'`;{}()\\\r\n\t]/g, "").trim().slice(0, 64))
      .filter(Boolean)
      .slice(0, 5);
    if (!names.length) return null;
    return `${names.map(name => `"${name}"`).join(", ")}, ${uiFontFallback}`;
  }
  return uiFontPresets.find(item => item.value === preset)?.stack ?? null;
}

// 字体大小（百分比）的范围与步长：「设置 → 界面」滑块与 Ctrl/⌘ + = / - / 0 快捷键共用。
export const fontScaleRange = { min: 85, max: 125, step: 5 } as const;

export const defaultUiSettings = {
  theme: "dark",
  language: "system",
  fontFamily: "default" as UiFontPreset,
  customFontFamily: "",
  fontScale: 100,
  mobileScale: 100,
  musicPulse: true,
};
export const uiSettings = computed(() => {
  const raw = settings.value.ui;
  const ui = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
  const rawFont = typeof ui.fontFamily === "string" && uiFontPresetSet.has(ui.fontFamily)
    ? ui.fontFamily as UiFontPreset
    : defaultUiSettings.fontFamily;
  return {
    language: normalizeLocale(ui.language) ?? "system" as const,
    theme: ui.theme === "light" || ui.theme === "dark" || ui.theme === "system" ? ui.theme : isMobile ? "light" : defaultUiSettings.theme,
    fontFamily: rawFont,
    customFontFamily: typeof ui.customFontFamily === "string" ? ui.customFontFamily.slice(0, 200) : defaultUiSettings.customFontFamily,
    fontScale: typeof ui.fontScale === "number" && Number.isFinite(ui.fontScale) ? Math.min(fontScaleRange.max, Math.max(fontScaleRange.min, ui.fontScale)) : defaultUiSettings.fontScale,
    mobileScale: typeof ui.mobileScale === "number" && Number.isFinite(ui.mobileScale) ? Math.min(100, Math.max(50, ui.mobileScale)) : defaultUiSettings.mobileScale,
    // 默认开启，只有主人手动关闭（false）时不律动。
    musicPulse: ui.musicPulse !== false,
  };
});

export function updateUiSettings(patch: Partial<typeof defaultUiSettings>) {
  const current = settings.value.ui;
  settings.value = { ...settings.value, ui: { ...(current && typeof current === "object" && !Array.isArray(current) ? current : {}), ...patch } };
}

/** 字体大小放大、缩小一档或复位，返回调整后的百分比；已到上下限时不改设置。 */
export function stepFontScale(direction: "in" | "out" | "reset") {
  const current = uiSettings.value.fontScale;
  const { min, max, step } = fontScaleRange;
  const next = direction === "reset" ? defaultUiSettings.fontScale : Math.min(max, Math.max(min, current + (direction === "in" ? step : -step)));
  if (next !== current) updateUiSettings({ fontScale: next });
  return next;
}

const systemTheme = typeof window === "undefined" ? undefined : window.matchMedia("(prefers-color-scheme: dark)");
const systemDark = ref(isMacGlassWindow ? (readMacSystemDark() ?? systemTheme?.matches ?? false) : (systemTheme?.matches ?? false));
if (isMacGlassWindow) {
  // Tauri macOS 上 NSWindow.setAppearance 会影响 WKWebView 的 prefers-color-scheme，改以原生宿主上报的真实系统外观为准。
  window.addEventListener("coda:mac-system-theme", event => {
    systemDark.value = Boolean((event as CustomEvent<{ dark?: boolean }>).detail?.dark);
  });
} else {
  systemTheme?.addEventListener("change", event => { systemDark.value = event.matches; });
}
export const darkTheme = computed(() => uiSettings.value.theme === "system" ? systemDark.value : uiSettings.value.theme === "dark");

// 主题切换采用模糊 + 渐显过渡，样式见 App.vue。
export function changeTheme(theme: string, _point?: { x: number; y: number }) {
  const prevDark = darkTheme.value;
  const nextDark = theme === "system" ? systemDark.value : theme === "dark";
  if (prevDark === nextDark || !document.startViewTransition || window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
    updateUiSettings({ theme });
    return;
  }
  const root = document.documentElement;
  root.classList.add("themeTransitioning");
  const transition = document.startViewTransition(async () => {
    updateUiSettings({ theme });
    await nextTick();
  });
  const finished = isLinux ? transition.finished.catch(() => {}) : transition.finished;
  void finished.finally(() => {
    root.classList.remove("themeTransitioning");
  });
}

export const generalSettings = computed(() => {
  const raw = settings.value.general;
  const general = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
  const shortcuts = general.canvasShortcuts && typeof general.canvasShortcuts === "object" && !Array.isArray(general.canvasShortcuts)
    ? general.canvasShortcuts as Record<string, unknown> : {};
  const savedBindings = new Map(canvasShortcutFields.flatMap(field => {
    const value = shortcuts[field.id];
    const binding = typeof value === "string" ? normalizeShortcut(value) : undefined;
    return binding !== undefined && isShortcutAllowed(field, binding) ? [[field.id, binding] as const] : [];
  }));
  const rawCanvasVisible = general.workCanvasVisible !== false;
  const rawCollabVisible = general.workCollabVisible !== false;
  // 至少保留画布或协作空间中的一项显示；若异常配置把两项都置为 false，自动兜底保留画布显示。
  const workCanvasVisible = rawCanvasVisible || !rawCollabVisible;
  const workCollabVisible = rawCollabVisible;
  return {
    workCanvasVisible,
    workCollabVisible,
    nodeMenu: normalizeNodeMenu(general.nodeMenu),
    canvasEdgeAnimationEnabled: general.canvasEdgeAnimationEnabled !== false,
    canvasEdgeColorMode: general.canvasEdgeColorMode === "none" || general.canvasEdgeColorMode === "custom" ? general.canvasEdgeColorMode : "theme",
    canvasEdgeColor: typeof general.canvasEdgeColor === "string" && /^#[\da-f]{6}$/i.test(general.canvasEdgeColor) ? general.canvasEdgeColor : "#2F8ADC",
    canvasShortcuts: Object.fromEntries(canvasShortcutFields.map(field => {
      if (savedBindings.has(field.id)) return [field.id, savedBindings.get(field.id)];
      const binding = defaultCanvasShortcuts[field.id];
      const conflicts = canvasShortcutFields.some(other => other.gesture === field.gesture
        && getShortcutBindings(savedBindings.get(other.id) ?? "").some(value => getShortcutBindings(binding).includes(value)));
      return [field.id, conflicts ? "" : binding];
    })) as CanvasShortcuts,
  };
});

export function updateGeneralSettings(patch: Omit<Partial<typeof generalSettings.value>, "nodeMenu"> & { nodeMenu?: StoredNodeMenuItem[] }) {
  const current = settings.value.general;
  settings.value = { ...settings.value, general: { ...(current && typeof current === "object" && !Array.isArray(current) ? current : {}), ...patch } };
}

export type NotificationDeliveryMode = "unfocused" | "always" | "off";
export type NotificationSoundStyle = "off" | "glass" | "marimba" | "rhodes" | "system";

const notificationDeliveryModeSet = new Set<string>(["unfocused", "always", "off"]);
const notificationSoundStyleSet = new Set<string>(["off", "glass", "marimba", "rhodes", "system"]);

export const defaultNotificationSettings = {
  doneMode: "unfocused" as NotificationDeliveryMode,
  approvalEnabled: true,
  askEnabled: true,
  soundStyle: "glass" as NotificationSoundStyle,
};

export const notificationSettings = computed(() => {
  const raw = settings.value.notifications;
  const item = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
  const legacySystemOff = item.systemEnabled === false;
  const doneMode = typeof item.doneMode === "string" && notificationDeliveryModeSet.has(item.doneMode)
    ? item.doneMode as NotificationDeliveryMode
    : (legacySystemOff ? "off" : defaultNotificationSettings.doneMode);
  const approvalEnabled = typeof item.approvalEnabled === "boolean"
    ? item.approvalEnabled
    : !legacySystemOff;
  const askEnabled = typeof item.askEnabled === "boolean"
    ? item.askEnabled
    : !legacySystemOff;
  const rawStyle = item.soundEnabled === false && item.soundStyle !== "off"
    ? "off"
    : (typeof item.soundStyle === "string" && notificationSoundStyleSet.has(item.soundStyle)
      ? item.soundStyle as NotificationSoundStyle
      : defaultNotificationSettings.soundStyle);
  return {
    doneMode,
    approvalEnabled,
    askEnabled,
    soundStyle: rawStyle,
  };
});

export function updateNotificationSettings(patch: Partial<typeof defaultNotificationSettings>) {
  const current = notificationSettings.value;
  settings.value = {
    ...settings.value,
    notifications: {
      ...current,
      ...patch,
    },
  };
}

export const privacySettings = computed(() => {
  const raw = settings.value.privacy;
  const privacy = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
  return {
    dataCollectionEnabled: privacy.dataCollectionEnabled !== false,
    anonymousId: typeof privacy.anonymousId === "string" ? privacy.anonymousId : "",
  };
});

export type ModelPricing = NodeModelPricing;

export type ResolvedAiModel = {
  providerLabel: string; customProviderId?: string; modelId: string; label: string;
  protocol?: "openai-completions" | "openai-responses" | "anthropic-messages" | "google-generative-ai";
  streaming?: boolean; toolCalls?: boolean;
  contextWindow?: number; maxOutputTokens?: number; reasoningLevels: ThinkingLevel[];
  category?: string; categoryOrder?: number; group?: string; groups?: string[]; vendor?: string;
  isPrimary?: boolean; upstreamModelId?: string;
  pricing?: ModelPricing;
};

const legacyUuidSuffixPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** 解析旧版 `<modelId>@<UUID>` 计费分组条目 ID，命中时返回基础模型 ID；离线自定义模型不匹配。 */
export function parseLegacyUuidModelId(entryId: string): string | undefined {
  const trimmed = entryId.trim();
  if (!trimmed || parseCustomModelKey(trimmed)) return undefined;
  const at = trimmed.lastIndexOf("@");
  if (at <= 0 || at === trimmed.length - 1) return undefined;
  const base = trimmed.slice(0, at);
  const suffix = trimmed.slice(at + 1);
  return legacyUuidSuffixPattern.test(suffix) ? base : undefined;
}

/**
 * 内存态解析已保存的模型条目 ID：
 * 1) 精确命中直接返回；
 * 2) 若为旧版 `<modelId>@<UUID>`，回退到新列表中对应基础模型的主条目（`isPrimary` 或裸模型 ID），不改写磁盘文件；
 * 3) 仍未命中返回 `undefined`（由调用方提示「模型已下线，请重选」）。
 */
export function resolveModelChoice<T extends { modelId: string; isPrimary?: boolean; upstreamModelId?: string }>(
  requested: string,
  list: readonly T[],
): T | undefined {
  const trimmed = requested.trim();
  if (!trimmed || !list.length) return undefined;
  const exact = list.find(item => item.modelId === trimmed);
  if (exact) return exact;
  const base = parseLegacyUuidModelId(trimmed);
  if (!base) return undefined;
  return list.find(item =>
    !parseCustomModelKey(item.modelId)
    && item.isPrimary === true
    && (item.upstreamModelId === base || item.modelId === base),
  ) ?? list.find(item => !parseCustomModelKey(item.modelId) && item.modelId === base);
}
const availableModels = ref<ResolvedAiModel[]>([]);
export const magpieDefaultModel = ref("");
let lastMagpieGeneration = "";
export const modelChoices = computed(() => availableModels.value.map(model => ({
  ...model,
  value: model.modelId,
})));
export const aiModelGroups = computed(() => {
  const groups = new Map<string, { id: string; label: string; order: number; firstIndex: number; models: (ResolvedAiModel & { id: string })[] }>();
  availableModels.value.forEach((model, index) => {
    const label = model.category?.trim() || model.providerLabel?.trim() || model.group?.trim() || model.vendor?.trim() || "站点模型";
    const order = typeof model.categoryOrder === "number" && Number.isFinite(model.categoryOrder) ? model.categoryOrder : Infinity;
    let bucket = groups.get(label);
    if (!bucket) {
      bucket = { id: label, label, order, firstIndex: index, models: [] };
      groups.set(label, bucket);
    } else if (order < bucket.order) {
      bucket.order = order;
    }
    bucket.models.push({ ...model, id: model.modelId });
  });
  return [...groups.values()]
    .sort((left, right) => left.order - right.order || left.firstIndex - right.firstIndex)
    .map(({ id, label, models }) => ({ id, label, models }));
});

function applyAiModels(models: ResolvedAiModel[]) {
  availableModels.value = models;
}

let aiModelGeneration = 0;
let aiModelsInflight: Promise<void> | undefined;
const aiModelsStaleMs = 15000;
let aiModelsRequestedAt = 0;
let aiModelCatalogScope = "";
let confirmedModelAccount: { scopeKey: string; signedIn: boolean; userId: string; tenant: string } | undefined;

function isSameScopeHydrationUpgrade(previousScope: string, nextScope: string): boolean {
  const [prevConn = "", prevIdentity = "", prevSite = ""] = previousScope.split("|");
  const [nextConn = "", nextIdentity = "", nextSite = ""] = nextScope.split("|");
  return prevConn === nextConn
    && prevSite === nextSite
    && prevIdentity.startsWith("rev:")
    && !nextIdentity.startsWith("rev:")
    && nextIdentity !== "signedOut";
}

function isCustomCatalogModel(model: ResolvedAiModel): boolean {
  return Boolean(model.customProviderId || parseCustomModelKey(model.modelId));
}

function canRetainCustomModels(): boolean {
  if (isWeb || isCloudRelay) return false;
  const conn = mobileConnection.value;
  if (conn.mode === "remote") {
    return conn.kind !== "relay" && conn.allowCustomModels !== false;
  }
  return true;
}

export type MagpieProbePayload = {
  connected?: boolean;
  generation?: string;
  defaultModel?: string | null;
  models?: ResolvedAiModel[];
};

function isMagpieCatalogModel(model: Pick<ResolvedAiModel, "modelId" | "customProviderId">): boolean {
  return model.customProviderId === "magpie" || parseCustomModelKey(model.modelId)?.providerId === "magpie";
}

function applyMagpieHeaders(headers: Record<string, unknown>) {
  if (!canRetainCustomModels()) {
    magpieDefaultModel.value = "";
    lastMagpieGeneration = "";
    return;
  }
  const def = headers["x-coda-magpie-default-model"];
  const gen = headers["x-coda-magpie-generation"];
  magpieDefaultModel.value = typeof def === "string" ? def.trim() : "";
  if (typeof gen === "string") lastMagpieGeneration = gen;
}

// 独立于远端账号网关就地同步本地 Magpie 默认模型与目录子集：断开或切换 Magpie 时，哪怕账号网关 5xx/403/超时也能立即清除或更新。
export function applyMagpieProbeState(probe: MagpieProbePayload) {
  if (!canRetainCustomModels()) {
    magpieDefaultModel.value = "";
    lastMagpieGeneration = "";
    const withoutCustom = availableModels.value.filter(model => !isCustomCatalogModel(model));
    if (withoutCustom.length !== availableModels.value.length) {
      applyAiModels(withoutCustom);
    }
    return;
  }
  magpieDefaultModel.value = typeof probe.defaultModel === "string" ? probe.defaultModel.trim() : "";
  if (typeof probe.generation === "string") {
    lastMagpieGeneration = probe.generation;
  }
  const nextMagpieModels = Array.isArray(probe.models)
    ? probe.models.filter(model => isMagpieCatalogModel(model))
    : [];
  const retainedNonMagpie = availableModels.value.filter(model => !isMagpieCatalogModel(model));
  applyAiModels([...retainedNonMagpie, ...nextMagpieModels]);
}

async function fetchLocalMagpieProbe(): Promise<MagpieProbePayload | null> {
  if (!hostCapabilities.desktopAccount || isWeb || !canRetainCustomModels()) return null;
  try {
    const response = await axios.get<{ code: number; data: MagpieProbePayload }>(clientApi.aiModels.path, {
      params: { magpieOnly: "1" },
      headers: { "Cache-Control": "no-cache", "x-coda-desktop": "1", "x-coda-workspace": "1" },
    });
    if (response.data?.code === 200 && response.data.data) {
      return response.data.data;
    }
  } catch {}
  return null;
}

function clearGatewayModelsFromCache() {
  aiModelGeneration += 1;
  aiModelCatalogScope = "";
  const customOnly = canRetainCustomModels() ? availableModels.value.filter(isCustomCatalogModel) : [];
  if (customOnly.length !== availableModels.value.length) {
    availableModels.value = customOnly;
  }
}

export function effectiveCloudSite() {
  const workspace = useWorkspaceStore();
  // 桌面来源工程不绑定账号，跟随当前登录租户；线上来源工程固定为清单绑定的租户。
  if (!workspace.editing || workspace.isDesktopProject) return selectedSite();
  return workspace.manifest?.siteId ?? workspace.project?.siteId ?? selectedSite();
}

export async function refreshAiModels() {
  if (isWeb) return;
  const generation = ++aiModelGeneration;
  aiModelsRequestedAt = Date.now();
  invalidateNodeModels("language");
  invalidateNodeModels("media");
  const workspace = useWorkspaceStore();
  const boundSiteId = workspace.editing && !workspace.isDesktopProject
    ? (workspace.manifest?.siteId ?? workspace.project?.siteId ?? undefined)
    : undefined;
  const requestSiteId = hostCapabilities.desktopAccount && !hostCapabilities.remoteConnection && boundSiteId
    ? boundSiteId
    : undefined;
  const computeCatalogScope = () => {
    const knownAccount = peekDesktopAccount();
    const identityPart = knownAccount
      ? knownAccount.signedIn
        ? `${knownAccount.tenant ?? ""}:${knownAccount.user?.id ?? ""}`
        : "signedOut"
      : `rev:${accountCacheRevision()}`;
    return `${currentAccountScopeKey()}|${identityPart}|${requestSiteId ?? selectedSite()}`;
  };
  const scope = computeCatalogScope();
  if (aiModelCatalogScope && aiModelCatalogScope !== scope) {
    if (isSameScopeHydrationUpgrade(aiModelCatalogScope, scope)) {
      aiModelCatalogScope = scope;
    } else {
      aiModelCatalogScope = "";
      const retained = canRetainCustomModels() ? availableModels.value.filter(isCustomCatalogModel) : [];
      if (retained.length !== availableModels.value.length) {
        availableModels.value = retained;
      }
    }
  }
  const task = (async () => {
    try {
      const response = await axios.get<{ code: number; data: ResolvedAiModel[] }>(clientApi.aiModels.path, {
        params: requestSiteId ? { siteId: requestSiteId } : undefined,
        headers: { "Cache-Control": "no-cache", "x-coda-desktop": "1", "x-coda-workspace": "1" },
      });
      const { data } = response;
      if (data.code !== 200 || !Array.isArray(data.data)) throw new Error("读取站点模型失败");
      if (generation !== aiModelGeneration) return;
      applyMagpieHeaders(response.headers as Record<string, unknown>);
      const latestScope = computeCatalogScope();
      if (aiModelCatalogScope && isSameScopeHydrationUpgrade(aiModelCatalogScope, latestScope)) {
        aiModelCatalogScope = latestScope;
      }
      if (response.headers["x-coda-gateway-models"] === "unavailable") {
        const incomingGateway = data.data.filter(model => !isCustomCatalogModel(model));
        const incomingCustom = canRetainCustomModels() ? data.data.filter(isCustomCatalogModel) : [];
        if (incomingGateway.length > 0) {
          aiModelCatalogScope = latestScope;
          applyAiModels([...incomingGateway, ...incomingCustom]);
          return;
        }
        const preservedGateway = aiModelCatalogScope === latestScope
          ? availableModels.value.filter(model => !isCustomCatalogModel(model))
          : [];
        applyAiModels([...preservedGateway, ...incomingCustom]);
        return;
      }
      aiModelCatalogScope = latestScope;
      applyAiModels(data.data);
    } catch (error) {
      if (generation === aiModelGeneration) {
        if (axios.isAxiosError(error)) {
          const status = error.response?.status;
          if (status === 401 || status === 403) {
            aiModelCatalogScope = "";
            const retained = canRetainCustomModels() ? availableModels.value.filter(isCustomCatalogModel) : [];
            applyAiModels(retained);
          }
        }
        // 远端网关失败（5xx/403/超时）时，仍独立同步本机 Magpie 状态，防止残留已断开的 Magpie 模型与默认项。
        const probe = await fetchLocalMagpieProbe();
        if (probe && generation === aiModelGeneration) {
          applyMagpieProbeState(probe);
        }
      }
      throw error;
    }
  })();
  aiModelsInflight = task;
  try {
    await task;
  } finally {
    if (aiModelsInflight === task) aiModelsInflight = undefined;
  }
}
// 打开模型选择、窗口回到前台时按间隔重拉目录：SSO 后台换绑分组渠道或上下架模型后无需重启即可生效。
// 打开模型选择时列表为空立即重试；回到前台不论列表是否为空都按间隔节流，避免未登录时每次切回都请求。
export function ensureAiModelsLoaded() {
  if (isWeb || aiModelsInflight) return;
  if (availableModels.value.length && Date.now() - aiModelsRequestedAt < aiModelsStaleMs) return;
  void refreshAiModels().catch(() => {});
}
export async function probeMagpieBridgeChange() {
  if (!hostCapabilities.desktopAccount || isWeb || isCloudRelay || aiModelsInflight) return;
  const probe = await fetchLocalMagpieProbe();
  if (!probe) return;
  const nextGen = probe.generation ?? "";
  const prevGen = lastMagpieGeneration;
  // 先独立应用本地 Magpie 目录与默认模型变更，即使后续完整刷新因账号网关故障失败也不残留失效项。
  if (nextGen !== prevGen) {
    applyMagpieProbeState(probe);
    await refreshAiModels().catch(() => {});
  }
}
function refreshAiModelsOnResume() {
  if (isWeb || aiModelsInflight || !aiModelsRequestedAt) return;
  if (Date.now() - aiModelsRequestedAt < aiModelsStaleMs) {
    void probeMagpieBridgeChange();
    return;
  }
  void refreshAiModels().catch(() => {});
}
if (typeof window !== "undefined" && !isWeb) {
  window.addEventListener("focus", () => {
    refreshAiModelsOnResume();
    refreshKernelChoices();
  });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState !== "visible") return;
    refreshAiModelsOnResume();
    refreshKernelChoices();
  });
  window.addEventListener("coda:cloud-site-changed", () => {
    clearGatewayModelsFromCache();
    void refreshAiModels().catch(() => {});
  });
  window.addEventListener("coda:account-authenticated", () => {
    confirmedModelAccount = undefined;
    clearGatewayModelsFromCache();
    void refreshAiModels().catch(() => {});
  });
  window.addEventListener("coda:account-scope-changed", () => {
    confirmedModelAccount = undefined;
    clearGatewayModelsFromCache();
    void refreshAiModels().catch(() => {});
  });
  window.addEventListener("coda:account-replaced", () => {
    const scopeKey = currentAccountScopeKey();
    const latest = peekDesktopAccount();
    const next = latest?.signedIn
      ? { scopeKey, signedIn: true, userId: latest.user?.id ?? "", tenant: latest.tenant ?? "" }
      : undefined;
    const prev = confirmedModelAccount?.scopeKey === scopeKey ? confirmedModelAccount : undefined;
    confirmedModelAccount = next;
    if (!prev) {
      if (next) {
        const workspace = useWorkspaceStore();
        const boundSiteId = workspace.editing && !workspace.isDesktopProject
          ? (workspace.manifest?.siteId ?? workspace.project?.siteId ?? undefined)
          : undefined;
        const requestSiteId = hostCapabilities.desktopAccount && !hostCapabilities.remoteConnection && boundSiteId
          ? boundSiteId
          : undefined;
        const upgradedScope = `${scopeKey}|${next.tenant}:${next.userId}|${requestSiteId ?? selectedSite()}`;
        if (aiModelCatalogScope && isSameScopeHydrationUpgrade(aiModelCatalogScope, upgradedScope)) {
          aiModelCatalogScope = upgradedScope;
        }
      }
      if (!aiModelsInflight && !availableModels.value.some(model => !isCustomCatalogModel(model))) {
        void refreshAiModels().catch(() => {});
      }
      return;
    }
    if (prev.signedIn && next && prev.userId === next.userId && prev.tenant === next.tenant) {
      return;
    }
    if (prev.signedIn) {
      clearGatewayModelsFromCache();
    }
    void refreshAiModels().catch(() => {});
  });
  window.addEventListener("coda:account-invalidated", () => {
    confirmedModelAccount = { scopeKey: currentAccountScopeKey(), signedIn: false, userId: "", tenant: "" };
    clearGatewayModelsFromCache();
  });
}

// 线上 Web 未登录时设置（模式选择、主题等）只存在本浏览器，登录后改用账号下的设置。
const guestSettingsKey = "coda.guestSettings";
const isGuest = () => isWeb && !sessionUser();
function readGuestSettings(): Record<string, unknown> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(guestSettingsKey) ?? "{}");
    const record = value && typeof value === "object" && !Array.isArray(value) ? { ...(value as Record<string, unknown>) } : {};
    delete record.tide;
    return record;
  } catch { return {}; }
}

export async function loadSettings() {
  if (settingsReady) return;
  if (isGuest()) {
    settings.value = readGuestSettings();
    await nextTick();
    settingsReady = true;
    return;
  }
  const { data } = await axios.get(clientApi.settingsGet.path, { headers: { "Cache-Control": "no-cache", "x-coda-workspace": "1" } });
  if (settingsReady) return;
  if (data.code !== 200 || !data.data || typeof data.data !== "object" || Array.isArray(data.data)) {
    throw new Error("读取设置失败");
  }
  settings.value = data.data;
  // 等初始化引发的监听执行完，再允许自动保存。
  await nextTick();
  settingsReady = true;
}

export function patchLocalSettings(patch: Record<string, unknown>) {
  const prev = applyingSettings;
  applyingSettings = true;
  try {
    settings.value = { ...settings.value, ...patch };
  } finally {
    applyingSettings = prev;
  }
}

export function saveSettings(update?: (current: Record<string, unknown>) => Record<string, unknown> | undefined) {
  // ACT: 队列内读取最新配置再计算变更，确认成功后发布；仅协调当前页面的保存。
  const saving = saveQueue.then(async () => {
    const patch = update?.(settings.value);
    if (update && !patch) return false;
    if (isGuest()) {
      const next = { ...settings.value, ...patch };
      try { localStorage.setItem(guestSettingsKey, JSON.stringify(next)); }
      catch { throw new Error("当前浏览器禁止本地存储，设置无法保存"); }
      if (patch) {
        applyingSettings = true;
        try { settings.value = next; }
        finally { applyingSettings = false; }
      }
      return true;
    }
    const requestedNodeMenu = JSON.stringify(((patch?.general ?? settings.value.general) as { nodeMenu?: unknown } | undefined)?.nodeMenu);
    // 内核选择按会话单独写入（kernelPicker、已批准的手机），整份保存不带它，宿主保留磁盘上的选择。
    const body: Record<string, unknown> = { ...settings.value, ...patch };
    delete body.botLocalKernels;
    const { data } = await axios.put<{ code: number; data: { nodeMenu?: StoredNodeMenuItem[] | null } | null }>(
      clientApi.settingsSave.path, { settings: body }, { headers: { "x-coda-workspace": "1" } },
    );
    if (data.code !== 200) throw new Error("保存设置失败");
    if (patch) {
      applyingSettings = true;
      try { settings.value = { ...settings.value, ...patch }; }
      finally { applyingSettings = false; }
    }
    if (data.data && Object.hasOwn(data.data, "nodeMenu")
      && requestedNodeMenu === JSON.stringify((settings.value.general as { nodeMenu?: unknown } | undefined)?.nodeMenu)
      && requestedNodeMenu !== JSON.stringify(data.data.nodeMenu ?? undefined)) {
      applyingSettings = true;
      try {
        const general = { ...(settings.value.general as Record<string, unknown> | undefined) };
        if (data.data.nodeMenu?.length) general.nodeMenu = data.data.nodeMenu;
        else delete general.nodeMenu;
        settings.value = { ...settings.value, general };
      } finally { applyingSettings = false; }
    }
    // 模块独立窗口与主窗口各有一份设置：保存成功后通知其他窗口重新拉取（lib/moduleWindows.ts 转发）。
    window.dispatchEvent(new Event("coda:settings-saved"));
    return true;
  });
  saveQueue = saving.then(() => {}, () => {});
  return saving;
}

// 已批准的手机可按会话写回内核。回到前台时只刷新这张表，不打断正在编辑的其他设置。
let kernelsCheckedAt = 0;
function refreshKernelChoices() {
  if (!settingsReady || isGuest() || Date.now() - kernelsCheckedAt < 5000) return;
  kernelsCheckedAt = Date.now();
  const refreshing = saveQueue.then(async () => {
    const { data } = await axios.get(clientApi.settingsGet.path, { headers: { "Cache-Control": "no-cache", "x-coda-workspace": "1" } });
    if (data?.code !== 200 || !data.data || typeof data.data !== "object") return;
    const next = data.data.botLocalKernels ?? {};
    if (typeof next !== "object" || Array.isArray(next)) return;
    if (JSON.stringify(next) !== JSON.stringify(settings.value.botLocalKernels ?? {})) patchLocalSettings({ botLocalKernels: next });
  });
  saveQueue = refreshing.then(() => {}, () => {});
}

// 别的窗口保存了设置：排在本页保存队列之后重新读取，整份替换且不触发自动保存。
export function reloadSettings() {
  const reloading = saveQueue.then(async () => {
    if (!settingsReady || isGuest()) return;
    const { data } = await axios.get(clientApi.settingsGet.path, { headers: { "Cache-Control": "no-cache", "x-coda-workspace": "1" } });
    if (data.code !== 200 || !data.data || typeof data.data !== "object" || Array.isArray(data.data)) return;
    applyingSettings = true;
    try { settings.value = data.data; }
    finally { applyingSettings = false; }
  });
  saveQueue = reloading.then(() => {}, () => {});
  return reloading;
}

watch(settings, () => {
  if (!settingsReady || applyingSettings) return;
  void saveSettings().catch(() => { toast.error("设置保存失败，请稍后重试"); });
}, { deep: true, flush: "sync" });

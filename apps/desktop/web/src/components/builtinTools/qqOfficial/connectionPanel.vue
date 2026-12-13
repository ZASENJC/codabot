<template>
  <section class="qqOfficialPanel" :aria-busy="busy">
    <form class="qqOfficialForm" @submit.prevent>
      <formField label="连接方式">
        <segmentedRadio
          :modelValue="draft.authMode"
          :options="authModeOptions"
          :disabled="disabled || busy"
          block
          aria-label="连接方式"
          @update:modelValue="setField('authMode', $event)" />
      </formField>
      <template v-if="draft.authMode === 'qr'">
        <div class="actions">
          <actionButton variant="ink" size="medium" compactTouch :disabled="disabled || busy" @click="perform('startQr', { config: draft })">开始扫码授权</actionButton>
          <actionButton variant="secondary" size="medium" compactTouch :disabled="disabled || busy" @click="perform('refreshQr')">刷新二维码</actionButton>
          <actionButton v-if="draft.appId || status?.boundCredentials?.appId" variant="secondary" size="medium" compactTouch :disabled="disabled || busy" @click="perform('connect', { config: draft })">重连已授权机器人</actionButton>
          <actionButton variant="secondary" size="medium" compactTouch :disabled="disabled || busy" @click="perform('status')">测试状态</actionButton>
          <actionButton variant="danger" size="medium" compactTouch :disabled="disabled || busy" @click="perform('disconnect')">断开</actionButton>
        </div>
        <img v-if="status?.qrDataUrl" class="qrImage" :src="status.qrDataUrl" alt="QQ 官方机器人扫码授权二维码" />
        <p v-if="draft.appId || status?.boundCredentials?.appId" class="boundHint">
          当前已绑定机器人 AppID：{{ draft.appId || status?.boundCredentials?.appId }}
        </p>
      </template>
      <template v-else>
        <formField label="AppID（机器人 ID）">
          <textInput :modelValue="draft.appId" dir="ltr" :disabled="disabled || busy" placeholder="请输入 QQ 开放平台机器人的 AppID" @update:modelValue="setField('appId', $event)" />
        </formField>
        <formField label="AppSecret（机器人密钥）">
          <textInput
            :modelValue="draft.appSecret"
            type="password"
            showPassword
            dir="ltr"
            :disabled="disabled || busy"
            :placeholder="appSecretPlaceholder"
            @update:modelValue="setField('appSecret', $event)" />
        </formField>
        <div class="actions">
          <actionButton variant="ink" size="medium" compactTouch :disabled="disabled || busy" @click="perform('connect', { config: draft })">保存并连接</actionButton>
          <actionButton variant="secondary" size="medium" compactTouch :disabled="disabled || busy" @click="perform('status')">测试状态</actionButton>
          <actionButton variant="danger" size="medium" compactTouch :disabled="disabled || busy" @click="perform('disconnect')">断开</actionButton>
        </div>
      </template>
      <p class="connectionStatus" role="status" aria-live="polite">{{ statusText }}</p>
      <inlineAlert v-if="displayError" :title="displayError" type="error" showIcon />

      <div class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">沙箱测试环境</span>
          <span class="settingRowDesc" dir="ltr">sandbox.api.sgroup.qq.com</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch :modelValue="draft.sandbox" :disabled="disabled || busy" aria-label="沙箱测试环境" @update:modelValue="setField('sandbox', $event)" />
        </div>
      </div>

      <formField label="主人 OpenID（扫码授权后自动填入，或手动填写）">
        <textInput :modelValue="draft.ownerOpenid" dir="ltr" :disabled="disabled || busy" placeholder="可选，用于识别主人身份" @update:modelValue="setField('ownerOpenid', $event)" />
      </formField>

      <formField label="接收 QQ 消息的 Coda">
        <selectBox
          class="modelSelect"
          :modelValue="draft.inboundCoda"
          fitInputWidth
          :loading="codasLoading"
          :disabled="disabled || busy"
          placeholder="主 Coda"
          noDataText="暂无可选 Coda"
          ariaLabel="接收 QQ 消息的 Coda"
          @update:modelValue="setField('inboundCoda', typeof $event === 'string' ? $event : '')">
          <selectOption :label="mainCodaLabel" value="" />
          <selectOption
            v-if="missingInboundCoda"
            :label="`${draft.inboundCoda}（已不存在，现由主 Coda 接收）`"
            :value="draft.inboundCoda" />
          <selectOption
            v-for="item in inboundCodaOptions"
            :key="item.storeId"
            :label="item.name"
            :value="item.storeId" />
        </selectBox>
        <p class="modelHint">QQ 里收到的消息只交给这个 Coda；所有 Coda 都能主动用 QQ 发消息。</p>
      </formField>

      <formField label="在 QQ 内使用的模型">
        <selectBox
          class="modelSelect"
          :modelValue="draft.modelId"
          fitInputWidth
          filterable
          :loading="modelsLoading"
          :disabled="disabled || busy"
          placeholder="跟随接收 Coda 的会话模型"
          noDataText="暂无可用模型"
          noMatchText="无匹配模型"
          ariaLabel="在 QQ 内使用的模型"
          @update:modelValue="setModelId($event)">
          <selectOption label="跟随接收 Coda 的会话模型" value="" />
          <selectOption
            v-if="missingConfiguredModel"
            :label="`${draft.modelId}（当前不可用，将自动回退跟随接收 Coda 的会话模型）`"
            :value="draft.modelId" />
          <selectGroup v-for="group in modelGroups" :key="group.label" :label="group.label">
            <selectOption
              v-for="item in group.models"
              :key="item.modelId"
              :label="formatModelOptionLabel(item)"
              :value="item.modelId" />
          </selectGroup>
        </selectBox>
        <p v-if="modelsHint" class="modelHint">{{ modelsHint }}</p>
      </formField>

      <div class="probabilityGrid">
        <formField label="被 @ 回复概率（%）">
          <numberInput :modelValue="draft.autoReplyProbability" :min="0" :max="100" :step="5" :precision="0" :disabled="disabled || busy" aria-label="被 @ 回复概率" @update:modelValue="setProbability('autoReplyProbability', $event)" />
          <p class="modelHint">群 / 子频道被 @ 时触发，单聊与私信沿用。</p>
        </formField>
        <formField label="主动回复概率（%）">
          <numberInput :modelValue="draft.proactiveReplyProbability" :min="0" :max="100" :step="5" :precision="0" :disabled="disabled || busy" aria-label="主动回复概率" @update:modelValue="setProbability('proactiveReplyProbability', $event)" />
          <p class="modelHint">白名单群 / 子频道未 @ 时触发。</p>
        </formField>
      </div>

      <formField label="主动回复群聊白名单（仅白名单群 / 子频道对未 @ 消息主动接话）">
        <div class="whitelistInputRow">
          <textInput
            v-model="whitelistInput"
            dir="ltr"
            :disabled="disabled || busy"
            placeholder="输入 group_openid 或 channel_id 后按回车添加"
            aria-label="添加主动回复白名单群聊"
            @keydown.enter.prevent="addWhitelistInput" />
          <actionButton variant="secondary" size="medium" compactTouch :disabled="disabled || busy || !whitelistInput.trim()" @click="addWhitelistInput">添加</actionButton>
        </div>
        <div v-if="draft.proactiveGroupWhitelist.length" class="whitelistChips" role="list" aria-label="主动回复白名单">
          <span v-for="entry in draft.proactiveGroupWhitelist" :key="entry" class="whitelistChip" role="listitem">
            <span class="chipText" dir="ltr">{{ entry }}</span>
            <button type="button" class="chipRemove" :disabled="disabled || busy" :aria-label="`移除 ${entry}`" @click="removeWhitelistEntry(entry)">
              <icon-x :size="12" aria-hidden="true" />
            </button>
          </span>
        </div>
      </formField>

      <div class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">出站敏感信息脱敏</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch :modelValue="draft.redactSecrets" :disabled="disabled || busy" aria-label="出站敏感信息脱敏" @update:modelValue="setField('redactSecrets', $event)" />
        </div>
      </div>

      <div class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">只读潜水模式</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch :modelValue="draft.readOnly" :disabled="disabled || busy" aria-label="只读潜水模式" @update:modelValue="setField('readOnly', $event)" />
        </div>
      </div>

      <formField
        v-for="(rule, index) in draft.stickerReplyRules"
        :key="index"
        :label="`自动回表情 ${index + 1}（指定群里的指定成员发言时回一张表情图）`">
        <div class="stickerRule">
          <toggleSwitch :modelValue="rule.enabled" :disabled="disabled || busy" :aria-label="`启用自动回表情 ${index + 1}`" @update:modelValue="setStickerRule(index, 'enabled', $event === true)" />
          <textInput :modelValue="rule.groupId" dir="ltr" :disabled="disabled || busy" placeholder="群 group_openid" @update:modelValue="setStickerRule(index, 'groupId', String($event ?? ''))" />
          <textInput :modelValue="rule.senderId" dir="ltr" :disabled="disabled || busy" placeholder="发送者 member_openid" @update:modelValue="setStickerRule(index, 'senderId', String($event ?? ''))" />
          <textInput class="stickerPathInput" :modelValue="rule.imagePath" dir="ltr" :disabled="disabled || busy" placeholder="表情图路径（相对接收 Coda 的工作区）" @update:modelValue="setStickerRule(index, 'imagePath', String($event ?? ''))" />
          <numberInput :modelValue="rule.cooldownSeconds" :min="0" :max="86400" :step="5" :precision="0" :disabled="disabled || busy" aria-label="冷却秒数" @update:modelValue="setStickerCooldown(index, $event)" />
          <actionButton variant="danger" size="small" compactTouch :disabled="disabled || busy" @click="removeStickerRule(index)">删除</actionButton>
        </div>
      </formField>

      <div class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">自动回表情规则</span>
        </div>
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch :disabled="disabled || busy || draft.stickerReplyRules.length >= 50" @click="addStickerRule">添加规则</actionButton>
        </div>
      </div>

      <chatMemorySection
        :modelValue="draft.chatMemory"
        :disabled="disabled || busy"
        :callAction="callAction"
        @update:modelValue="setField('chatMemory', $event)" />
    </form>
  </section>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import axios from "axios";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import formField from "@/components/ui/formField.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import numberInput from "@/components/ui/numberInput.vue";
import segmentedRadio, { type SegmentedRadioOption } from "@/components/ui/segmentedRadio.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { botRequest, type BotSummary } from "@/components/bot/botState";
import chatMemorySection from "./chatMemorySection.vue";
import { normalizeChatMemory, type QqOfficialConfig, type QqOfficialConnectionStatus, type StickerReplyRule } from "./officialTypes";

const authModeOptions: readonly SegmentedRadioOption<QqOfficialConfig["authMode"]>[] = [
  { value: "qr", label: "登录授权连接（扫码）" },
  { value: "credentials", label: "填写 AppID + AppSecret" },
];
const whitelistInput = ref("");

type CatalogModelItem = {
  modelId: string;
  label: string;
  providerLabel?: string;
  category?: string;
  categoryOrder?: number;
  group?: string;
  vendor?: string;
  streaming?: boolean;
  toolCalls?: boolean;
};

const props = defineProps<{
  modelValue: Record<string, unknown>;
  disabled: boolean;
  callAction: (action: string, input?: Record<string, unknown>) => Promise<unknown>;
}>();
const emit = defineEmits<{ "update:modelValue": [value: Record<string, unknown>] }>();

const defaults: QqOfficialConfig = {
  authMode: "qr",
  appId: "",
  appSecret: "",
  sandbox: false,
  ownerOpenid: "",
  inboundCoda: "",
  modelId: "",
  autoReplyProbability: 100,
  proactiveReplyProbability: 0,
  proactiveGroupWhitelist: [],
  redactSecrets: true,
  readOnly: false,
  stickerReplyRules: [],
  chatMemory: normalizeChatMemory(undefined),
};

const draft = computed(() => {
  const merged = { ...defaults, ...props.modelValue } as QqOfficialConfig;
  return {
    ...merged,
    stickerReplyRules: Array.isArray(merged.stickerReplyRules) ? merged.stickerReplyRules : [],
    chatMemory: normalizeChatMemory(merged.chatMemory),
  };
});
const status = ref<QqOfficialConnectionStatus>();
const busy = ref(false);
const error = ref("");
const availableModels = ref<CatalogModelItem[]>([]);
const modelsLoading = ref(false);
const modelsError = ref("");
const singleCodas = ref<BotSummary[]>([]);
const codasLoading = ref(false);
let timer: ReturnType<typeof setTimeout> | undefined;
let generation = 0;

const labels: Record<QqOfficialConnectionStatus["phase"], string> = {
  idle: "未连接",
  waitingScan: "请使用手机 QQ 扫描二维码授权绑定机器人",
  connecting: "正在连接 QQ 官方机器人网关",
  ready: "已连接",
  expired: "二维码已过期，请点击刷新二维码",
  error: "连接失败",
};

const statusText = computed(() => {
  if (!status.value) return "未连接";
  const base = labels[status.value.phase];
  const account = status.value.account ? `：${status.value.account.nickname}（${status.value.account.id}）` : "";
  const msg = status.value.phase !== "error" && status.value.message ? `：${status.value.message}` : "";
  return `${base}${account}${msg}`;
});

const displayError = computed(() => {
  if (error.value) return error.value;
  if (status.value?.phase === "error") {
    return status.value.message || status.value.lastError || "连接 QQ 官方机器人失败";
  }
  return "";
});

const hasSavedSecretForCurrentApp = computed(() => {
  const bound = status.value?.boundCredentials;
  if (!bound?.hasSecret) return false;
  const typedAppId = draft.value.appId.trim();
  return !typedAppId || !bound.appId || bound.appId === typedAppId;
});

const appSecretPlaceholder = computed(() =>
  hasSavedSecretForCurrentApp.value
    ? "已保存密钥到系统钥匙串；留空可沿用，或重新粘贴以更新"
    : "请输入 QQ 开放平台机器人的 AppSecret",
);

function extractErrorMessage(err: unknown): string {
  if (axios.isAxiosError<{ message?: string }>(err)) {
    return err.response?.data?.message || err.message || "操作失败，请重试";
  }
  return err instanceof Error ? err.message : String(err);
}

function stopPolling() {
  generation++;
  if (timer) clearTimeout(timer);
  timer = undefined;
}

function setField(field: keyof QqOfficialConfig, value: unknown) {
  emit("update:modelValue", { ...draft.value, [field]: value });
}

function setModelId(value: unknown) {
  setField("modelId", typeof value === "string" ? value.trim() : "");
}

const modelGroups = computed(() => {
  const buckets = new Map<string, { label: string; order: number; firstIndex: number; models: CatalogModelItem[] }>();
  availableModels.value.forEach((model, index) => {
    const label = model.category?.trim() || model.providerLabel?.trim() || model.group?.trim() || model.vendor?.trim() || "可用模型";
    const order = typeof model.categoryOrder === "number" && Number.isFinite(model.categoryOrder) ? model.categoryOrder : Infinity;
    const existing = buckets.get(label);
    if (!existing) {
      buckets.set(label, { label, order, firstIndex: index, models: [model] });
    } else {
      if (order < existing.order) existing.order = order;
      existing.models.push(model);
    }
  });
  return [...buckets.values()].sort((left, right) => left.order - right.order || left.firstIndex - right.firstIndex);
});

const missingConfiguredModel = computed(() => {
  const configured = draft.value.modelId.trim();
  return Boolean(configured && !availableModels.value.some(item => item.modelId === configured));
});

const selectedModel = computed(() => availableModels.value.find(item => item.modelId === draft.value.modelId.trim()));

const modelsHint = computed(() => {
  if (modelsError.value) return modelsError.value;
  if (selectedModel.value && selectedModel.value.toolCalls === false && draft.value.ownerOpenid.trim()) {
    return "该模型不支持工具调用：非主人聊天正常使用，主人触发对话时将自动回退跟随接收 Coda 的会话模型。";
  }
  return "留空时跟随接收 Coda 的会话模型；单独指定后不影响 Coda 会话自身的模型选择。";
});

// 接收 Coda 只能是单个 Coda（群聊主持不接 QQ）；主 Coda 固定为第一项「主 Coda」，不重复列出。
const mainCoda = computed(() => singleCodas.value.find(item => item.isDefault));
const mainCodaLabel = computed(() => mainCoda.value ? `主 Coda（${mainCoda.value.name}）` : "主 Coda");
const inboundCodaOptions = computed(() => singleCodas.value.filter(item => !item.isDefault));
const missingInboundCoda = computed(() => {
  const configured = draft.value.inboundCoda.trim();
  return Boolean(configured && !codasLoading.value && !singleCodas.value.some(item => item.storeId === configured));
});

async function loadCodas() {
  codasLoading.value = true;
  try {
    const list = await botRequest<{ bots: BotSummary[] }>("get", clientApi.botList.path);
    singleCodas.value = list.bots.filter(item => !item.members);
  } catch {
    singleCodas.value = [];
  } finally {
    codasLoading.value = false;
  }
}

function formatModelOptionLabel(item: CatalogModelItem) {
  const base = item.label && item.label !== item.modelId ? `${item.label}（${item.modelId}）` : item.modelId;
  return item.toolCalls === false ? `${base} · 仅纯聊天` : base;
}

async function loadModels() {
  modelsLoading.value = true;
  modelsError.value = "";
  try {
    const { data } = await axios.get<{ code: number; data: CatalogModelItem[]; message?: string }>(clientApi.aiModels.path, {
      headers: { "Cache-Control": "no-cache", "x-coda-desktop": "1", "x-coda-workspace": "1" },
    });
    if (data.code !== 200 || !Array.isArray(data.data)) {
      throw new Error(data.message || "读取可用模型列表失败");
    }
    availableModels.value = data.data.filter(item => item.streaming !== false);
  } catch (e) {
    modelsError.value = axios.isAxiosError<{ message?: string }>(e)
      ? e.response?.data?.message || "暂未读取到模型列表，仍可保持跟随当前 Coda 会话模型"
      : e instanceof Error ? e.message : "暂未读取到模型列表";
  } finally {
    modelsLoading.value = false;
  }
}

function setProbability(field: "autoReplyProbability" | "proactiveReplyProbability", value: unknown) {
  const num = typeof value === "number" && Number.isFinite(value) ? Math.min(100, Math.max(0, Math.round(value))) : 0;
  setField(field, num);
}

function setStickerRule(index: number, field: keyof StickerReplyRule, value: StickerReplyRule[keyof StickerReplyRule]) {
  const rules = draft.value.stickerReplyRules.map((rule, ruleIndex) => ruleIndex === index ? { ...rule, [field]: value } : rule);
  setField("stickerReplyRules", rules);
}

function setStickerCooldown(index: number, value: unknown) {
  const seconds = typeof value === "number" && Number.isFinite(value)
    ? Math.min(86400, Math.max(0, Math.round(value)))
    : 30;
  setStickerRule(index, "cooldownSeconds", seconds);
}

function addStickerRule() {
  if (draft.value.stickerReplyRules.length >= 50) return;
  setField("stickerReplyRules", [
    ...draft.value.stickerReplyRules,
    { enabled: true, groupId: "", senderId: "", imagePath: "", cooldownSeconds: 30 },
  ]);
}

function removeStickerRule(index: number) {
  setField("stickerReplyRules", draft.value.stickerReplyRules.filter((_, ruleIndex) => ruleIndex !== index));
}

function setWhitelist(values: unknown) {
  const list = Array.isArray(values)
    ? [...new Set(values.flatMap(item => String(item).split(/[\s,，;；]+/)).map(item => item.trim()).filter(Boolean))]
    : [];
  setField("proactiveGroupWhitelist", list);
}

function addWhitelistInput() {
  const raw = whitelistInput.value.trim();
  if (!raw) return;
  setWhitelist([...draft.value.proactiveGroupWhitelist, raw]);
  whitelistInput.value = "";
}

function removeWhitelistEntry(entry: string) {
  setField("proactiveGroupWhitelist", draft.value.proactiveGroupWhitelist.filter(item => item !== entry));
}

function syncBoundFields(next: QqOfficialConnectionStatus | undefined, clearSecret = false) {
  const updates: Partial<QqOfficialConfig> = {};
  if (next?.boundCredentials) {
    const boundAppId = next.boundCredentials.appId;
    if (boundAppId && (draft.value.authMode === "qr" || !draft.value.appId.trim()) && boundAppId !== draft.value.appId) {
      updates.appId = boundAppId;
    }
    if (next.boundCredentials.ownerOpenid && !draft.value.ownerOpenid) {
      updates.ownerOpenid = next.boundCredentials.ownerOpenid;
    }
  }
  if (clearSecret && draft.value.appSecret) {
    updates.appSecret = "";
  }
  if (Object.keys(updates).length > 0) {
    emit("update:modelValue", { ...draft.value, ...updates });
  }
}

function schedulePolling() {
  if (!status.value || !["waitingScan", "connecting"].includes(status.value.phase)) return;
  const id = generation;
  timer = setTimeout(async () => {
    try {
      const next = await props.callAction("status") as QqOfficialConnectionStatus;
      if (id !== generation) return;
      status.value = next;
      syncBoundFields(next);
      schedulePolling();
    } catch (e) {
      if (id === generation) error.value = extractErrorMessage(e);
    }
  }, 1800);
}

async function perform(action: string, input: Record<string, unknown> = {}) {
  if (action === "connect" || action === "startQr") emit("update:modelValue", { ...draft.value });
  stopPolling();
  const id = generation;
  busy.value = true;
  error.value = "";
  try {
    const next = await props.callAction(action, input) as QqOfficialConnectionStatus;
    if (id !== generation) return;
    status.value = next;
    const clearSecret = action === "connect" && (next.connected || next.phase === "connecting");
    syncBoundFields(next, clearSecret);
    schedulePolling();
  } catch (e) {
    if (id === generation) error.value = extractErrorMessage(e);
  } finally {
    busy.value = false;
  }
}

watch(() => draft.value.authMode, () => {
  stopPolling();
  error.value = "";
});

onMounted(() => {
  void perform("status");
  void loadModels();
  void loadCodas();
});
onBeforeUnmount(stopPolling);
</script>

<style scoped lang="scss">
.qqOfficialPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .qqOfficialForm {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    min-width: 0;

    :deep(.formField) {
      margin-bottom: 0;
    }
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .qrImage {
    display: block;
    width: 200px;
    height: 200px;
    object-fit: contain;
    padding: var(--uiSpace6);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgFixedWhite);
    box-shadow: none;
  }

  .boundHint {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .connectionStatus {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
  }

  .modelSelect {
    width: 100%;
  }

  .modelHint {
    margin: var(--uiSpace4) 0 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .probabilityGrid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--uiSpace12);

    @media (max-width: 640px) {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .whitelistInputRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .whitelistChips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
    margin-top: var(--uiSpace8);

    .whitelistChip {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      max-width: 100%;
      padding: var(--uiSpace4) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      .chipText {
        min-width: 0;
        overflow-wrap: anywhere;
      }

      .chipRemove {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 18px;
        height: 18px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover:not(:disabled) {
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
        }

        &:disabled {
          opacity: 0.4;
          cursor: not-allowed;
        }
      }
    }
  }

  .stickerRule {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) minmax(0, 1fr);
    align-items: center;
    gap: var(--uiSpace8);
    width: 100%;

    .stickerPathInput {
      grid-column: 1 / -1;
    }
  }
}
</style>

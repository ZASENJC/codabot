<template>
  <section class="qqOfficialPanel">
    <el-form labelPosition="top" :disabled="disabled || busy">
      <el-form-item label="连接方式">
        <el-radio-group :modelValue="draft.authMode" @update:modelValue="setField('authMode', $event)">
          <el-radio-button value="qr">登录授权连接（扫码）</el-radio-button>
          <el-radio-button value="credentials">填写 AppID + AppSecret</el-radio-button>
        </el-radio-group>
      </el-form-item>
      <template v-if="draft.authMode === 'qr'">
        <div class="actions">
          <el-button class="inkPrimaryButton" @click="perform('startQr', { config: draft })">开始扫码授权</el-button>
          <el-button @click="perform('refreshQr')">刷新二维码</el-button>
          <el-button v-if="draft.appId || status?.boundCredentials?.appId" @click="perform('connect', { config: draft })">重连已授权机器人</el-button>
          <el-button @click="perform('status')">测试状态</el-button>
          <el-button @click="perform('disconnect')">断开</el-button>
        </div>
        <img v-if="status?.qrDataUrl" class="qrImage" :src="status.qrDataUrl" alt="QQ 官方机器人扫码授权二维码" />
        <p v-if="draft.appId || status?.boundCredentials?.appId" class="boundHint">
          当前已绑定机器人 AppID：{{ draft.appId || status?.boundCredentials?.appId }}
        </p>
      </template>
      <template v-else>
        <el-form-item label="AppID（机器人 ID）">
          <el-input :modelValue="draft.appId" placeholder="请输入 QQ 开放平台机器人的 AppID" @update:modelValue="setField('appId', $event)" />
        </el-form-item>
        <el-form-item label="AppSecret（机器人密钥）">
          <el-input
            :modelValue="draft.appSecret"
            type="password"
            showPassword
            placeholder="请输入 QQ 开放平台机器人的 AppSecret"
            @update:modelValue="setField('appSecret', $event)" />
        </el-form-item>
        <div class="actions">
          <el-button class="inkPrimaryButton" @click="perform('connect', { config: draft })">保存并连接</el-button>
          <el-button @click="perform('status')">测试状态</el-button>
          <el-button @click="perform('disconnect')">断开</el-button>
        </div>
      </template>
      <p class="connectionStatus" role="status" aria-live="polite">{{ statusText }}</p>
      <p v-if="error" class="errorText" role="alert">{{ error }}</p>
      <el-form-item label="沙箱测试环境（sandbox.api.sgroup.qq.com）">
        <el-switch :modelValue="draft.sandbox" @update:modelValue="setField('sandbox', $event)" />
      </el-form-item>
      <el-form-item label="主人 OpenID（扫码授权后自动填入，或手动填写）">
        <el-input :modelValue="draft.ownerOpenid" placeholder="可选，用于识别主人身份" @update:modelValue="setField('ownerOpenid', $event)" />
      </el-form-item>
      <el-form-item label="在 QQ 内使用的模型">
        <el-select
          class="modelSelect"
          :modelValue="draft.modelId"
          fitInputWidth
          filterable
          clearable
          :loading="modelsLoading"
          :popperOptions="{ strategy: 'fixed' }"
          placeholder="跟随当前绑定的 Coda 会话模型"
          noDataText="暂无可用模型"
          noMatchText="无匹配模型"
          @update:modelValue="setModelId($event)">
          <el-option label="跟随当前绑定的 Coda 会话模型" value="" />
          <el-option
            v-if="missingConfiguredModel"
            :label="`${draft.modelId}（当前不可用，将自动回退跟随会话模型）`"
            :value="draft.modelId" />
          <el-option-group v-for="group in modelGroups" :key="group.label" :label="group.label">
            <el-option
              v-for="item in group.models"
              :key="item.modelId"
              :label="formatModelOptionLabel(item)"
              :value="item.modelId" />
          </el-option-group>
        </el-select>
        <p v-if="modelsHint" class="modelHint">{{ modelsHint }}</p>
      </el-form-item>
      <el-form-item label="被@回复概率（%，群/子频道被 @ 时触发，单聊与私信沿用）">
        <el-input-number :modelValue="draft.autoReplyProbability" :min="0" :max="100" :step="5" @update:modelValue="setProbability('autoReplyProbability', $event)" />
      </el-form-item>
      <el-form-item label="主动回复概率（%，白名单群/子频道未 @ 时触发）">
        <el-input-number :modelValue="draft.proactiveReplyProbability" :min="0" :max="100" :step="5" @update:modelValue="setProbability('proactiveReplyProbability', $event)" />
      </el-form-item>
      <el-form-item label="主动回复群聊白名单（仅白名单群/子频道对未 @ 消息主动接话）">
        <el-input-tag
          :modelValue="draft.proactiveGroupWhitelist"
          clearable
          placeholder="输入 group_openid 或 channel_id 后按回车添加"
          @update:modelValue="setWhitelist($event)" />
      </el-form-item>
      <el-form-item label="出站敏感信息脱敏">
        <el-switch :modelValue="draft.redactSecrets" @update:modelValue="setField('redactSecrets', $event)" />
      </el-form-item>
      <el-form-item label="只读潜水模式">
        <el-switch :modelValue="draft.readOnly" @update:modelValue="setField('readOnly', $event)" />
      </el-form-item>
      <el-form-item
        v-for="(rule, index) in draft.stickerReplyRules"
        :key="index"
        :label="`自动回表情 ${index + 1}（指定群里的指定成员发言时回一张表情图）`">
        <div class="stickerRule">
          <el-switch :modelValue="rule.enabled" @update:modelValue="setStickerRule(index, 'enabled', $event === true)" />
          <el-input :modelValue="rule.groupId" placeholder="群 group_openid" @update:modelValue="setStickerRule(index, 'groupId', String($event ?? ''))" />
          <el-input :modelValue="rule.senderId" placeholder="发送者 member_openid" @update:modelValue="setStickerRule(index, 'senderId', String($event ?? ''))" />
          <el-input class="stickerPathInput" :modelValue="rule.imagePath" placeholder="表情图路径（相对绑定的 Coda 工作区）" @update:modelValue="setStickerRule(index, 'imagePath', String($event ?? ''))" />
          <el-input-number :modelValue="rule.cooldownSeconds" :min="0" :max="86400" :step="5" @update:modelValue="setStickerCooldown(index, $event)" />
          <el-button type="danger" text @click="removeStickerRule(index)">删除</el-button>
        </div>
      </el-form-item>
      <el-form-item label="自动回表情规则">
        <el-button :disabled="draft.stickerReplyRules.length >= 50" @click="addStickerRule">添加规则</el-button>
      </el-form-item>
    </el-form>
  </section>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { ElButton, ElForm, ElFormItem, ElInput, ElInputNumber, ElInputTag, ElOption, ElOptionGroup, ElRadioButton, ElRadioGroup, ElSelect, ElSwitch } from "element-plus";
import "element-plus/es/components/base/style/css";
import "element-plus/es/components/button/style/css";
import "element-plus/es/components/form/style/css";
import "element-plus/es/components/input/style/css";
import "element-plus/es/components/input-number/style/css";
import "element-plus/es/components/input-tag/style/css";
import "element-plus/es/components/option/style/css";
import "element-plus/es/components/option-group/style/css";
import "element-plus/es/components/select/style/css";
import "element-plus/es/components/tag/style/css";
import "element-plus/es/components/radio/style/css";
import "element-plus/es/components/switch/style/css";
import type { QqOfficialConfig, QqOfficialConnectionStatus, StickerReplyRule } from "./officialTypes";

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
  modelId: "",
  autoReplyProbability: 100,
  proactiveReplyProbability: 0,
  proactiveGroupWhitelist: [],
  redactSecrets: true,
  readOnly: false,
  stickerReplyRules: [],
};

const draft = computed(() => {
  const merged = { ...defaults, ...props.modelValue } as QqOfficialConfig;
  return {
    ...merged,
    stickerReplyRules: Array.isArray(merged.stickerReplyRules) ? merged.stickerReplyRules : [],
  };
});
const status = ref<QqOfficialConnectionStatus>();
const busy = ref(false);
const error = ref("");
const availableModels = ref<CatalogModelItem[]>([]);
const modelsLoading = ref(false);
const modelsError = ref("");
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
  const msg = status.value.message ? `：${status.value.message}` : "";
  return `${base}${account}${msg}`;
});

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
    return "该模型不支持工具调用：非主人聊天正常使用，主人触发对话时将自动回退跟随 Coda 会话模型。";
  }
  return "留空时跟随当前绑定 Coda 会话所选模型；单独指定后不影响 Coda 会话自身的模型选择。";
});

function formatModelOptionLabel(item: CatalogModelItem) {
  const base = item.label && item.label !== item.modelId ? `${item.label}（${item.modelId}）` : item.modelId;
  return item.toolCalls === false ? `${base} · 仅纯聊天` : base;
}

async function loadModels() {
  modelsLoading.value = true;
  modelsError.value = "";
  try {
    const { data } = await axios.get<{ code: number; data: CatalogModelItem[]; message?: string }>("/api/ai/models", {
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

function syncBoundFields(next: QqOfficialConnectionStatus | undefined) {
  if (!next?.boundCredentials) return;
  const updates: Partial<QqOfficialConfig> = {};
  if (next.boundCredentials.appId && next.boundCredentials.appId !== draft.value.appId) {
    updates.appId = next.boundCredentials.appId;
  }
  if (next.boundCredentials.ownerOpenid && !draft.value.ownerOpenid) {
    updates.ownerOpenid = next.boundCredentials.ownerOpenid;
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
      if (id === generation) error.value = e instanceof Error ? e.message : String(e);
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
    syncBoundFields(next);
    schedulePolling();
  } catch (e) {
    if (id === generation) error.value = e instanceof Error ? e.message : String(e);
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
});
onBeforeUnmount(stopPolling);
</script>

<style scoped lang="scss">
.qqOfficialPanel {
  display: grid;
  gap: var(--uiSpace12);

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);

    :deep(.el-button) {
      border-radius: var(--uiRadiusFull);
    }

    :deep(.el-button + .el-button) {
      margin-left: 0;
    }

    :deep(.inkPrimaryButton.el-button) {
      border: 0 !important;
      background: var(--uiInkFill) !important;
      color: var(--uiTextOnInk) !important;
      box-shadow: none !important;

      &:hover:not(.is-disabled) {
        background: var(--uiInkFillHover) !important;
        color: var(--uiTextOnInk) !important;
      }

      &:active:not(.is-disabled),
      &:focus-visible:not(.is-disabled) {
        outline: none;
        background: var(--uiInkFillPressed) !important;
        color: var(--uiTextOnInk) !important;
      }
    }
  }

  .qrImage {
    display: block;
    width: 200px;
    height: 200px;
    object-fit: contain;
    margin-top: var(--uiSpace16);
    padding: var(--uiSpace6);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgFixedWhite);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  .boundHint {
    margin: var(--uiSpace8) 0 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }

  .connectionStatus {
    margin: var(--uiSpace12) 0;
    color: var(--uiTextPrimary);
  }

  .errorText {
    margin: 0 0 var(--uiSpace8);
    color: var(--uiDangerText);
  }

  .modelSelect {
    width: 100%;
  }

  .modelHint {
    margin: var(--uiSpace6) 0 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: 1.5;
  }

  .stickerRule {
    display: grid;
    grid-template-columns: auto 1fr 1fr;
    align-items: center;
    gap: var(--uiSpace8);
    width: 100%;

    .stickerPathInput {
      grid-column: 1 / -1;
    }
  }
}
</style>

<template>
  <section class="qqConnectionPanel">
    <el-form labelPosition="top" :disabled="disabled || busy">
      <el-form-item label="连接方式">
        <el-radio-group :modelValue="draft.connectionSource" @update:modelValue="setField('connectionSource', $event)">
          <el-radio-button value="websocket">WebSocket</el-radio-button>
          <el-radio-button value="qr">扫码登录</el-radio-button>
        </el-radio-group>
      </el-form-item>
      <template v-if="draft.connectionSource === 'websocket'">
        <el-form-item label="连接模式">
          <el-radio-group :modelValue="draft.mode" @update:modelValue="setField('mode', $event)">
            <el-radio-button value="forward">正向连接</el-radio-button>
            <el-radio-button value="reverse">反向监听</el-radio-button>
          </el-radio-group>
        </el-form-item>
        <el-form-item label="WebSocket 地址">
          <el-input :modelValue="draft.wsUrl" placeholder="ws://127.0.0.1:3001" @update:modelValue="setField('wsUrl', $event)" />
        </el-form-item>
        <el-form-item label="Access Token">
          <el-input :modelValue="draft.accessToken" type="password" showPassword @update:modelValue="setField('accessToken', $event)" />
        </el-form-item>
        <div class="actions">
          <el-button type="primary" @click="perform('connect', { config: draft })">保存并连接</el-button>
          <el-button @click="perform('status')">测试状态</el-button>
          <el-button @click="perform('disconnect')">断开</el-button>
        </div>
      </template>
      <template v-else>
        <div class="actions">
          <el-button type="primary" @click="perform('startQr', { config: draft })">保存并开始扫码</el-button>
          <el-button @click="perform('refreshQr')">刷新二维码</el-button>
          <el-button @click="perform('cancelQr')">取消登录</el-button>
        </div>
        <img v-if="status?.qrDataUrl" class="qrImage" :src="status.qrDataUrl" alt="QQ 登录二维码" />
      </template>
      <p class="connectionStatus" role="status" aria-live="polite">{{ statusText }}</p>
      <p v-if="error" role="alert">{{ error }}</p>
      <el-form-item label="主人 QQ 号">
        <el-input :modelValue="draft.ownerQq" @update:modelValue="setField('ownerQq', $event)" />
      </el-form-item>
      <el-form-item label="在 QQ 内使用的模型">
        <el-select
          class="modelSelect"
          :modelValue="draft.modelId"
          filterable
          clearable
          :loading="modelsLoading"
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
      <el-form-item label="长文转合并转发字数阈值（0 为关闭）">
        <el-input-number :modelValue="draft.longMessageThreshold" :min="0" :max="5000" :step="50" @update:modelValue="setField('longMessageThreshold', $event)" />
      </el-form-item>
      <el-form-item label="被@回复概率（%，群聊被 @ 时触发，私聊沿用）">
        <el-input-number :modelValue="draft.autoReplyProbability" :min="0" :max="100" :step="5" @update:modelValue="setProbability('autoReplyProbability', $event)" />
      </el-form-item>
      <el-form-item label="主动回复概率（%，白名单群未 @ 时触发）">
        <el-input-number :modelValue="draft.proactiveReplyProbability" :min="0" :max="100" :step="5" @update:modelValue="setProbability('proactiveReplyProbability', $event)" />
      </el-form-item>
      <el-form-item label="主动回复群聊白名单（仅白名单群对未 @ 消息主动接话）">
        <el-input-tag
          :modelValue="draft.proactiveGroupWhitelist"
          clearable
          placeholder="输入群号后按回车添加"
          @update:modelValue="setWhitelist($event)" />
      </el-form-item>
      <el-form-item label="出站敏感信息脱敏">
        <el-switch :modelValue="draft.redactSecrets" @update:modelValue="setField('redactSecrets', $event)" />
      </el-form-item>
      <el-form-item label="只读潜水模式">
        <el-switch :modelValue="draft.readOnly" @update:modelValue="setField('readOnly', $event)" />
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
import type { QqConnectionStatus, QqOnebotConfig } from "./onebotTypes";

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

const props = defineProps<{ modelValue: Record<string, unknown>; disabled: boolean; callAction: (action: string, input?: Record<string, unknown>) => Promise<unknown> }>();
const emit = defineEmits<{ "update:modelValue": [value: Record<string, unknown>] }>();
const defaults: QqOnebotConfig = {
  connectionSource: "websocket",
  mode: "forward",
  wsUrl: "ws://127.0.0.1:3001",
  accessToken: "",
  ownerQq: "",
  modelId: "",
  longMessageThreshold: 600,
  autoReplyProbability: 100,
  proactiveReplyProbability: 0,
  proactiveGroupWhitelist: [],
  redactSecrets: true,
  readOnly: false,
};
const draft = computed(() => ({ ...defaults, ...props.modelValue }) as QqOnebotConfig);
const status = ref<QqConnectionStatus>();
const busy = ref(false);
const error = ref("");
const availableModels = ref<CatalogModelItem[]>([]);
const modelsLoading = ref(false);
const modelsError = ref("");
let timer: ReturnType<typeof setTimeout> | undefined;
let generation = 0;
const labels: Record<QqConnectionStatus["phase"], string> = { idle: "未连接", preparing: "正在准备登录环境", starting: "正在启动", waitingScan: "请使用手机 QQ 扫码", waitingConfirm: "请在手机上确认登录", connecting: "正在确认 QQ 在线状态", ready: "已连接", expired: "二维码已过期，请刷新", error: "连接失败" };
const statusText = computed(() => status.value ? `${labels[status.value.phase]}${status.value.account ? `：${status.value.account.nickname}（${status.value.account.id}）` : ""}${status.value.message ? `：${status.value.message}` : ""}` : "未连接");
function stopPolling() { generation++; if (timer) clearTimeout(timer); timer = undefined; }
function setField(field: keyof QqOnebotConfig, value: unknown) { emit("update:modelValue", { ...draft.value, [field]: value }); }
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
  if (selectedModel.value && selectedModel.value.toolCalls === false && draft.value.ownerQq.trim()) {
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
function setWhitelist(values: unknown) {
  const list = Array.isArray(values)
    ? [...new Set(values.flatMap(item => String(item).split(/[\s,，;；]+/)).map(item => item.trim()).filter(Boolean))]
    : [];
  setField("proactiveGroupWhitelist", list);
}
function schedulePolling() {
  if (draft.value.connectionSource !== "qr" || !status.value || !["preparing", "starting", "waitingScan", "waitingConfirm", "connecting"].includes(status.value.phase)) return;
  const id = generation;
  timer = setTimeout(async () => {
    try {
      const next = await props.callAction("status") as QqConnectionStatus;
      if (id !== generation) return;
      status.value = next;
      schedulePolling();
    } catch (e) { if (id === generation) error.value = e instanceof Error ? e.message : String(e); }
  }, 1800);
}
async function perform(action: string, input: Record<string, unknown> = {}) {
  if (action === "connect" || action === "startQr") emit("update:modelValue", { ...draft.value });
  stopPolling();
  const id = generation;
  busy.value = true;
  error.value = "";
  try {
    const next = await props.callAction(action, input) as QqConnectionStatus;
    if (id !== generation) return;
    status.value = next;
    schedulePolling();
  } catch (e) { if (id === generation) error.value = e instanceof Error ? e.message : String(e); }
  finally { busy.value = false; }
}
watch(() => draft.value.connectionSource, () => { stopPolling(); status.value = undefined; error.value = ""; });
onMounted(() => {
  void perform("status");
  void loadModels();
});
onBeforeUnmount(stopPolling);
</script>

<style scoped>
.qqConnectionPanel { display: grid; gap: 12px; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
.actions :deep(.el-button + .el-button) { margin-left: 0; }
.qrImage { display: block; width: 200px; height: 200px; object-fit: contain; margin-top: 16px; }
.connectionStatus { margin: 12px 0; }
.modelSelect { width: 100%; }
.modelHint { margin: 6px 0 0; font-size: 12px; line-height: 1.5; opacity: 0.75; }
</style>

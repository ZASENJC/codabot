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
          <el-button type="primary" @click="perform('startQr', { config: draft })">开始扫码授权</el-button>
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
          <el-button type="primary" @click="perform('connect', { config: draft })">保存并连接</el-button>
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
      <el-form-item label="自动回复概率（%，单聊、私信或被 @ 时触发）">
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
    </el-form>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { ElButton, ElForm, ElFormItem, ElInput, ElInputNumber, ElInputTag, ElRadioButton, ElRadioGroup, ElSwitch } from "element-plus";
import "element-plus/es/components/base/style/css";
import "element-plus/es/components/button/style/css";
import "element-plus/es/components/form/style/css";
import "element-plus/es/components/input/style/css";
import "element-plus/es/components/input-number/style/css";
import "element-plus/es/components/input-tag/style/css";
import "element-plus/es/components/tag/style/css";
import "element-plus/es/components/radio/style/css";
import "element-plus/es/components/switch/style/css";
import type { QqOfficialConfig, QqOfficialConnectionStatus } from "./officialTypes";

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
  autoReplyProbability: 100,
  proactiveReplyProbability: 0,
  proactiveGroupWhitelist: [],
  redactSecrets: true,
  readOnly: false,
};

const draft = computed(() => ({ ...defaults, ...props.modelValue }) as QqOfficialConfig);
const status = ref<QqOfficialConnectionStatus>();
const busy = ref(false);
const error = ref("");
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

onMounted(() => { void perform("status"); });
onBeforeUnmount(stopPolling);
</script>

<style scoped>
.qqOfficialPanel { display: grid; gap: 12px; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
.actions :deep(.el-button + .el-button) { margin-left: 0; }
.qrImage { display: block; width: 200px; height: 200px; object-fit: contain; margin-top: 16px; border-radius: 8px; }
.boundHint { margin: 8px 0 0; font-size: 12px; opacity: 0.8; }
.connectionStatus { margin: 12px 0; }
.errorText { margin: 0 0 8px; color: var(--el-color-danger, #f56c6c); }
</style>

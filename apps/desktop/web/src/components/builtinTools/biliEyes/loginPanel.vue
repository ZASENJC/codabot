<template>
  <section class="biliLoginPanel" :aria-busy="busy || closing">
    <p role="status" aria-live="polite">{{ statusText }}</p>
    <div class="actions">
      <el-button class="inkPrimaryButton" :disabled="disabled || busy || closing" @click="perform('startQr')">{{ status?.qrUrl ? "刷新二维码" : "扫码登录" }}</el-button>
      <el-button :disabled="disabled || busy || closing" @click="perform(status?.loginId ? 'pollQr' : 'status')">检查状态</el-button>
      <el-button v-if="status?.loginId" :disabled="disabled || busy || closing" @click="perform('cancelQr')">取消扫码</el-button>
      <el-button v-if="canLogout" :disabled="disabled || busy || closing" @click="perform('logout')">退出本机登录</el-button>
    </div>
    <div v-if="status?.qrUrl" class="qrArea">
      <qrCode :value="status.qrUrl" :size="220" />
      <p>使用哔哩哔哩 App 扫码，并在手机上确认。</p>
    </div>
    <p v-if="error" class="errorText" role="alert">{{ error }}</p>
    <el-form labelPosition="top" :disabled="disabled || busy || closing">
      <el-form-item label="手动 Cookie（可选；已扫码时优先使用扫码账号）">
        <el-input :modelValue="draft.cookie" type="password" autocomplete="off" @update:modelValue="setField('cookie', $event)" />
      </el-form-item>
      <el-form-item label="自定义 User-Agent">
        <el-input :modelValue="draft.userAgent" @update:modelValue="setField('userAgent', $event)" />
      </el-form-item>
      <el-form-item label="默认返回条数">
        <el-input-number :modelValue="draft.defaultCount" :min="1" :max="30" @update:modelValue="setField('defaultCount', $event)" />
      </el-form-item>
      <el-form-item label="弹幕采样上限">
        <el-input-number :modelValue="draft.maxDanmaku" :min="20" :max="500" @update:modelValue="setField('maxDanmaku', $event)" />
      </el-form-item>
    </el-form>
    <p class="hint">扫码成功即保存本机登录态；上方登录操作使用已保存配置。手动配置修改后点击下方保存。</p>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { ElButton, ElForm, ElFormItem, ElInput, ElInputNumber } from "element-plus";
import qrCode from "@coda/node-shared/qrCode";
import type { BiliEyesConfig, BiliLoginStatus } from "./biliTypes";

const props = defineProps<{ modelValue: Record<string, unknown>; disabled: boolean; callAction: (action: string, input?: Record<string, unknown>) => Promise<unknown> }>();
const emit = defineEmits<{ "update:modelValue": [value: Record<string, unknown>] }>();
const callAction = props.callAction;
const draft = computed(() => ({ cookie: "", userAgent: "", defaultCount: 10, maxDanmaku: 120, ...props.modelValue }) as BiliEyesConfig);
const status = ref<BiliLoginStatus>();
const error = ref("");
const busy = ref(false);
const closing = ref(false);
let timer: ReturnType<typeof setTimeout> | undefined;
let generation = 0;
let activeTask: Promise<void> | undefined;
let closeTask: Promise<void> | undefined;
const labels: Record<BiliLoginStatus["phase"], string> = {
  guest: "未登录，使用游客模式", ready: "已登录", expired: "登录已失效或二维码已过期，请重新扫码",
  waitingScan: "等待手机扫码", waitingConfirm: "已扫码，请在手机上确认",
};
const statusText = computed(() => status.value ? `${labels[status.value.phase]}${status.value.account ? `：${status.value.account.name}（${status.value.account.mid}）` : ""}` : error.value ? "登录状态检查失败" : "正在检查登录状态");
const canLogout = computed(() => status.value?.phase === "ready" || status.value?.phase === "expired" || (!status.value && Boolean(error.value)) || Boolean(draft.value.cookie.trim()));
function setField(field: keyof BiliEyesConfig, value: unknown) { emit("update:modelValue", { ...draft.value, [field]: value }); }
function stopPolling() { generation++; if (timer) clearTimeout(timer); timer = undefined; }
function perform(action: string) {
  if (props.disabled || busy.value || closing.value) return Promise.resolve();
  stopPolling();
  const current = generation;
  const loginId = status.value?.loginId;
  busy.value = true;
  error.value = "";
  const run = async () => {
    try {
      if (action === "cancelQr") {
        if (!loginId) return;
        await callAction("cancelQr", { loginId });
        status.value = undefined;
        if (closing.value || current !== generation) return;
        const next = await callAction("status", {}) as BiliLoginStatus;
        if (!closing.value && current === generation) status.value = next;
        return;
      }
      const next = await callAction(action, action === "pollQr" ? { loginId } : {}) as BiliLoginStatus;
      if (action === "logout") {
        status.value = next;
        setField("cookie", "");
        return;
      }
      if (action === "startQr" || action === "pollQr" || !closing.value && current === generation) status.value = next;
      if (closing.value || current !== generation) return;
      if (next.loginId && ["waitingScan", "waitingConfirm"].includes(next.phase)) timer = setTimeout(() => { void perform("pollQr"); }, 2500);
    } catch (cause) {
      if (!closing.value && current === generation) error.value = cause instanceof Error ? cause.message : String(cause);
    }
  };
  const task = run().finally(() => {
    if (activeTask === task) activeTask = undefined;
    busy.value = false;
  });
  activeTask = task;
  return task;
}
function prepareClose() {
  closing.value = true;
  stopPolling();
  closeTask ??= (async () => {
    try {
      await activeTask?.catch(() => {});
      const loginId = status.value?.loginId;
      if (!loginId) return;
      await callAction("cancelQr", { loginId });
      status.value = undefined;
    } catch (cause) {
      closing.value = false;
      closeTask = undefined;
      throw cause;
    }
  })();
  return closeTask;
}
defineExpose({ prepareClose });
watch(() => props.disabled, disabled => {
  if (!disabled) {
    closing.value = false;
    closeTask = undefined;
  }
});
onMounted(() => { void perform("status"); });
onBeforeUnmount(() => { void prepareClose().catch(() => {}); });
</script>

<style scoped lang="scss">
.biliLoginPanel {
  display: grid;
  gap: var(--uiSpace12);
  .actions { display: flex; flex-wrap: wrap; gap: var(--uiSpace8); }
  .actions :deep(.el-button) { border-radius: var(--uiRadiusFull); }
  .actions :deep(.el-button + .el-button) { margin-left: 0; }
  .actions :deep(.inkPrimaryButton.el-button) {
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
  .qrArea { display: grid; justify-items: center; gap: var(--uiSpace8); }
  .errorText { color: var(--uiDangerText); }
  .hint { color: var(--uiTextSecondary); }
  p { margin: 0; }
}
</style>

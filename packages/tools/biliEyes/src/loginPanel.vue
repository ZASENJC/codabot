<template>
  <section class="biliLoginPanel" :aria-busy="busy">
    <p role="status" aria-live="polite">{{ statusText }}</p>
    <div class="actions">
      <el-button :disabled="disabled || busy" type="primary" @click="perform('startQr')">{{ status?.qrUrl ? "刷新二维码" : "扫码登录" }}</el-button>
      <el-button :disabled="disabled || busy" @click="perform(status?.loginId ? 'pollQr' : 'status')">检查状态</el-button>
      <el-button v-if="status?.loginId" :disabled="disabled || busy" @click="perform('cancelQr')">取消扫码</el-button>
      <el-button v-if="status?.phase === 'ready' || status?.phase === 'expired'" :disabled="disabled || busy" @click="perform('logout')">退出本机登录</el-button>
    </div>
    <div v-if="status?.qrUrl" class="qrArea">
      <qrCode :value="status.qrUrl" :size="220" />
      <p>使用哔哩哔哩 App 扫码，并在手机上确认。</p>
    </div>
    <p v-if="error" role="alert">{{ error }}</p>
    <el-form labelPosition="top" :disabled="disabled || busy">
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
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { ElButton, ElForm, ElFormItem, ElInput, ElInputNumber } from "element-plus";
import qrCode from "@coda/node-shared/qrCode";
import type { BiliLoginStatus } from "./biliSession";
import type { BiliEyesConfig } from "./biliTypes";

const props = defineProps<{ modelValue: Record<string, unknown>; disabled: boolean; callAction: (action: string, input?: Record<string, unknown>) => Promise<unknown> }>();
const emit = defineEmits<{ "update:modelValue": [value: Record<string, unknown>] }>();
const draft = computed(() => ({ cookie: "", userAgent: "", defaultCount: 10, maxDanmaku: 120, ...props.modelValue }) as BiliEyesConfig);
const status = ref<BiliLoginStatus>();
const error = ref("");
const busy = ref(false);
let timer: ReturnType<typeof setTimeout> | undefined;
let generation = 0;
const labels: Record<BiliLoginStatus["phase"], string> = {
  guest: "未登录，使用游客模式", ready: "已登录", expired: "登录已失效或二维码已过期，请重新扫码",
  waitingScan: "等待手机扫码", waitingConfirm: "已扫码，请在手机上确认",
};
const statusText = computed(() => status.value ? `${labels[status.value.phase]}${status.value.account ? `：${status.value.account.name}（${status.value.account.mid}）` : ""}` : "正在检查登录状态");
function setField(field: keyof BiliEyesConfig, value: unknown) { emit("update:modelValue", { ...draft.value, [field]: value }); }
function stopPolling() { generation++; if (timer) clearTimeout(timer); timer = undefined; }
async function perform(action: string) {
  if (props.disabled || busy.value) return;
  stopPolling();
  const current = generation;
  const loginId = status.value?.loginId;
  busy.value = true;
  error.value = "";
  try {
    const next = await props.callAction(action, action === "pollQr" || action === "cancelQr" ? { loginId } : {}) as BiliLoginStatus;
    if (current !== generation) return;
    status.value = next;
    if (action === "logout") setField("cookie", "");
    if (next.loginId && ["waitingScan", "waitingConfirm"].includes(next.phase)) timer = setTimeout(() => { void perform("pollQr"); }, 2500);
  } catch (cause) {
    if (current === generation) error.value = cause instanceof Error ? cause.message : String(cause);
  } finally { if (current === generation) busy.value = false; }
}
onMounted(() => { void perform("status"); });
onBeforeUnmount(() => {
  stopPolling();
  if (status.value?.loginId) void props.callAction("cancelQr", { loginId: status.value.loginId }).catch(() => {});
});
</script>

<style scoped lang="scss">
.biliLoginPanel {
  display: grid;
  gap: var(--uiSpace12);
  .actions { display: flex; flex-wrap: wrap; gap: var(--uiSpace8); }
  .actions :deep(.el-button + .el-button) { margin-left: 0; }
  .qrArea { display: grid; justify-items: center; gap: var(--uiSpace8); }
  .hint { color: var(--uiTextSecondary); }
  p { margin: 0; }
}
</style>

<template>
  <section class="biliLoginPanel" :aria-busy="busy || closing">
    <p class="statusLine" role="status" aria-live="polite">{{ statusText }}</p>
    <div class="actions">
      <actionButton variant="ink" size="medium" compactTouch :disabled="disabled || busy || closing" @click="perform('startQr')">
        {{ status?.qrUrl ? "刷新二维码" : "扫码登录" }}
      </actionButton>
      <actionButton variant="secondary" size="medium" compactTouch :disabled="disabled || busy || closing" @click="perform(status?.loginId ? 'pollQr' : 'status')">
        检查状态
      </actionButton>
      <actionButton v-if="status?.loginId" variant="secondary" size="medium" compactTouch :disabled="disabled || busy || closing" @click="perform('cancelQr')">
        取消扫码
      </actionButton>
      <actionButton v-if="canLogout" variant="danger" size="medium" compactTouch :disabled="disabled || busy || closing" @click="perform('logout')">
        退出本机登录
      </actionButton>
    </div>
    <div v-if="status?.qrUrl" class="qrArea">
      <div class="qrCard">
        <qrCode :value="status.qrUrl" :size="200" />
      </div>
      <p class="hint">使用哔哩哔哩 App 扫码，并在手机上确认。</p>
    </div>
    <inlineAlert v-if="error" :title="error" type="error" showIcon />
    <form class="configForm" @submit.prevent>
      <formField label="手动 Cookie（可选；已扫码时优先使用扫码账号）">
        <textInput :modelValue="draft.cookie" type="password" showPassword dir="ltr" autocomplete="off" :disabled="disabled || busy || closing" @update:modelValue="setField('cookie', $event)" />
      </formField>
      <formField label="自定义 User-Agent">
        <textInput :modelValue="draft.userAgent" dir="ltr" :disabled="disabled || busy || closing" @update:modelValue="setField('userAgent', $event)" />
      </formField>
      <div class="numberFieldGrid">
        <formField label="默认返回条数">
          <numberInput :modelValue="draft.defaultCount" :min="1" :max="30" :precision="0" :disabled="disabled || busy || closing" aria-label="默认返回条数" @update:modelValue="setField('defaultCount', $event)" />
        </formField>
        <formField label="弹幕采样上限">
          <numberInput :modelValue="draft.maxDanmaku" :min="20" :max="500" :precision="0" :disabled="disabled || busy || closing" aria-label="弹幕采样上限" @update:modelValue="setField('maxDanmaku', $event)" />
        </formField>
      </div>
    </form>
    <p class="hint">扫码成功即保存本机登录态；上方登录操作使用已保存配置。手动配置修改后点击下方保存。</p>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import qrCode from "@coda/node-shared/qrCode";
import actionButton from "@/components/ui/actionButton.vue";
import formField from "@/components/ui/formField.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import numberInput from "@/components/ui/numberInput.vue";
import textInput from "@/components/ui/textInput.vue";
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
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;

  .statusLine {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .qrArea {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace8);

    .qrCard {
      display: inline-flex;
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgFixedWhite);
      box-shadow: var(--uiSurfaceRim);
    }
  }

  .configForm {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .numberFieldGrid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--uiSpace12);

    :deep(.formField) {
      margin-bottom: 0;
    }

    @media (max-width: 640px) {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .hint {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}
</style>

<template>
  <modalDialog
    v-if="isRemoteDesktopHostClient"
    :modelValue="Boolean(pending)"
    width="460px"
    alignCenter
    :closeOnClickModal="false"
    :closeOnPressEscape="false"
    :showClose="false"
  >
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="warning">
        <icon-shield-lock aria-hidden="true" />
      </span>
      <span :id="titleId" :class="titleClass">{{ pending?.mode === "control" ? "远程控制请求确认" : "远程查看请求确认" }}</span>
      <span class="dialogSubtitle countdownText">
        <icon-clock :size="14" aria-hidden="true" />
        <span>剩余 {{ remainingSeconds }} 秒，超时将自动拒绝</span>
      </span>
    </template>

    <div v-if="pending" class="confirmBody">
      <inlineAlert
        v-if="pending.willReplaceActive"
        type="warning"
        showIcon
        title="允许后将断开当前正在进行的远程桌面会话。"
      />

      <div class="shortCodeCard">
        <span class="shortCodeLabel">6 位核对短码</span>
        <div class="shortCodeValue" dir="ltr">{{ pending.shortCode }}</div>
        <p class="shortCodeHint">请核对查看端屏幕上的短码是否完全一致，不一致请立即拒绝。</p>
      </div>

      <dl class="detailList">
        <div class="detailRow">
          <dt>查看端设备</dt>
          <dd class="deviceNameValue">
            <span>{{ pending.selfReportedName || "未命名设备" }}</span>
            <span class="selfReportedBadge">自报</span>
          </dd>
        </div>
        <p class="selfReportedNote">设备名称来自请求头，可能被修改，仅供辨认，不作为信任依据。</p>

        <div class="detailRow">
          <dt>查看端证书指纹</dt>
          <dd>
            <tooltipHint :content="pending.viewerFingerprint" placement="top">
              <code class="fingerprintCode" dir="ltr">{{ formatFingerprintShort(pending.viewerFingerprint) }}</code>
            </tooltipHint>
          </dd>
        </div>

        <div class="detailRow">
          <dt>请求模式</dt>
          <dd>
            <span class="modeTag" :class="{ control: pending.mode === 'control' }">
              {{ pending.mode === "control" ? "远程控制（键鼠输入）" : formatSessionModeLabel(pending.mode ?? "viewOnly") }}
            </span>
          </dd>
        </div>
      </dl>

      <div v-if="pending.mode === 'control'" class="downgradeRow">
        <span class="downgradeLabel">仅允许查看（不授予键鼠控制）</span>
        <toggleSwitch
          :modelValue="downgradeToViewOnly"
          :disabled="Boolean(submittingAction)"
          aria-label="仅允许查看（不授予键鼠控制）"
          @change="value => (downgradeToViewOnly = value)"
        />
      </div>

      <inlineAlert v-if="actionError" :title="actionError" type="error" showIcon />
    </div>

    <template #footer>
      <actionButton
        variant="danger"
        size="large"
        compactTouch
        :loading="submittingAction === 'reject'"
        :disabled="Boolean(submittingAction)"
        @click="submitDecision(false, false)"
      >
        <icon-ban v-if="submittingAction !== 'reject'" :size="18" aria-hidden="true" />
        <span>拒绝</span>
      </actionButton>
      <actionButton
        variant="secondary"
        size="large"
        compactTouch
        :loading="submittingAction === 'allowOnce'"
        :disabled="Boolean(submittingAction)"
        @click="submitDecision(true, false)"
      >
        <icon-check v-if="submittingAction !== 'allowOnce'" :size="18" aria-hidden="true" />
        <span>仅本次允许</span>
      </actionButton>
      <actionButton
        variant="ink"
        size="large"
        compactTouch
        :loading="submittingAction === 'allowTrust'"
        :disabled="Boolean(submittingAction)"
        @click="submitDecision(true, true)"
      >
        <icon-shield-check v-if="submittingAction !== 'allowTrust'" :size="18" aria-hidden="true" />
        <span>允许并信任此设备（{{ trustDays }} 天）</span>
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconBan, IconCheck, IconClock, IconShieldCheck, IconShieldLock } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";
import { toast } from "@/components/ui/toast";
import {
  confirmRemoteDesktopSession,
  formatFingerprintShort,
  formatSessionModeLabel,
  getApiErrorMessage,
  type SessionMode,
} from "./remoteDesktopApi";
import {
  acquireHostEventSubscription,
  clearLocalPending,
  hostRemoteDesktopState,
  isRemoteDesktopHostClient,
} from "./remoteDesktopState";

const pending = computed(() => hostRemoteDesktopState.value.pending);
const trustDays = computed(() => hostRemoteDesktopState.value.trustDays || 30);

const nowMs = ref(Date.now());
const downgradeToViewOnly = ref(false);
const submittingAction = ref<"" | "reject" | "allowOnce" | "allowTrust">("");
const actionError = ref("");

let countdownTimer: ReturnType<typeof setInterval> | undefined;
let releaseSubscription: (() => void) | undefined;

const remainingSeconds = computed(() => {
  const target = pending.value?.expiresAt;
  if (!target) return 0;
  return Math.max(0, Math.ceil((target - nowMs.value) / 1000));
});

function stopCountdown() {
  if (countdownTimer !== undefined) {
    clearInterval(countdownTimer);
    countdownTimer = undefined;
  }
}

function startCountdown() {
  stopCountdown();
  nowMs.value = Date.now();
  countdownTimer = setInterval(() => {
    nowMs.value = Date.now();
    const target = pending.value;
    if (!target) {
      stopCountdown();
      return;
    }
    if (nowMs.value >= target.expiresAt + 1500 && !submittingAction.value) {
      clearLocalPending(target.sessionId);
      stopCountdown();
    }
  }, 500);
}

watch(
  () => pending.value?.sessionId,
  nextId => {
    actionError.value = "";
    submittingAction.value = "";
    downgradeToViewOnly.value = false;
    if (nextId) startCountdown();
    else stopCountdown();
  },
  { immediate: true },
);

async function submitDecision(allow: boolean, trustDevice: boolean) {
  const current = pending.value;
  if (!current || submittingAction.value) return;
  submittingAction.value = !allow ? "reject" : trustDevice ? "allowTrust" : "allowOnce";
  actionError.value = "";
  const chosenMode: SessionMode = downgradeToViewOnly.value
    ? "viewOnly"
    : (current.mode ?? "viewOnly");
  try {
    const res = await confirmRemoteDesktopSession({
      sessionId: current.sessionId,
      allow,
      trustDevice,
      ...(allow ? { mode: chosenMode } : {}),
    });
    clearLocalPending(current.sessionId);
    const modeActionLabel = chosenMode === "control" ? "远程控制" : "远程查看";
    if (!allow) {
      toast.info("已拒绝远程桌面连接请求");
    } else if (res?.warning || (trustDevice && res && !res.trusted)) {
      toast.warning(
        res.warning || "已允许本次远程桌面连接，但保存信任设备失败，下次连接仍需重新确认",
      );
    } else if (trustDevice) {
      toast.success(`已允许${modeActionLabel}并信任此设备 ${trustDays.value} 天`);
    } else {
      toast.success(`已允许本次${modeActionLabel}`);
    }
  } catch (cause) {
    if (!pending.value || pending.value.sessionId === current.sessionId) {
      actionError.value = getApiErrorMessage(cause, "提交确认结果失败，请重试");
    }
  } finally {
    if (!pending.value || pending.value.sessionId === current.sessionId) {
      submittingAction.value = "";
    }
  }
}

onMounted(() => {
  if (isRemoteDesktopHostClient) {
    releaseSubscription = acquireHostEventSubscription();
  }
});

onBeforeUnmount(() => {
  stopCountdown();
  releaseSubscription?.();
  releaseSubscription = undefined;
});
</script>

<style lang="scss" scoped>
.countdownText {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  font-variant-numeric: tabular-nums;
}

.confirmBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .shortCodeCard {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    text-align: center;

    .shortCodeLabel {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-weight: 500;
      line-height: var(--uiLineLabel);
    }

    .shortCodeValue {
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontDisplay);
      font-weight: 600;
      line-height: var(--uiLineDisplay);
      letter-spacing: 0.14em;
      font-variant-numeric: tabular-nums;
      user-select: all;
    }

    .shortCodeHint {
      margin: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }

  .detailList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    margin: 0;
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .detailRow {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);

      dt {
        flex-shrink: 0;
        color: var(--uiTextSecondary);
      }

      dd {
        margin: 0;
        min-width: 0;
        color: var(--uiTextPrimary);
        text-align: right;
        overflow-wrap: anywhere;
      }

      .deviceNameValue {
        display: inline-flex;
        align-items: center;
        justify-content: flex-end;
        flex-wrap: wrap;
        gap: var(--uiSpace6);
        font-weight: 500;
      }
    }

    .selfReportedBadge {
      display: inline-flex;
      align-items: center;
      padding: 0 var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      line-height: var(--uiLineCaption);
      white-space: nowrap;
    }

    .selfReportedNote {
      margin: calc(var(--uiSpace4) * -1) 0 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }

    .fingerprintCode {
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      user-select: text;
    }

    .modeTag {
      font-weight: 500;

      &.control {
        color: var(--uiWarningText);
      }
    }
  }

  .downgradeRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace10) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .downgradeLabel {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }
}
</style>

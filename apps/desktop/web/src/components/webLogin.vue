<template>
  <modalDialog v-model="loginPrompt" class="webLogin" width="420px" alignCenter @open="refreshNotice">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-login /></span>
      <span :id="titleId" :class="titleClass">登录后继续</span>
    </template>
    <div class="loginContent">
      <p class="loginHint">登录 Coda Bot 账号后即可发起创作请求。</p>
      <inlineAlert
        v-if="!localDirectorySupported"
        type="info"
        title="当前浏览器不支持直接打开本地文件夹；登录后可通过「接力」连接已登录的电脑，或使用桌面版 Chrome / Edge 打开本地工程。" />
      <inlineAlert v-if="sessionBusy" type="info" title="账号正在其他标签页操作，完成后再试" />
      <inlineAlert v-if="error" type="error" :title="error" closable @close="dismissError" />
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="loginPrompt = false">稍后</actionButton>
      <actionButton variant="primary" size="medium" compactTouch :loading="busy" :disabled="sessionBusy" @click="submit">
        {{ busy ? "正在跳转…" : "登录" }}
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { IconLogin } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import { localDirectorySupported } from "@/lib/browserCapabilities";
import { clearFailureNotice, isRemoteTransitioning, loginPrompt, message, onSessionNotice, readFailureNotice, startLogin } from "@/lib/webSession";

// 线上 Web 未登录时的登录弹窗：用户要发起请求时由 requireLogin() 打开，账号类型在统一身份中心选择，这里只发起跳转。
const busy = ref(false);
const error = ref(readFailureNotice());
const sessionBusy = ref(isRemoteTransitioning());
const stopSessionNotice = onSessionNotice(() => { sessionBusy.value = isRemoteTransitioning(); });
onBeforeUnmount(stopSessionNotice);
// 上次登录失败或登录失效的提示跨重载保留，打开时显示。
if (error.value) loginPrompt.value = true;

function refreshNotice() {
  error.value = readFailureNotice();
}

// 只有用户关闭提示才清掉跨重载保留的恢复提示。
function dismissError() {
  error.value = "";
  clearFailureNotice();
}

function submit() {
  if (busy.value || sessionBusy.value) return;
  error.value = "";
  try {
    startLogin("coda");
    busy.value = true;
  } catch (cause) {
    error.value = message(cause);
  }
}
</script>

<style lang="scss" scoped>
.loginContent {
  display: grid;
  gap: var(--uiSpace12);

  .loginHint { margin: 0; color: var(--uiTextSecondary); }
}
</style>

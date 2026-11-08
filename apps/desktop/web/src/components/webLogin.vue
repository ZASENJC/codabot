<template>
  <main class="webLogin">
    <section class="loginPanel" aria-labelledby="webLoginTitle">
      <div class="loginContent">
        <p class="brand">Coda Bot</p>
        <h1 id="webLoginTitle">登录在线创作</h1>
        <el-alert
          v-if="!localDirectorySupported"
          type="info"
          :closable="false"
          title="当前浏览器不支持直接打开本地文件夹；登录后可通过「接力」连接已登录的电脑，或使用桌面版 Chrome / Edge 打开本地工程。" />
        <el-alert v-if="sessionBusy" type="info" :closable="false" title="账号正在其他标签页操作，完成后再试" />
        <el-alert v-if="error" type="error" :title="error" @close="dismissError" />
        <form class="loginForm" @submit.prevent="submit">
          <el-button class="submitButton" type="primary" nativeType="submit" :loading="busy" :disabled="sessionBusy">
            {{ busy ? "正在跳转…" : "登录" }}
          </el-button>
        </form>
      </div>
      <footer class="pageFooter">
        <p>© {{ new Date().getFullYear() }} Coda Bot · 保留所有权利。</p>
      </footer>
    </section>
    <div class="artPanel" aria-hidden="true">
      <bg class="artBg" />
      <div class="artBrand">
        <span class="artLogo"><brandLogo draw /></span>
      </div>
    </div>
  </main>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { localDirectorySupported } from "@/lib/browserCapabilities";
import { clearFailureNotice, isRemoteTransitioning, message, onSessionNotice, readFailureNotice, startLogin } from "@/lib/webSession";
import brandLogo from "@/components/brandLogo.vue";
import bg from "@/pages/hello/bg.vue";

const props = defineProps<{ failure?: string }>();
const busy = ref(false);
const error = ref(props.failure || readFailureNotice());
const sessionBusy = ref(isRemoteTransitioning());
const stopSessionNotice = onSessionNotice(() => { sessionBusy.value = isRemoteTransitioning(); });
onBeforeUnmount(stopSessionNotice);

// 只有用户关闭提示才清掉跨重载保留的恢复提示。
function dismissError() {
  error.value = "";
  clearFailureNotice();
}

function submit() {
  if (busy.value || sessionBusy.value) return;
  error.value = "";
  try {
    // 账号类型在统一身份中心选择，这里只发起跳转。
    startLogin("coda");
    busy.value = true;
  } catch (cause) {
    error.value = message(cause);
  }
}
</script>

<style lang="scss" scoped>
// 版式：左侧登录，右侧字符潮汐。
.webLogin {
  display: grid;
  grid-template-columns: 1fr 1fr;
  min-height: 100dvh;
  padding: var(--uiSpace8);
  color: var(--uiTextPrimary);
  background: var(--uiBgSurface);

  .loginPanel {
    display: grid;
    grid-template-rows: 1fr auto 1fr;
    justify-items: center;
    gap: var(--uiSpace32);
    min-width: 0;
    padding: var(--uiSpace48) clamp(24px, 4.4vw, 64px);

    .loginContent {
      grid-row: 2;
      display: grid;
      gap: var(--uiSpace16);
      width: 100%;
      max-width: 420px;

      .brand { margin: 0; font-weight: 600; letter-spacing: 0.08em; color: var(--uiTextSecondary); }
      h1 { margin: 0; font-size: var(--uiFontDisplay); font-weight: 600; line-height: var(--uiLineDisplay); }
    }

    .loginForm {
      display: grid;
      gap: var(--uiSpace16);

      .submitButton { width: 100%; min-height: 44px; }
    }

    .pageFooter {
      grid-row: 3;
      align-self: end;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      p { margin: var(--uiSpace8) 0 0; }
    }
  }

  .artPanel {
    position: relative;
    min-width: 0;
    display: flex;
    align-items: flex-start;
    justify-content: flex-end;
    padding: var(--uiSpace24);
    border-radius: var(--uiRadiusLg);
    overflow: hidden;
    background: var(--uiFillSubtle);

    .artBg { z-index: 0; }

    .artBrand {
      position: relative;
      z-index: 1;
      color: var(--uiTextPrimary);

      .artLogo { display: block; width: clamp(140px, 16vw, 208px); }
    }
  }

  @media (max-width: 700px) {
    grid-template-columns: 1fr;

    .loginPanel { padding: var(--uiSpace32) var(--uiSpace20); }
    .artPanel { display: none; }
  }
}
</style>

<template>
  <main class="authPage">
    <section class="authCard" aria-labelledby="workbenchLoginTitle">
      <p class="brand">Coda Bot</p>
      <h1 id="workbenchLoginTitle">登录在线创作</h1>
      <p v-if="sessionBusy" role="status" class="noticeBox">账号正在其他标签页操作，完成后再试</p>
      <p v-if="error" role="alert" class="errorBox">{{ error }}</p>
      <form @submit.prevent="startOidcLogin">
        <button type="submit" class="primaryButton" :disabled="busy || sessionBusy" :aria-busy="busy">
          {{ busy ? "正在跳转…" : "登录" }}
        </button>
      </form>
    </section>
  </main>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { createLoginNonce, isRemoteTransitioning, message, onSessionNotice } from "./api";

const busy = ref(false);
const error = ref("");
const sessionBusy = ref(isRemoteTransitioning());

function startOidcLogin() {
  if (busy.value || sessionBusy.value) return;
  error.value = "";
  let loginNonce: string;
  try {
    loginNonce = createLoginNonce();
  } catch (cause) {
    error.value = message(cause);
    return;
  }
  busy.value = true;
  const target = new URL("/api/cloud/auth/login", window.location.origin);
  target.searchParams.set("login_nonce", loginNonce);
  // 账号类型在统一身份中心选择，这里只发起跳转。
  target.searchParams.set("tenant_hint", "coda");
  window.location.assign(target.toString());
}

const stopSessionNotice = onSessionNotice(() => {
  sessionBusy.value = isRemoteTransitioning();
});

onBeforeUnmount(stopSessionNotice);
</script>

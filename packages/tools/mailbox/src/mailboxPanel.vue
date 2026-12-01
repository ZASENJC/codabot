<template>
  <section class="mailboxPanel" :aria-busy="busy">
    <p v-if="disabled && !status">请在本机桌面插件设置中管理邮箱。</p>
    <template v-else>
      <p v-if="status?.address || status?.detached" role="status">
        {{ status.detached ? "原主会话已不存在，请断开后重新绑定。" : status.address }}
        <span v-if="status.expired"> · 授权已失效，请断开后重新连接。</span>
      </p>
      <p v-if="status?.rule">新邮件提醒 · {{ ruleLabel }}</p>
      <el-button v-if="status?.address || status?.detached" :disabled="disabled || busy" @click="run('disconnect')">断开邮箱</el-button>
      <template v-else-if="status?.pending">
        <p role="status">请在系统浏览器中完成授权。</p>
        <el-button :disabled="disabled || busy" @click="run('cancel')">取消连接</el-button>
      </template>
      <template v-else-if="status">
        <el-button v-for="provider in status.providers" :key="provider" :disabled="disabled || busy" @click="run('connect', provider)">
          连接 {{ provider === "outlook" ? "Outlook" : "Gmail" }}
        </el-button>
        <p v-if="!status.providers.length">当前桌面版本尚未配置邮箱授权应用。</p>
      </template>
      <p v-if="error || status?.error" role="alert">{{ error || status?.error }}</p>
      <el-button v-if="error" :disabled="disabled || busy" @click="run('status')">重新检查</el-button>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { ElButton } from "element-plus";
import type { MailState, Provider } from "./mailTypes";

type Status = { address?: string; detached?: boolean; expired?: boolean; rule?: MailState["rule"]; pending: boolean; providers: Provider[]; error?: string };
const props = defineProps<{ disabled: boolean; modelValue: Record<string, unknown>; callAction: (action: string, input?: Record<string, unknown>) => Promise<unknown> }>();
const status = ref<Status>();
const error = ref("");
const busy = ref(false);
const ruleLabel = computed(() => {
  const rule = status.value?.rule;
  if (!rule || rule.kind === "off") return "已关闭";
  if (rule.kind === "all") return "所有来信";
  return `${{ sender: "发件人", domain: "发件域名", subject: "主题包含" }[rule.kind]} ${rule.value}`;
});
let timer: ReturnType<typeof setTimeout> | undefined;
let closed = false;
async function run(action: string, provider?: Provider) {
  if (props.disabled || busy.value || closed) return;
  clearTimeout(timer);
  busy.value = true;
  error.value = "";
  try {
    if (action !== "status") {
      const result = await props.callAction(action, provider ? { provider } : {}) as { url?: string };
      if (action === "connect" && !closed && result.url) {
        const url = new URL(result.url);
        if (!["https://accounts.google.com", "https://login.microsoftonline.com"].includes(url.origin)) throw new Error("邮箱授权地址无效");
        window.open(url.href, "_blank", "noopener,noreferrer");
      }
    }
    status.value = await props.callAction("status") as Status;
    if (!closed && status.value.pending) timer = setTimeout(() => void run("status"), 2000);
  } catch (cause) { error.value = cause instanceof Error ? cause.message : "读取邮箱状态失败"; }
  finally { busy.value = false; }
}
onMounted(() => void run("status"));
onBeforeUnmount(() => { closed = true; clearTimeout(timer); });
</script>

<style scoped>
.mailboxPanel { display: grid; justify-items: start; gap: var(--uiSpace12); }
.mailboxPanel p, .mailboxPanel .el-button { margin: 0; }
</style>

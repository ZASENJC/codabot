<template>
  <section class="mailboxPanel" :aria-busy="busy">
    <inlineAlert v-if="disabled && !status" type="info" showIcon title="请在本机桌面插件设置中管理邮箱。" />
    <template v-else>
      <div v-if="status?.address || status?.detached" class="mailboxStatusRow" role="status">
        <div class="mailboxStatusText">
          <strong>{{ status.detached ? "原主会话已不存在，请断开后重新绑定。" : status.address }}</strong>
          <span v-if="status.expired" class="expiredHint">授权已失效，请断开后重新连接。</span>
          <span v-else-if="status.rule" class="ruleHint">新邮件提醒 · {{ ruleLabel }}</span>
        </div>
        <actionButton variant="danger" size="medium" compactTouch :loading="busy" :disabled="disabled || busy" @click="run('disconnect')">
          断开邮箱
        </actionButton>
      </div>
      <template v-else-if="status?.pending">
        <inlineAlert type="info" showIcon title="请在系统浏览器中完成授权。" />
        <div class="mailboxActions">
          <actionButton variant="secondary" size="medium" compactTouch :disabled="disabled || busy" @click="run('cancel')">取消连接</actionButton>
        </div>
      </template>
      <template v-else-if="status">
        <div v-if="status.providers.length" class="mailboxActions">
          <actionButton
            v-for="provider in status.providers"
            :key="provider"
            variant="ink"
            size="medium"
            compactTouch
            :loading="busy"
            :disabled="disabled || busy"
            @click="run('connect', provider)">
            连接 {{ provider === "outlook" ? "Outlook" : "Gmail" }}
          </actionButton>
        </div>
        <p v-else class="ruleHint">当前桌面版本尚未配置邮箱授权应用。</p>
      </template>
      <inlineAlert v-if="error || status?.error" :title="error || status?.error || ''" type="error" showIcon />
      <div v-if="error" class="mailboxActions">
        <actionButton variant="secondary" size="medium" compactTouch :disabled="disabled || busy" @click="run('status')">重新检查</actionButton>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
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

<style scoped lang="scss">
.mailboxPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;

  .mailboxStatusRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
  }

  .mailboxStatusText {
    display: flex;
    flex: 1 1 200px;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;

    strong {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);
      overflow-wrap: anywhere;
    }
  }

  .expiredHint {
    color: var(--uiWarningText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .ruleHint {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .mailboxActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }
}
</style>

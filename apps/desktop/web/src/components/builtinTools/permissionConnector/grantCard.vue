<template>
  <div class="grantCard" role="group" :aria-label="`${args.source} 请求授权`">
    <div class="grantHeader">
      <icon-shield-check class="grantIcon" :size="16" aria-hidden="true" />
      <span class="grantText">{{ args.source }} 要用「{{ args.label }}」，在等你批准</span>
    </div>
    <pendingItem v-if="item" :item="item" :busy="busy" @resolve="resolve" />
    <span v-else class="grantState" role="status">{{ loadError || (loaded ? "这个请求已过期或已清理，可以在插件设置的权限连接器里查看" : "正在读取请求…") }}</span>
    <span v-if="error" class="grantError" role="alert">{{ error }}</span>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { IconShieldCheck } from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import pendingItem from "./pendingItem.vue";
import { permissionAction, type PendingView, type ResolveChoice } from "./grantTypes";

// Coda 主会话里的权限连接器待批卡（customType codaGrantRequest）：卡片只带编号，详情与结果按编号查询。
const { tool } = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();
const args = computed(() => {
  const raw = (tool.args && typeof tool.args === "object" ? tool.args : {}) as Record<string, unknown>;
  const text = (key: string) => (typeof raw[key] === "string" ? raw[key] as string : "");
  return { requestId: text("requestId"), source: text("source") || "IM", label: text("label") || "工具" };
});
const item = ref<PendingView | null>();
const loaded = ref(false);
const loadError = ref("");
const error = ref("");
const busy = ref<string>();
let timer: ReturnType<typeof setTimeout> | undefined;
let closed = false;

async function load() {
  if (closed || !args.value.requestId) return;
  try {
    const result = await permissionAction<{ pending: PendingView | null; enabled: boolean }>("pending", { id: args.value.requestId });
    if (closed) return;
    item.value = result.pending;
    loadError.value = result.enabled ? "" : "权限连接器已停用";
  } catch (cause) {
    loadError.value = cause instanceof Error ? cause.message : "读取请求失败";
  } finally {
    loaded.value = true;
  }
  // 批准后续跑的结果稍后写回：处理后的一分钟内继续刷新。
  const settledAt = item.value?.resolvedAt ?? 0;
  if (!closed && item.value && (item.value.status === "pending" || (Date.now() - settledAt < 60_000 && !item.value.note))) {
    timer = setTimeout(() => void load(), 5000);
  }
}

async function resolve(choice: ResolveChoice) {
  if (!item.value || busy.value) return;
  busy.value = `${choice.decision}:${choice.scope ?? ""}`;
  error.value = "";
  try {
    const result = await permissionAction<{ pending: PendingView }>("resolve", { id: item.value.id, decision: choice.decision, ...(choice.scope ? { scope: choice.scope } : {}) });
    item.value = result.pending;
    clearTimeout(timer);
    timer = setTimeout(() => void load(), 3000);
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : "处理请求失败";
  } finally {
    busy.value = undefined;
  }
}

onMounted(() => void load());
onBeforeUnmount(() => { closed = true; clearTimeout(timer); });
</script>

<style scoped lang="scss">
.grantCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin-bottom: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .grantHeader {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    .grantIcon {
      flex-shrink: 0;
      margin-top: 2px;
      color: var(--uiTextSecondary);
    }

    .grantText { overflow-wrap: anywhere; }
  }

  .grantState {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }

  .grantError {
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
  }
}
</style>

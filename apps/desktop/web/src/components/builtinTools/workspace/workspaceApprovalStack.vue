<template>
  <!-- 挂到 body：无论当前在 Coda、Work 还是其他模块页面，外部 Agent 的协作空间授权卡都在右下角弹出。 -->
  <Teleport to="body">
    <section v-if="approvals.length" class="approvalStack" aria-label="协作空间待授权操作" aria-live="polite">
      <article
        v-for="item in visible"
        :key="item.approvalId"
        class="approvalCard"
        role="alertdialog"
        :aria-labelledby="`workspaceApproval-${item.approvalId}`">
        <header class="cardHead">
          <icon-shield-check :size="16" aria-hidden="true" />
          <strong :id="`workspaceApproval-${item.approvalId}`">{{ item.title }}</strong>
          <span class="cardSource" :title="item.source">{{ item.source }}</span>
        </header>
        <p class="cardQuestion">{{ item.question }}</p>
        <button type="button" class="argsToggle" :aria-expanded="Boolean(expanded[item.approvalId])" @click="toggle(item.approvalId)">
          <icon-chevron-right :size="13" class="chevron" :class="{ open: expanded[item.approvalId] }" aria-hidden="true" />
          {{ item.toolName }} 参数
        </button>
        <pre v-if="expanded[item.approvalId]" class="argsBody" dir="ltr">{{ formatArgs(item.toolArgs) }}</pre>
        <p v-if="errors[item.approvalId]" class="cardError" role="alert">{{ errors[item.approvalId] }}</p>
        <div class="cardActions">
          <actionButton
            v-for="(option, index) in item.options"
            :key="option"
            size="small"
            :variant="index === 0 ? 'ink' : 'secondary'"
            :disabled="Boolean(answering[item.approvalId])"
            @click="answer(item.approvalId, option)">
            {{ option }}
          </actionButton>
        </div>
      </article>
      <p v-if="hidden" class="moreNote">还有 {{ hidden }} 项待处理，先处理上面的</p>
    </section>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from "vue";
import { IconChevronRight, IconShieldCheck } from "@tabler/icons-vue";
import type { WorkspaceToolkitApproval, WorkspaceToolkitEvent } from "@coda/contracts/workspace";
import actionButton from "@/components/ui/actionButton.vue";
import { notifyAttention } from "@/lib/notifications";

// 协作空间外部授权收件箱（设计 workWorkspaceToolkitDesign §4）：本机 MCP、外部 Agent 授权与 agy 会话调用
// 删除、历史覆盖恢复、公开分享、开启调研、CSV 导入与本机文件上传时，主人授权卡只在这里作答。
// 订阅事件流即表示主人在线；断开后后端对外部询问直接回 OWNER_UNAVAILABLE，这里按退避自动重连。
const headers = { "x-coda-workspace": "1" };
const approvals = ref<WorkspaceToolkitApproval[]>([]);
const answering = reactive<Record<string, boolean>>({});
const errors = reactive<Record<string, string>>({});
const expanded = reactive<Record<string, boolean>>({});

const maxVisible = 3;
const visible = computed(() => approvals.value.slice(0, maxVisible));
const hidden = computed(() => Math.max(0, approvals.value.length - maxVisible));

let controller: AbortController | undefined;
let retryTimer: ReturnType<typeof setTimeout> | undefined;
let retryDelay = 2000;
let disposed = false;

function remove(approvalId: string) {
  approvals.value = approvals.value.filter(item => item.approvalId !== approvalId);
  delete answering[approvalId];
  delete errors[approvalId];
  delete expanded[approvalId];
}

function handleEvent(event: WorkspaceToolkitEvent) {
  if (event.type === "snapshot") {
    approvals.value = [...event.approvals].sort((a, b) => a.createdAt - b.createdAt);
  } else if (event.type === "approval") {
    if (!approvals.value.some(item => item.approvalId === event.approval.approvalId)) {
      approvals.value = [...approvals.value, event.approval].sort((a, b) => a.createdAt - b.createdAt);
      notifyAttention({
        kind: "approval",
        title: "协作空间请求授权",
        body: event.approval.title,
        dedupeKey: `ws:${event.approval.approvalId}`,
      });
    }
  } else if (event.type === "approvalResolved") {
    remove(event.approvalId);
  }
}

function scheduleRetry() {
  if (disposed) return;
  retryTimer = setTimeout(() => void connect(), retryDelay);
  retryDelay = Math.min(retryDelay * 2, 30_000);
}

async function connect() {
  if (disposed) return;
  controller = new AbortController();
  try {
    const response = await fetch("/api/workspace/toolkit/events", { headers, signal: controller.signal });
    // Work 模块未下载（409）或当前不是本机桌面（403）：不再订阅，下次启动重试。
    if (response.status === 403 || response.status === 409) return;
    if (!response.ok || !response.body) throw new Error(`HTTP ${response.status}`);
    retryDelay = 2000;
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      let boundary = buffer.indexOf("\n\n");
      while (boundary >= 0) {
        const frame = buffer.slice(0, boundary);
        buffer = buffer.slice(boundary + 2);
        const data = frame.split("\n").filter(line => line.startsWith("data: ")).map(line => line.slice(6)).join("\n");
        if (data) {
          try {
            handleEvent(JSON.parse(data) as WorkspaceToolkitEvent);
          } catch {
            // 忽略无法解析的帧。
          }
        }
        boundary = buffer.indexOf("\n\n");
      }
    }
  } catch {
    if (disposed) return;
  }
  // 连接断开：待批卡片由后端撤下，重连后以快照为准。
  approvals.value = [];
  scheduleRetry();
}

async function answer(approvalId: string, choice: string) {
  if (answering[approvalId]) return;
  answering[approvalId] = true;
  try {
    const response = await fetch("/api/workspace/toolkit/approvals/answer", {
      method: "POST",
      headers: { ...headers, "Content-Type": "application/json" },
      body: JSON.stringify({ approvalId, choice }),
    });
    const body = await response.json().catch(() => ({})) as { message?: string };
    if (!response.ok) throw new Error(body.message || "提交失败，请重试");
    remove(approvalId);
  } catch (error) {
    answering[approvalId] = false;
    errors[approvalId] = error instanceof Error ? error.message : "提交失败，请重试";
  }
}

function toggle(approvalId: string) {
  expanded[approvalId] = !expanded[approvalId];
}

function formatArgs(args: unknown) {
  if (typeof args === "string") return args;
  try {
    return JSON.stringify(args, null, 2);
  } catch {
    return String(args);
  }
}

onMounted(() => void connect());
onBeforeUnmount(() => {
  disposed = true;
  if (retryTimer) clearTimeout(retryTimer);
  controller?.abort();
});
</script>

<style scoped lang="scss">
.approvalStack {
  position: fixed;
  right: var(--uiSpace16);
  bottom: var(--uiSpace16);
  // 在 body 下要压过 Coda 页、模块切换与 Work 悬浮 Agent 这些模式层。
  z-index: calc(var(--uiZModeOverlay) + 1);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  width: min(380px, calc(100vw - 32px));
  max-height: calc(100vh - 96px);
  overflow-y: auto;
}

.approvalCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border: 1px solid var(--uiBorderDefault);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
}

.cardHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  font-size: var(--uiFontLabel);

  svg {
    flex-shrink: 0;
    color: var(--uiBrandText);
  }

  strong {
    flex-shrink: 0;
  }
}

.cardSource {
  margin-left: auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
}

.cardQuestion {
  margin: 0;
  font-size: var(--uiFontBodySm);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.argsToggle {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  align-self: flex-start;
  padding: 0;
  border: 0;
  background: none;
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover {
    color: var(--uiTextPrimary);
  }

  .chevron {
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &.open {
      transform: rotate(90deg);
    }
  }
}

.argsBody {
  margin: 0;
  max-height: 220px;
  overflow: auto;
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgSurface);
  font-family: var(--uiFontMono);
  font-size: 11.5px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.cardError {
  margin: 0;
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
}

.cardActions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.moreNote {
  margin: 0;
  padding: 0 var(--uiSpace4);
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
}
</style>

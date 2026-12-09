<template>
  <div class="pendingItem" :data-status="item.status">
    <div class="pendingHead">
      <span class="pendingTitle">{{ item.label }}</span>
      <span class="pendingSource">{{ item.sourceTitle }} · {{ formatTime(item.createdAt) }}</span>
    </div>
    <p class="pendingReason">{{ item.reason }}</p>
    <p v-if="item.source.kind === 'connector' && item.source.text" class="pendingQuote">“{{ item.source.text }}”</p>
    <details v-if="item.preview" class="pendingDetails">
      <summary>查看要执行的内容</summary>
      <pre tabindex="0" aria-label="要执行的内容">{{ item.preview }}</pre>
    </details>
    <div v-if="item.status === 'pending'" class="pendingActions">
      <actionButton
        v-for="choice in choices"
        :key="`${choice.decision}:${choice.scope ?? ''}`"
        size="small"
        :variant="choice.decision === 'once' ? 'ink' : 'secondary'"
        :loading="busy === choiceKey(choice)"
        :disabled="disabled || !!busy"
        @click="emit('resolve', choice)">
        {{ choice.label }}
      </actionButton>
    </div>
    <p v-if="item.status === 'pending' && riskHint" class="pendingHint">{{ riskHint }}</p>
    <span v-else-if="item.status !== 'pending'" class="pendingState" role="status">{{ statusText(item) }}</span>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import actionButton from "@/components/ui/actionButton.vue";
import { connectorName, formatTime, resolveChoices, statusText, type PendingView, type ResolveChoice } from "./grantTypes";

const { item, busy, disabled } = defineProps<{ item: PendingView; busy?: string; disabled?: boolean }>();
const emit = defineEmits<{ resolve: [choice: ResolveChoice] }>();
const choices = computed(() => resolveChoices(item));
// 「都允许」放开的是整个工具：命令与外部 MCP 一类附一句后果说明。
const riskHint = computed(() => {
  if (!choices.value.some(choice => choice.decision === "tool")) return "";
  if (item.source.kind !== "connector") return "";
  const place = connectorName(item.source.connector);
  if (item.tool === "bash" || item.tool === "vpsExec") return `选「以后在 ${place} 上都允许」后，你在 ${place} 里让 Coda 运行任何命令都不再停下等批准（硬性禁止的命令仍不执行）。`;
  if (item.tool.startsWith("mcp_")) return `选「以后在 ${place} 上都允许」后，你在 ${place} 里让 Coda 调用这个外部 MCP 工具都不再停下等批准。`;
  return "";
});

function choiceKey(choice: ResolveChoice) {
  return `${choice.decision}:${choice.scope ?? ""}`;
}
</script>

<style scoped lang="scss">
.pendingItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;

  .pendingHead {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--uiSpace4) var(--uiSpace8);
  }

  .pendingTitle {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
  }

  .pendingSource,
  .pendingState {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .pendingHint {
    margin: 0;
    color: var(--uiWarningText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .pendingReason,
  .pendingQuote {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    overflow-wrap: anywhere;
  }

  .pendingDetails {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);

    summary {
      width: fit-content;
      padding: 2px var(--uiSpace6);
      margin-inline: calc(var(--uiSpace6) * -1);
      cursor: pointer;
      border-radius: var(--uiRadiusSm);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillDefault); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    }

    pre {
      max-height: 200px;
      margin: var(--uiSpace4) 0 0;
      padding: var(--uiSpace8);
      overflow: auto;
      overscroll-behavior: contain;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }
  }

  .pendingActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }
}
</style>

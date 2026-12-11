<template>
  <popoverPanel
    ref="popoverRef"
    v-model:visible="visible"
    :disabled="disabled"
    :trigger="touchInput ? 'click' : 'hover'"
    placement="top-end"
    :width="280"
    :offset="10"
    popperClass="agentContextPopover"
    panelLabel="上下文用量">
    <template #reference>
      <actionButton ref="buttonRef" class="contextButton" iconOnly compactTouch :disabled="disabled" :aria-label="usage?.tokens == null ? '查看上下文用量，暂无数据' : `查看上下文用量，已使用 ${contextPercent.toFixed(1)}%`" title="查看上下文用量" @pointerdown="touchInput && $event.preventDefault()">
        <progressBar type="circle" :width="15" :strokeWidth="1.5" :percentage="Math.min(100, contextPercent)" :color="contextColor" :showText="false" aria-hidden="true" />
      </actionButton>
    </template>
    <div class="contextUsage">
      <div class="contextHeader"><span>上下文用量</span><span class="contextHint">估算</span></div>
      <template v-if="usage?.tokens != null">
        <div class="contextTokens">
          <span>{{ usage.tokens.toLocaleString() }} / {{ contextWindow.toLocaleString() }} tok</span>
          <span>{{ contextPercent.toFixed(1) }}%</span>
        </div>
        <progressBar :percentage="Math.min(100, contextPercent)" :color="contextColor" :showText="false" aria-label="上下文用量" />
      </template>
      <span v-else class="contextHint">{{ usage ? "等待下一次回复更新用量" : "尚无用量数据" }}</span>
      <div v-if="stats" class="contextStats">
        <div class="contextHeader">对话累计用量</div>
        <div class="contextTokens"><span>输入</span><span>{{ inputTokens.toLocaleString() }} tok</span></div>
        <div class="contextTokens"><span>输出</span><span>{{ stats.tokens.output.toLocaleString() }} tok</span></div>
        <div v-if="inputTokens > 0" class="contextTokens"><span>缓存命中</span><span>{{ (stats.tokens.cacheRead / inputTokens * 100).toFixed(1) }}%</span></div>
        <div v-if="stats.tokensPerSecond !== undefined" class="contextTokens"><span>生成速度</span><span>{{ stats.tokensPerSecond.toFixed(1) }} tok/s</span></div>
      </div>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { AgentContext, AgentStats } from "@coda/contracts/agent/types";
import { touchInput } from "@/lib/viewport";
import actionButton from "@/components/ui/actionButton.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import progressBar from "@/components/ui/progressBar.vue";

const props = defineProps<{ usage?: AgentContext; stats?: AgentStats; contextWindow: number; disabled: boolean }>();
const visible = defineModel<boolean>("visible", { default: false });
const popoverRef = ref<InstanceType<typeof popoverPanel>>();
function syncPopper() {
  if (visible.value) popoverRef.value?.updatePosition();
}
onMounted(() => window.addEventListener("coda:viewport-resize", syncPopper));
// 分屏时拖动分隔条不发 coda:viewport-resize：弹层打开期间观察所在输入区的尺寸，随之重新定位。
const buttonRef = ref<InstanceType<typeof actionButton>>();
let inputObserver: ResizeObserver | undefined;
watch(visible, open => {
  inputObserver?.disconnect();
  inputObserver = undefined;
  const element: unknown = buttonRef.value?.$el;
  if (!open || !(element instanceof Element) || typeof ResizeObserver === "undefined") return;
  const target = element.closest(".messageInput") ?? element.parentElement;
  if (!target) return;
  inputObserver = new ResizeObserver(syncPopper);
  inputObserver.observe(target);
});
onBeforeUnmount(() => {
  window.removeEventListener("coda:viewport-resize", syncPopper);
  inputObserver?.disconnect();
});
const contextPercent = computed(() => (props.usage?.tokens ?? 0) / props.contextWindow * 100);
const contextColor = computed(() => contextPercent.value >= 90 ? "var(--uiDangerIcon)" : contextPercent.value >= 75 ? "var(--uiWarningIcon)" : "var(--uiBrand)");
const inputTokens = computed(() => props.stats ? props.stats.tokens.input + props.stats.tokens.cacheRead + props.stats.tokens.cacheWrite : 0);
</script>

<style lang="scss">
.agentContextPopover {
  .contextUsage {
    display: flex;
    flex-direction: column;
    gap: 12px;

    .contextStats {
      display: flex;
      flex-direction: column;
      gap: 8px;
    }

    .contextHeader,
    .contextTokens {
      display: flex;
      justify-content: space-between;
      gap: 8px;
    }

    .contextHeader {
      color: var(--uiTextPrimary);
    }

    .contextTokens {
      font-size: 12px;
      font-variant-numeric: tabular-nums;
    }

    .contextHint {
      color: var(--uiTextSecondary);
      font-size: 12px;
    }
  }
}
</style>

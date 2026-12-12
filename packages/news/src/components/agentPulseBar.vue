<template>
  <div v-if="primaryItem" class="agentPulseBar" :class="{ compact }" role="region" aria-label="Agent 脉搏">
    <button
      type="button"
      class="pulseChip"
      :class="[primaryItem.status, { fading: isFading(primaryItem) }]"
      :title="primaryTitle"
      @click="jump(primaryItem)">
      <span class="pulseIndicator" aria-hidden="true">
        <icon-alert-triangle v-if="primaryItem.status === 'waitingApproval'" :size="14" />
        <component :is="thinkingOrb" v-else-if="primaryItem.status === 'running' && thinkingOrb" />
        <span v-else-if="primaryItem.status === 'running'" class="runningDot" />
        <icon-check v-else :size="14" />
      </span>
      <span class="pulseSource">{{ sourceLabel(primaryItem.source) }}</span>
      <span class="pulseTitle">{{ primaryItem.projectName || primaryItem.title }}</span>
      <span v-if="primaryItem.status === 'waitingApproval'" class="pulseBadge">待审批</span>
      <span v-else-if="primaryItem.status === 'running'" class="pulseTimer">{{ elapsedText(primaryItem) }}</span>
      <span v-else class="pulseBadge">{{ settledLabel(primaryItem) }}</span>
    </button>

    <component
      :is="popoverPanel"
      popperClass="newsDrawerOverlay"
      v-if="extraCount > 0"
      v-model:visible="moreOpen"
      placement="bottom-end"
      :width="320"
      panelLabel="全部活跃 Agent">
      <template #reference>
        <button type="button" class="pulseMoreBtn" :aria-label="`查看全部 ${visibleItems.length} 个 Agent 状态`">
          +{{ extraCount }}
        </button>
      </template>
      <div class="pulseList">
        <button
          v-for="item in visibleItems"
          :key="item.id"
          type="button"
          class="pulseListRow"
          :class="[item.status, { fading: isFading(item) }]"
          @click="jumpFromList(item)">
          <span class="pulseRowIcon" aria-hidden="true">
            <icon-alert-triangle v-if="item.status === 'waitingApproval'" :size="14" />
            <component :is="thinkingOrb" v-else-if="item.status === 'running' && thinkingOrb" />
            <span v-else-if="item.status === 'running'" class="runningDot" />
            <icon-check v-else :size="14" />
          </span>
          <span class="pulseRowMain">
            <span class="pulseRowTitle">{{ item.projectName || item.title }}</span>
            <span class="pulseRowMeta">{{ sourceLabel(item.source) }} · {{ item.detail || item.title }}</span>
          </span>
          <span class="pulseRowRight">
            <template v-if="item.status === 'waitingApproval'">待审批</template>
            <template v-else-if="item.status === 'running'">{{ elapsedText(item) }}</template>
            <template v-else>{{ settledLabel(item) }}</template>
          </span>
        </button>
      </div>
    </component>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconAlertTriangle, IconCheck } from "@tabler/icons-vue";
import type { NewsPulseItem, NewsPulseSource, NewsPulseStatus } from "@coda/contracts/news";
import { useNewsHost } from "../host";
import { useNewsStore } from "../store";

const props = withDefaults(defineProps<{ compact?: boolean }>(), { compact: false });

const host = useNewsHost();
const store = useNewsStore();
const popoverPanel = host.components.popoverPanel;
const thinkingOrb = host.components.thinkingOrb;

const moreOpen = ref(false);
const nowMs = ref(Date.now());
let tickTimer: ReturnType<typeof setInterval> | undefined;

const settledFadeMs = 15_000;
const settledSoftFadeMs = 12_000;

const statusPriority: Record<NewsPulseStatus, number> = {
  waitingApproval: 0,
  running: 1,
  settled: 2,
};

function normalizeDir(dir?: string): string {
  return dir ? dir.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase() : "";
}

const visibleItems = computed<NewsPulseItem[]>(() => {
  const items = store.state.pulse?.items ?? [];
  const inHarness = host.appMode.value === "harness";
  const activeDir = normalizeDir(host.activeHarnessDirectory?.value);
  const currentNow = nowMs.value;

  return items
    .filter(item => {
      if (inHarness && activeDir && item.status === "running" && normalizeDir(item.directory) === activeDir) {
        return false;
      }
      if (item.status === "settled" && currentNow - item.updatedAt >= settledFadeMs) {
        return false;
      }
      return true;
    })
    .slice()
    .sort((left, right) => {
      const rankDiff = statusPriority[left.status] - statusPriority[right.status];
      if (rankDiff !== 0) return rankDiff;
      return right.updatedAt - left.updatedAt;
    });
});

const primaryItem = computed(() => visibleItems.value[0]);
const extraCount = computed(() => Math.max(0, visibleItems.value.length - 1));
const hasClockItems = computed(() => visibleItems.value.some(item => item.status === "running" || item.status === "settled"));

function isFading(item: NewsPulseItem): boolean {
  return item.status === "settled" && nowMs.value - item.updatedAt >= settledSoftFadeMs;
}

const primaryTitle = computed(() => {
  const item = primaryItem.value;
  if (!item) return "";
  return `${sourceLabel(item.source)} · ${item.title}${item.detail ? ` — ${item.detail}` : ""}`;
});

function sourceLabel(source: NewsPulseSource): string {
  switch (source) {
    case "codacli": return "Harness";
    case "acp": return "ACP";
    case "remote": return "远程";
    case "bot": return "Coda";
  }
}

function settledLabel(item: NewsPulseItem): string {
  if (item.settledOutcome === "error") return "已失败";
  if (item.settledOutcome === "cancelled") return "已取消";
  return "刚完成";
}

function elapsedText(item: NewsPulseItem): string {
  const base = item.startedAt ?? item.updatedAt;
  const seconds = Math.max(0, Math.floor((nowMs.value - base) / 1000));
  const mins = String(Math.floor(seconds / 60)).padStart(2, "0");
  const secs = String(seconds % 60).padStart(2, "0");
  return `${mins}:${secs}`;
}

function jump(item: NewsPulseItem) {
  void host.jumpToAgentTarget(item.target, item);
}

function jumpFromList(item: NewsPulseItem) {
  moreOpen.value = false;
  jump(item);
}

watch(() => store.state.pulse?.updatedAt, () => {
  nowMs.value = Date.now();
});

watch(hasClockItems, active => {
  if (active && !tickTimer) {
    nowMs.value = Date.now();
    tickTimer = setInterval(() => { nowMs.value = Date.now(); }, 1000);
  } else if (!active && tickTimer) {
    clearInterval(tickTimer);
    tickTimer = undefined;
  }
}, { immediate: true });

onMounted(() => {
  store.retainPulse();
});

onBeforeUnmount(() => {
  store.releasePulse();
  if (tickTimer) {
    clearInterval(tickTimer);
    tickTimer = undefined;
  }
});
</script>

<style scoped lang="scss">
.agentPulseBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;

  &.compact {
    width: 100%;
  }

  .pulseChip {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    flex: 1;
    min-width: 0;
    height: var(--uiControlSm);
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusFull);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    line-height: var(--uiLineLabel);
    text-align: left;
    cursor: pointer;
    transition: transform var(--uiDurationPress) var(--uiEaseStandard), opacity var(--uiDurationFast) var(--uiEaseStandard);

    &:active {
      transform: scale(0.985);
    }

    &.waitingApproval {
      background-color: var(--uiWarningTint);
      color: var(--uiWarningText);

      .pulseIndicator {
        color: var(--uiWarningIcon);
      }
    }

    &.running {
      background-color: var(--uiBrandContainer);
      color: var(--uiOnBrandContainer);
    }

    &.settled {
      background-color: var(--uiSuccessTint);
      color: var(--uiSuccessText);

      .pulseIndicator {
        color: var(--uiSuccessIcon);
      }

      &.fading {
        opacity: 0.45;
      }
    }

    &:focus-visible {
      outline: none;
      background-image: linear-gradient(var(--uiFocusPlate), var(--uiFocusPlate));
    }
  }

  .pulseIndicator {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .runningDot {
    width: 8px;
    height: 8px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
  }

  .pulseSource {
    flex-shrink: 0;
    font-weight: 600;
  }

  .pulseTitle {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pulseBadge,
  .pulseTimer {
    flex-shrink: 0;
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
    opacity: 0.9;
  }

  .pulseMoreBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    height: var(--uiControlSm);
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    cursor: pointer;

    &:hover {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }
}

.pulseList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.pulseListRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  padding: var(--uiSpace8) var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: transparent;
  color: var(--uiTextPrimary);
  text-align: left;
  cursor: pointer;
  transition: opacity var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard);

  &.settled.fading {
    opacity: 0.5;
  }

  &:hover {
    background: var(--uiFillSubtle);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .pulseRowIcon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  &.waitingApproval .pulseRowIcon {
    color: var(--uiWarningIcon);
  }

  &.settled .pulseRowIcon {
    color: var(--uiSuccessIcon);
  }

  .pulseRowMain {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }

  .pulseRowTitle {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--uiFontLabel);
    font-weight: 600;
  }

  .pulseRowMeta {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .pulseRowRight {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
  }
}

@media (prefers-reduced-motion: reduce) {
  .agentPulseBar .pulseChip,
  .pulseListRow {
    transition: none;
  }
}
</style>

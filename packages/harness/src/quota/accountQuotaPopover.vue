<template>
  <div class="accountQuotaWrap">
    <popoverPanel
      v-model:visible="popoverOpen"
      trigger="click"
      placement="bottom-end"
      :offset="6"
      :width="320"
      :popperStyle="{ padding: '10px' }"
      panelLabel="账号额度详情">
      <template #reference>
        <button
          type="button"
          class="quotaTriggerBtn"
          :class="{ open: popoverOpen, warn: triggerWarnDot }"
          :data-tone="pillSummary?.tone ?? 'idle'"
          :title="triggerTooltip"
          :aria-label="triggerAriaLabel">
          <component :is="spinnerIcon" v-if="isLoading" :size="12" class="quotaSpin" />
          <icon-gauge v-else :size="13" class="quotaGlyph" aria-hidden="true" />
          <span v-if="pillSummary" class="quotaPct tabularNums">{{ pillSummary.percent }}%</span>
          <span v-else class="quotaText">额度</span>
          <span v-if="triggerWarnDot && !isLoading" class="quotaDot" aria-hidden="true" />
        </button>
      </template>

      <div class="quotaPopoverBody">
        <div class="quotaHead">
          <div class="quotaHeadLeft">
            <span class="quotaSourceTitle" :title="sourceLabel">{{ sourceLabel }}</span>
            <span v-if="displayTier" class="quotaTierTag" :title="displayTier">{{ displayTier }}</span>
          </div>
          <button
            type="button"
            class="quotaRefreshBtn"
            :disabled="isLoading || !canFetch"
            :title="canFetch ? '刷新最新账号额度' : unavailableReason"
            aria-label="刷新最新账号额度"
            @click="refresh(true)">
            <icon-refresh :size="13" :class="{ quotaSpin: isLoading }" aria-hidden="true" />
          </button>
        </div>

        <div v-if="!canFetch" class="quotaNotice muted" role="status">
          <icon-info-circle :size="14" class="quotaNoticeIcon" aria-hidden="true" />
          <span>{{ unavailableReason }}</span>
        </div>

        <div v-else-if="isLoading && !currentQuota" class="quotaLoadingState" role="status">
          <component :is="spinnerIcon" :size="14" class="quotaSpin" />
          <span>{{ loadingHint }}</span>
        </div>

        <div v-else-if="currentError && !currentQuota" class="quotaNotice danger" role="alert">
          <icon-alert-triangle :size="14" class="quotaNoticeIcon" aria-hidden="true" />
          <span>{{ currentError }}</span>
        </div>

        <template v-else-if="currentQuota">
          <div v-if="currentError" class="quotaNotice danger" role="alert">
            <icon-alert-triangle :size="14" class="quotaNoticeIcon" aria-hidden="true" />
            <span>{{ currentError }}</span>
          </div>
          <div v-else-if="currentQuota.notice" class="quotaNotice warn" role="status">
            <icon-info-circle :size="14" class="quotaNoticeIcon" aria-hidden="true" />
            <span>{{ currentQuota.notice }}</span>
          </div>

          <div v-if="currentQuota.groups.length" class="quotaGroups">
            <section
              v-for="group in currentQuota.groups"
              :key="group.name"
              class="quotaGroup"
              :title="group.description || undefined">
              <div v-if="currentQuota.groups.length > 1 || group.name !== displayTier" class="quotaGroupHead">
                <span class="quotaGroupName" :title="formatGroupName(group.name)">{{ formatGroupName(group.name) }}</span>
              </div>
              <div class="quotaBucketList">
                <div
                  v-for="bucket in group.buckets"
                  :key="bucket.id"
                  class="quotaBucket"
                  :title="bucket.description || undefined">
                  <div class="quotaBucketRow">
                    <span class="quotaBucketName" :title="formatBucketName(bucket)">{{ formatBucketName(bucket) }}</span>
                    <span class="quotaBucketVal tabularNums" :data-tone="bucketTone(bucket)">
                      {{ bucketValueText(bucket) }}
                    </span>
                  </div>
                  <div class="quotaTrack" role="progressbar" :aria-valuenow="remainingPercentOf(bucket) ?? 0" aria-valuemin="0" aria-valuemax="100">
                    <div
                      class="quotaFill"
                      :data-tone="bucketTone(bucket)"
                      :style="{ width: `${bucket.disabled ? 0 : (remainingPercentOf(bucket) ?? 0)}%` }" />
                  </div>
                  <div v-if="bucketSubText(bucket)" class="quotaBucketSub">
                    {{ bucketSubText(bucket) }}
                  </div>
                </div>
              </div>
            </section>
          </div>

          <pre v-else-if="currentQuota.rawLines?.length" class="quotaRawBox">{{ currentQuota.rawLines.join("\n") }}</pre>
        </template>

        <div v-else class="quotaEmptyState">
          <span>点击右上角刷新查看当前账号额度</span>
        </div>

        <div class="quotaFoot">
          <span class="quotaFootTime tabularNums">{{ footTimeText }}</span>
          <span class="quotaFootMethod">{{ footMethodText }}</span>
        </div>
      </div>
    </popoverPanel>
  </div>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import { IconAlertTriangle, IconGauge, IconInfoCircle, IconRefresh } from "@tabler/icons-vue";
import type { HarnessAccountQuota, HarnessKernelId, HarnessQuotaBucket } from "@coda/contracts/harnessAcp";
import { createAcpApi } from "../acp/acpApi";
import type { CcStore } from "../cc/ccSession";
import { useHost } from "../host";
import { errorMessage, fetchHostUsage } from "../remote/remoteApi";
import {
  bucketTone,
  formatBucketName,
  formatFetchedAt,
  formatGroupName,
  formatResetLabel,
  primaryPillSummary,
  remainingPercentOf,
  usedPercentOf,
} from "./quotaFormat";

// 本机外部内核额度：agy 与 codex 均走各自 `/api/harness/acp/usage?vendor=`。
const agyApi = createAcpApi("agy");
const codexApi = createAcpApi("codex");

const props = defineProps<{
  kernel: Exclude<HarnessKernelId, "codacli" | "acp:dsh">;
  acpAvailable: boolean;
  acpAuthRequired: boolean;
  acpTier?: string;
  hostId?: string;
  hostAlias?: string;
  hostConnected: boolean;
  terminalId?: string;
  activeModel?: string;
  ccStore: CcStore;
}>();

const {
  components: { popoverPanel, spinnerIcon },
} = useHost();

const popoverOpen = ref(false);
const nowTick = ref(Date.now());
const staleThresholdMs = 60_000;

interface QuotaSlot {
  quota: HarnessAccountQuota | null;
  loading: boolean;
  error: string;
  seq: number;
}

const slots = reactive<Record<string, QuotaSlot>>({});

function ensureSlot(key: string): QuotaSlot {
  if (!slots[key]) {
    slots[key] = { quota: null, loading: false, error: "", seq: 0 };
  }
  return slots[key]!;
}

const targetKey = computed(() => {
  if (props.kernel === "acp:agy" || props.kernel === "acp:codex") return props.kernel;
  return `${props.kernel}:${props.hostId || ""}`;
});

const currentSlot = computed(() => slots[targetKey.value]);
const currentQuota = computed(() => currentSlot.value?.quota ?? null);
const isLoading = computed(() => Boolean(currentSlot.value?.loading));
const currentError = computed(() => currentSlot.value?.error ?? "");

const canFetch = computed(() => {
  if (props.kernel === "acp:agy" || props.kernel === "acp:codex") return props.acpAvailable && !props.acpAuthRequired;
  return Boolean(props.hostId) && props.hostConnected;
});

const unavailableReason = computed(() => {
  if (props.kernel === "acp:agy") {
    if (!props.acpAvailable) return "未检测到本机官方 Antigravity CLI（agy）";
    if (props.acpAuthRequired) return "尚未登录官方 Antigravity 账号，请先完成登录";
  }
  if (props.kernel === "acp:codex") {
    if (!props.acpAvailable) return "未检测到本机官方 Codex CLI（codex）";
    if (props.acpAuthRequired) return "尚未登录本机 Codex / ChatGPT 账号，请先完成登录";
  }
  if (!props.hostId) return "请先选择远程主机后再查看账号额度";
  if (!props.hostConnected) return `远程主机${props.hostAlias ? `（${props.hostAlias}）` : ""}未连接，连接后可查看额度`;
  return "";
});

const sourceLabel = computed(() => {
  if (props.kernel === "acp:agy") return "本机 Antigravity";
  if (props.kernel === "acp:codex") return "本机 Codex";
  const prefix = props.hostAlias ? `${props.hostAlias} · ` : "远程 · ";
  return props.kernel === "tui:agy" ? `${prefix}Antigravity` : `${prefix}Claude Code`;
});

const displayTier = computed(() => {
  if (currentQuota.value?.tier) return currentQuota.value.tier;
  if ((props.kernel === "acp:agy" || props.kernel === "acp:codex") && props.acpTier) return props.acpTier;
  return "";
});

const pillSummary = computed(() => primaryPillSummary(currentQuota.value, props.activeModel ?? ""));

const triggerWarnDot = computed(() => {
  if (!canFetch.value && (props.kernel === "acp:agy" || props.kernel === "acp:codex") && props.acpAuthRequired) return true;
  if (currentError.value) return true;
  if (!pillSummary.value && Boolean(currentQuota.value?.notice)) return true;
  return false;
});

const triggerTooltip = computed(() => {
  const base = `${sourceLabel.value}账号额度`;
  if (isLoading.value) return `${base}（正在查询…）`;
  if (pillSummary.value) {
    return `${base} · ${pillSummary.value.groupName} ${pillSummary.value.bucketName}剩余 ${pillSummary.value.percent}%（点击查看详情）`;
  }
  if (!canFetch.value && unavailableReason.value) return `${base} · ${unavailableReason.value}`;
  return `${base}（点击查看详情）`;
});

const triggerAriaLabel = computed(() => {
  if (pillSummary.value) return `${sourceLabel.value}账号额度，当前最紧窗口剩余 ${pillSummary.value.percent}%`;
  return `${sourceLabel.value}账号额度`;
});

const loadingHint = computed(() =>
  props.kernel === "tui:claudeCode"
    ? "正在经空闲终端 /usage 读取 Claude Code 额度…"
    : props.kernel === "acp:codex"
      ? "正在读取 Codex 账号额度…"
      : "正在读取 Antigravity 账号额度…",
);

const footMethodText = computed(() =>
  props.kernel === "tui:claudeCode"
    ? "经 /usage 读取"
    : props.kernel === "acp:codex"
      ? "经 codex rateLimits 读取"
      : "经 agy usage 读取",
);

const footTimeText = computed(() => {
  const fetchedAt = currentQuota.value?.fetchedAt;
  if (!fetchedAt) return canFetch.value ? "点击刷新获取最新额度" : "未连接";
  const base = formatFetchedAt(fetchedAt, nowTick.value);
  return currentQuota.value?.cached ? `${base} · 缓存` : base;
});

function bucketValueText(bucket: HarnessQuotaBucket): string {
  if (bucket.disabled) return "暂不可用";
  const rem = remainingPercentOf(bucket);
  if (rem === null) return "—";
  if (props.kernel === "tui:claudeCode") {
    const used = usedPercentOf(bucket);
    return used !== null ? `剩余 ${rem}%（已用 ${used}%）` : `剩余 ${rem}%`;
  }
  return `剩余 ${rem}%`;
}

function bucketSubText(bucket: HarnessQuotaBucket): string {
  const reset = formatResetLabel(bucket, nowTick.value);
  if (props.kernel === "tui:claudeCode") {
    const parts = [bucket.description, reset].filter(Boolean);
    return parts.join(" · ");
  }
  if (bucket.disabled && bucket.description) return bucket.description;
  return reset;
}

async function refresh(force: boolean) {
  if (!canFetch.value) return;
  const key = targetKey.value;
  const kernel = props.kernel;
  const hostId = props.hostId ?? "";
  const terminalId = props.terminalId;
  const slot = ensureSlot(key);
  const seq = slot.seq + 1;
  slot.seq = seq;
  slot.loading = true;
  slot.error = "";

  const trackCc = kernel === "tui:claudeCode" && Boolean(hostId);
  if (trackCc) props.ccStore.markCheckingUsage(hostId, true);

  try {
    const quota =
      kernel === "acp:agy"
        ? await agyApi.fetchAcpUsage(force)
        : kernel === "acp:codex"
          ? await codexApi.fetchAcpUsage(force)
          : await fetchHostUsage(hostId, kernel === "tui:agy" ? "agy" : "claudeCode", {
              terminalId: kernel === "tui:claudeCode" ? terminalId : undefined,
              force,
            });
    if (slot.seq !== seq) return;
    slot.quota = quota;
    slot.error = "";
    nowTick.value = Date.now();
  } catch (error) {
    if (slot.seq !== seq) return;
    slot.error = errorMessage(error, "读取账号额度失败");
  } finally {
    if (trackCc) props.ccStore.markCheckingUsage(hostId, false);
    if (slot.seq === seq) slot.loading = false;
  }
}

function onPopoverOpened() {
  nowTick.value = Date.now();
  if (!canFetch.value || isLoading.value) return;
  const existing = currentQuota.value;
  const stale = !existing || !existing.groups.length || Date.now() - existing.fetchedAt >= staleThresholdMs;
  if (stale) {
    void refresh(Boolean(existing));
  }
}

// 弹层打开时立即按需触发查询（不等进入动画结束，避免闪现空状态或被 reduced-motion 跳过）
watch(popoverOpen, visible => {
  if (visible) onPopoverOpened();
});

// 切换内核或远程主机时收起弹层，避免错看上一账号的详情；若是从空主机补齐为具体主机，则直接触发查询
watch(targetKey, (_next, prev) => {
  if (prev && !prev.endsWith(":")) {
    popoverOpen.value = false;
  } else if (popoverOpen.value && canFetch.value) {
    onPopoverOpened();
  }
});

// 登录成功或远程主机重新连接后清掉旧错误提示，弹层开着时自动重查
watch(canFetch, ready => {
  const slot = slots[targetKey.value];
  if (ready && slot?.error) slot.error = "";
  if (ready && popoverOpen.value) onPopoverOpened();
});
</script>

<style scoped lang="scss">
.accountQuotaWrap {
  display: inline-flex;
  align-items: center;
  flex-shrink: 0;

  .quotaTriggerBtn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: 1;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover,
    &.open {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    .quotaGlyph,
    .quotaSpin {
      flex-shrink: 0;
    }

    .quotaPct {
      font-weight: 600;
      color: var(--uiTextPrimary);
    }

    &[data-tone="warning"] {
      .quotaGlyph,
      .quotaPct {
        color: var(--uiWarningIcon);
      }
    }

    &[data-tone="danger"] {
      .quotaGlyph,
      .quotaPct {
        color: var(--uiDangerText);
      }
    }

    .quotaDot {
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningIcon);
      flex-shrink: 0;
    }
  }
}

.quotaPopoverBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  min-width: 0;
  max-width: 100%;
  overflow: hidden;
  color: var(--uiTextPrimary);
  -webkit-user-select: none;
  user-select: none;

  .quotaHead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    min-width: 0;

    .quotaHeadLeft {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;

      .quotaSourceTitle {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        font-size: var(--uiFontCaption);
        font-weight: 600;
        color: var(--uiTextPrimary);
      }

      .quotaTierTag {
        flex-shrink: 0;
        max-width: 140px;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        padding: 1px var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: 11px;
        font-weight: 500;
      }
    }

    .quotaRefreshBtn {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: 24px;
      height: 24px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        opacity: 0.4;
        cursor: not-allowed;
      }
    }
  }

  .quotaNotice {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace6);
    min-width: 0;
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    font-size: var(--uiFontCaption);
    line-height: 1.45;
    overflow-wrap: anywhere;
    -webkit-user-select: text;
    user-select: text;

    span {
      min-width: 0;
    }

    &.muted {
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
    }

    &.warn {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &.danger {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    .quotaNoticeIcon {
      flex-shrink: 0;
      margin-top: 2px;
    }
  }

  .quotaLoadingState,
  .quotaEmptyState {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace16) var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .quotaGroups {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
    min-width: 0;

    .quotaGroup {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);
      min-width: 0;

      .quotaGroupHead {
        display: flex;
        align-items: center;
        justify-content: space-between;
        min-width: 0;

        .quotaGroupName {
          min-width: 0;
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          font-size: 11px;
          font-weight: 600;
          color: var(--uiTextTertiary);
        }
      }

      .quotaBucketList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace8);
        min-width: 0;

        .quotaBucket {
          display: flex;
          flex-direction: column;
          gap: 5px;
          min-width: 0;

          .quotaBucketRow {
            display: flex;
            align-items: baseline;
            justify-content: space-between;
            gap: var(--uiSpace8);
            min-width: 0;

            .quotaBucketName {
              flex: 1 1 auto;
              min-width: 0;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
              font-size: var(--uiFontCaption);
              font-weight: 500;
              color: var(--uiTextPrimary);
            }

            .quotaBucketVal {
              flex-shrink: 0;
              font-size: var(--uiFontCaption);
              font-weight: 600;
              color: var(--uiTextPrimary);

              &[data-tone="warning"] {
                color: var(--uiWarningText);
              }

              &[data-tone="danger"] {
                color: var(--uiDangerText);
              }

              &[data-tone="muted"] {
                color: var(--uiTextTertiary);
                font-weight: 500;
              }
            }
          }

          .quotaTrack {
            height: 5px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiFillDefault);
            overflow: hidden;

            .quotaFill {
              height: 100%;
              border-radius: var(--uiRadiusFull);
              background: var(--uiAccent);
              transition: width var(--uiDurationBase) var(--uiEaseOutExpo);

              &[data-tone="warning"] {
                background: var(--uiWarningIcon);
              }

              &[data-tone="danger"] {
                background: var(--uiDangerIcon);
              }

              &[data-tone="muted"] {
                background: var(--uiTextTertiary);
              }
            }
          }

          .quotaBucketSub {
            min-width: 0;
            font-size: 11px;
            line-height: 1.35;
            color: var(--uiTextTertiary);
            overflow-wrap: anywhere;
          }
        }
      }
    }
  }

  .quotaRawBox {
    margin: 0;
    padding: var(--uiSpace8);
    max-height: 180px;
    overflow: auto;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    font-size: 11px;
    line-height: 1.45;
    white-space: pre-wrap;
    word-break: break-word;
    -webkit-user-select: text;
    user-select: text;
  }

  .quotaFoot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    min-width: 0;
    padding-top: var(--uiSpace6);
    border-top: 1px solid var(--uiBorderSubtle);
    font-size: 11px;
    color: var(--uiTextTertiary);

    .quotaFootTime {
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .quotaFootMethod {
      flex-shrink: 0;
    }
  }
}

.quotaSpin {
  animation: quotaRotate 0.9s linear infinite;
}

@keyframes quotaRotate {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .quotaSpin {
    animation: none;
  }
}
</style>

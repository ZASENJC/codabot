<template>
  <div
    v-if="open && drifts.length"
    class="dialogScrim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="capabilityDriftHeading"
    @keydown="handleKeydown"
  >
    <div ref="dialogRef" class="dialogSurface editorDialogSurface" tabindex="-1">
      <header class="dialogHeader">
        <span class="dialogBadge" data-tone="warning" aria-hidden="true">
          <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
            <path d="M4 12a8 8 0 0 1 13.66-5.66L20 8.5M20 4v4.5h-4.5" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            <path d="M20 12a8 8 0 0 1-13.66 5.66L4 15.5M4 20v-4.5h4.5" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </span>
        <h3 id="capabilityDriftHeading">{{ drifts.length }} 个模型的上游能力有变化</h3>
        <button type="button" class="iconCloseButton" :disabled="syncing" aria-label="关闭，下次打开后台再提醒" @click="emit('close')">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
        </button>
      </header>

      <p class="dialogMessage">
        上游声明的视频分辨率与 Coda 当前声明不一致。「直接同步」把上游的值写入后台声明（Coda 渠道写入模型能力规格，站点写入「模型与能力」声明），保存后立即生效，不用发版；「手动同步」复制任务给 Agent，按规范改代码登记后发布。
      </p>
      <p class="mutedText driftSpecText">
        手动同步规范：<code>{{ manualSpecPath }}</code> 第 8 节。上游目前只公开分辨率，时长与参考素材数量的变化无法检测。
      </p>

      <ul class="driftList">
        <li v-for="drift in drifts" :key="drift.key" class="driftItem">
          <label class="driftItemHead">
            <input
              type="checkbox"
              :checked="selected.has(drift.key)"
              :disabled="!drift.canSync || syncing"
              :aria-label="`直接同步 ${drift.modelId}`"
              @change="toggle(drift.key, ($event.target as HTMLInputElement).checked)"
            />
            <span class="driftModelId">{{ drift.modelId }}</span>
            <span class="driftMeta">{{ tenantName(drift) }}</span>
            <span class="driftMeta">{{ drift.declarationSource === "backend" ? "后台声明" : "代码登记" }}</span>
          </label>
          <span class="driftChange">分辨率：{{ listText(drift.current) }} → {{ listText(drift.upstream) }}</span>
          <span class="driftBadges">
            <span v-if="drift.added.length" class="statusBadge toneInfo">新增 {{ drift.added.join("、") }}</span>
            <span v-if="drift.removed.length" class="statusBadge toneWarning">移除 {{ drift.removed.join("、") }}</span>
          </span>
          <span v-if="drift.syncBlockedReason" class="mutedText">{{ drift.syncBlockedReason }}</span>
        </li>
      </ul>

      <p class="mutedText" aria-live="polite">{{ message || "「手动同步」后这些变化不再自动弹窗；上游再次变化时会重新提醒。" }}</p>

      <!-- 弹层按钮竖排且自下而上排列（designSystem D30），主操作写在最后以显示在最上方。 -->
      <div class="buttonRow">
        <button type="button" class="ghostButton" :disabled="syncing" @click="emit('close')">稍后提醒</button>
        <button type="button" class="ghostButton" :disabled="syncing" @click="copyManualTask">手动同步（复制给 Agent）</button>
        <button
          type="button"
          class="primaryButton"
          :disabled="syncing || !selected.size"
          :aria-busy="syncing"
          @click="syncSelected"
        >
          直接同步所选（{{ selected.size }}）
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import { tenantLabels } from "@coda/identity/types";
import { ssoAdminApi, type SsoAdminCapabilityDrift } from "./adminApi";
import { focusFirstAction, trapDialogKeydown } from "./dialogFocus";

const props = defineProps<{
  drifts: SsoAdminCapabilityDrift[];
  open: boolean;
}>();

const emit = defineEmits<{
  close: [];
  // 选了手动同步：父组件记下这些变化，不再自动弹窗。
  manual: [];
  // 直接同步完成，父组件重新读取清单。
  synced: [];
}>();

const manualSpecPath = "docs/manualModelRegistration.md";
const dialogRef = ref<HTMLElement | null>(null);
const selected = ref(new Set<string>());
const syncing = ref(false);
const message = ref("");

watch(
  () => [props.open, props.drifts] as const,
  async ([open]) => {
    if (!open || !props.drifts.length) return;
    // 默认勾选全部可直接同步的模型，管理员可取消。
    selected.value = new Set(props.drifts.filter(drift => drift.canSync).map(drift => drift.key));
    await nextTick();
    focusFirstAction(dialogRef.value);
  },
  { immediate: true },
);

watch(() => props.open, open => {
  if (!open) message.value = "";
});

function toggle(key: string, checked: boolean) {
  const next = new Set(selected.value);
  if (checked) next.add(key);
  else next.delete(key);
  selected.value = next;
}

function tenantName(drift: SsoAdminCapabilityDrift): string {
  return drift.tenant === "coda" ? "Coda 渠道" : tenantLabels[drift.tenant];
}

function listText(list: readonly string[]): string {
  return list.length ? list.join("、") : "未声明";
}

async function syncSelected() {
  if (syncing.value || !selected.value.size) return;
  syncing.value = true;
  message.value = "";
  try {
    const result = await ssoAdminApi.save<{ synced: string[]; skipped: { key: string; reason: string }[] }>(
      "models",
      { action: "syncCapabilityDrift", changes: props.drifts.filter(drift => selected.value.has(drift.key))
        .map(({ key, current, upstream }) => ({ key, current, upstream })) },
    );
    const skippedText = result.skipped.map(item => `${item.key}（${item.reason}）`).join("；");
    message.value = `已同步 ${result.synced.length} 个模型${skippedText ? `；跳过：${skippedText}` : ""}。`;
    emit("synced");
  } catch (error) {
    message.value = error instanceof Error ? error.message : "同步失败，请稍后重试。";
  } finally {
    syncing.value = false;
  }
}

async function copyManualTask() {
  const lines = props.drifts.map(drift =>
    `- ${drift.modelId}｜${tenantName(drift)}｜分辨率 ${listText(drift.current)} → ${listText(drift.upstream)}｜当前来自${drift.declarationSource === "backend" ? "后台声明" : "代码登记"}${drift.syncBlockedReason ? `｜${drift.syncBlockedReason}` : ""}`);
  const text = [
    `请在 Coda 仓库中按 ${manualSpecPath} 第 8 节处理以下 ${props.drifts.length} 个模型的上游能力变化。先读 AGENTS.md 与该规范，核对上游后更新代码登记，按规范第 6 节验证、提交并汇报；不要自行发布生产，后台写入只给出 JSON。`,
    "清单（模型 ID｜租户｜变化｜当前声明来源）：",
    ...lines,
  ].join("\n");
  try {
    await navigator.clipboard.writeText(text);
    message.value = "Agent 任务已复制，可直接发给 Agent。";
    // 留一会让提示可读，再关闭弹窗并记为已选手动同步。
    setTimeout(() => emit("manual"), 1500);
  } catch {
    message.value = "浏览器不允许写入剪贴板，请手动选中上方列表复制。";
  }
}

function handleKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, dialogRef.value, () => {
    if (!syncing.value) emit("close");
  });
}
</script>

<style lang="scss" scoped>
.driftSpecText {
  margin: 0;

  code {
    overflow-wrap: anywhere;
  }
}

.driftList {
  list-style: none;
  margin: 0;
  padding: 0;
  max-height: min(50vh, 420px);
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.driftItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  .driftItemHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .driftModelId {
    flex: 1 1 auto;
    font-family: var(--uiFontMono);
    overflow-wrap: anywhere;
  }

  .driftMeta {
    flex: 0 0 auto;
    font-size: var(--uiFontLabel);
    color: var(--uiTextSecondary);
  }

  .driftChange {
    color: var(--uiTextPrimary);
  }

  .driftBadges {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);

    &:empty {
      display: none;
    }
  }
}
</style>

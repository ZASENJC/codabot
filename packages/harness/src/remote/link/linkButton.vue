<template>
  <button
    type="button"
    class="linkButton"
    :class="{ stage, on: joined, attention: alertText }"
    :disabled="!link && status.state === 'offline'"
    :aria-label="joined ? `远程${detailText}` : link ? '让这个会话加入远程联调' : '开启远程联调'"
    :title="title"
    @click="open">
    <icon-plug-connected :size="14" aria-hidden="true" />
    <span class="linkLabel">{{ stage ? stageText : detailText }}</span>
    <component :is="modeIcon" v-if="modeIcon" class="modeIcon" :size="13" aria-hidden="true" />
  </button>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconPlugConnected } from "@tabler/icons-vue";
import type { HarnessRemoteTerminal, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { commandModeIcons, commandModeText } from "./linkMode";
import { linkTerminalKey, useLinkStore } from "./linkStore";

// 联调入口（设计 harnessRemoteLinkDesign §3）：同步状态条与中栏顶栏共用。未开启时点开开启弹窗，联调中在原位显示状态、点开联调面板。
// `stage` 为中栏顶栏的样子：只写最要紧的一项，其余在悬停提示里；`terminal` 是中栏远程会话所在的终端，
// 它没加入正在进行的联调时仍显示「联调」，点开设置并预先选上它。
const props = defineProps<{ status: HarnessSyncStatus; stage?: boolean; terminal?: HarnessRemoteTerminal }>();
const store = useLinkStore();

const id = computed(() => props.status.binding.bindingId);
const link = computed(() => {
  const current = store.links.value[id.value];
  return current?.active ? current : undefined;
});
const stuck = computed(() => store.stuckBindings.value.has(id.value));
const mode = computed(() => link.value?.settings.commandMode ?? "ask");

/** 等主人处理的事，没有时为空。 */
const alertText = computed(() => {
  const current = link.value;
  if (!current) return "";
  if (current.pendingCards) return `待批 ${current.pendingCards}`;
  if (current.paused) return "已暂停";
  return stuck.value ? "来信待投递" : "";
});
/** 按联调中显示：给了终端时它得在已选的里，有事要处理时不论。 */
const joined = computed(() => Boolean(link.value
  && (alertText.value || !props.terminal || link.value.settings.terminals.includes(linkTerminalKey(props.terminal)))));
const stageText = computed(() => alertText.value || (joined.value ? "联调中" : "联调"));
// 逐条确认是默认，不另外标
const modeIcon = computed(() => (props.stage && joined.value && !alertText.value && mode.value !== "ask" ? commandModeIcons[mode.value] : undefined));

const detailText = computed(() => {
  const current = link.value;
  if (!current) return "联调";
  const parts = ["联调中"];
  if (mode.value !== "ask") parts.push(commandModeText(current));
  if (current.runs.length) parts.push(`命令 ${current.runs.length}`);
  if (current.pendingCards) parts.push(`待批 ${current.pendingCards}`);
  if (current.paused) parts.push("已暂停");
  else if (stuck.value) parts.push("来信待投递");
  else if (current.queuedMessages) parts.push(`来信 ${current.queuedMessages}`);
  return parts.join(" · ");
});

const commandModeHint = {
  ask: "每条需你批准",
  smart: "智能允许：规则与判断模型放行常规命令，其余需你批准",
  full: "完全访问：不再逐条确认",
} as const;
const title = computed(() => {
  const current = link.value;
  if (!current) return "开启远程联调：让选中的终端读本机工作区、在本机跑命令";
  if (!joined.value) return "这个工程正在联调，但还没包括这个会话：点开后保存即可加入";
  const hint = current.paused
    ? "连续 10 轮远端来信之间没有你的消息，已暂停自动来回：点开后选择「继续联调」"
    : stuck.value
      ? "有远端来信等着投到联调会话，但它不在当前工程或尚未打开：点开处理"
      : `远程联调中：选中的终端可以读本机同步工作区、请求在本机跑命令（${commandModeHint[mode.value]}）。点开看命令、来信与审计`;
  return props.stage ? `${detailText.value}\n${hint}` : hint;
});

function open() {
  if (joined.value) store.panelId.value = id.value;
  else store.openDialog(id.value, props.terminal?.terminalId);
}
</script>

<style lang="scss" scoped>
@use "../sync/syncStyle" as *;

// 未开启时与旁边的按钮同样安静，联调中才有颜色
.linkButton {
  @include chipButton;
  flex-shrink: 1;
  min-width: 0;
  height: 26px;
  background: transparent;

  &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
  &:disabled { color: var(--uiTextDisabled); cursor: default; }
  &.on { background: var(--uiFillSubtle); color: var(--uiInfoText, var(--uiTextPrimary)); }
  &.on:hover { background: var(--uiFillDefault); }
  &.on.attention { background: var(--uiWarningTint); color: var(--uiWarningText); }
  > svg { flex-shrink: 0; }

  // 中栏顶栏里与分支、额度胶囊同一形制
  &.stage {
    flex-shrink: 0;
    background: var(--uiFillSubtle);
    font-weight: 500;

    &:hover:not(:disabled) { background: var(--uiFillDefault); }
    &.on { background: var(--uiInfoTint); color: var(--uiInfoText); }
    &.on:hover { background: color-mix(in srgb, var(--uiInfoIcon) 16%, var(--uiInfoTint)); color: var(--uiInfoText); }
    &.attention { background: var(--uiWarningTint); color: var(--uiWarningText); }
    &.attention:hover { background: color-mix(in srgb, var(--uiWarningIcon) 22%, var(--uiWarningTint)); color: var(--uiWarningText); }
    &:focus-visible { background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
  }
}

.linkLabel { overflow: hidden; text-overflow: ellipsis; }

@mixin iconOnly {
  justify-content: center;
  width: 26px;
  padding: 0;
  .linkLabel,
  .modeIcon { display: none; }
}

// 窄侧栏里未开启时只留图标，尽量不换行
@container (max-width: 440px) {
  .linkButton:not(.on, .stage) { @include iconOnly; }
}

// 顶栏不够宽时只留图标，颜色仍表示状态
@container (max-width: 600px) {
  .linkButton.stage { @include iconOnly; }
}
</style>

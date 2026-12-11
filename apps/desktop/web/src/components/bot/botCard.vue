<template>
  <component
    :is="editing ? 'div' : 'button'"
    ref="root"
    :type="editing ? undefined : 'button'"
    class="botCard"
    :class="[kind, { active, open, selected, dropTarget, dropBefore, dropAfter, dragging, editing, tinted: bot }]"
    :title="cardTitle"
    :aria-label="editing ? undefined : label"
    :aria-current="active ? 'true' : undefined"
    :aria-expanded="kind === 'folder' && !editing ? open : undefined"
    :data-drop="kind === 'add' ? undefined : ''"
    @pointerenter="hovered = true"
    @pointerleave="hovered = false"
    :style="bot ? { '--cardTint': botTint(bot.file) } : kind === 'folder' && folderStops ? { '--folderStops': folderStops } : undefined">
    <span v-if="kind === 'folder'" class="deck" aria-hidden="true"><i /><i /></span>
    <span class="surface" aria-hidden="true" />
    <span class="cardFace">
      <botAvatar v-if="bot" :file="bot.file" :members="bot.members" :mood="botMood(bot)" :animate="cardRunning || hovered || active" size="var(--cardAvatar)" />
      <span v-else-if="kind === 'folder'" class="folderFaces">
        <botAvatar v-for="item in members.slice(0, 4)" :key="item.file" :file="item.file" :members="item.members" :mood="botMood(item)" :animate="isBotRunning(item) || hovered" size="var(--folderAvatar)" />
      </span>
      <icon-plus v-else class="plus" :size="22" aria-hidden="true" />
    </span>
    <form v-if="editing" class="cardName renameForm" @submit.prevent="commitRename" @pointerdown.stop @click.stop @contextmenu.stop>
      <input
        ref="nameInput"
        v-model="draft"
        maxlength="40"
        enterkeyhint="done"
        :aria-label="kind === 'folder' ? '分组名称' : '名称，名称就是它的角色'"
        :aria-busy="renaming"
        :readonly="renaming"
        @keydown.esc.prevent.stop="finishRename"
        @blur="commitRename" />
    </form>
    <span v-else-if="kind !== 'add'" class="cardName">{{ name }}</span>
    <span v-if="cardRunning" class="runningDot" aria-hidden="true" />
    <span v-else-if="cardUnread" class="unreadDot" aria-hidden="true" />
    <icon-clock v-else-if="bot && hasPendingTimer(bot)" class="timerMark" :size="12" aria-hidden="true" />
    <span v-if="selected" class="selectedMark" aria-hidden="true"><icon-check :size="12" stroke="3" /></span>
  </component>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconCheck, IconClock, IconPlus } from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";
import { useAgentScope } from "@/components/agent/scope";
import botAvatar from "./botAvatar.vue";
import { botMood, botTint, errorMessage, folderWashStops, hasPendingTimer, isBotRunning, isBotUnread, liveBotActivityLabel, renameBot, renameFolder, renamingCard, type BotFolder, type BotSummary } from "./botState";

// 底部卡牌栏里的一张牌：bot 或群聊、一叠分组，或者新建。卡面背景放在 surface 上，分组的牌背叠在它后面。
// 改名时整张牌换成非按钮容器（按钮里不能放输入框），名称处就地输入：回车或失焦保存，Esc 放弃。
const { kind, bot, folder, members = [], active = false, open = false, selected = false } = defineProps<{
  kind: "bot" | "folder" | "add"; bot?: BotSummary; folder?: BotFolder; members?: BotSummary[];
  active?: boolean; open?: boolean; selected?: boolean; dropTarget?: boolean; dropBefore?: boolean; dropAfter?: boolean; dragging?: boolean;
}>();
const scope = useAgentScope();
const root = ref<HTMLElement>();
const nameInput = ref<HTMLInputElement>();
const draft = ref("");
const renaming = ref(false);
// 卡牌上的头像只在对话运行中、指针停在牌上或这张牌正打开时才动，其余时候只显示当前表情。
const hovered = ref(false);
const folderStops = computed(() => kind === "folder" ? folderWashStops(members.map(item => item.file)) : "");
const name = computed(() => bot?.name ?? folder?.name ?? "");
const editing = computed(() => Boolean(renamingCard.value) && renamingCard.value === (folder ? `folder:${folder.id}` : bot && `bot:${bot.file}`));

watch(editing, async on => {
  if (!on) return;
  draft.value = name.value;
  await nextTick();
  nameInput.value?.focus();
  nameInput.value?.select();
});

// 用键盘结束（焦点还在输入框）时把焦点还给这张牌；点到别处结束时不抢焦点。
async function finishRename() {
  const refocus = document.activeElement === nameInput.value;
  renamingCard.value = undefined;
  if (!refocus) return;
  await nextTick();
  root.value?.focus({ preventScroll: true });
}

async function commitRename() {
  if (!editing.value || renaming.value) return;
  const next = draft.value.trim();
  if (!next || next === name.value) return finishRename();
  renaming.value = true;
  try {
    if (folder) await renameFolder(folder.id, next);
    else if (bot) await renameBot(scope.directory(), bot.file, next);
  } catch (error) {
    toast.error(errorMessage(error, "重命名失败，请重试"));
  } finally {
    renaming.value = false;
    await finishRename();
  }
}
const cardRunning = computed(() => bot ? isBotRunning(bot) : (kind === "folder" && !open && members.some(isBotRunning)));
const cardUnread = computed(() => !cardRunning.value && (bot ? isBotUnread(bot) : (kind === "folder" && !open && members.some(isBotUnread))));
const activityLabel = computed(() => bot ? liveBotActivityLabel(bot.file) : undefined);
const cardTitle = computed(() => {
  if (editing.value || !bot) return undefined;
  if (activityLabel.value) return `${name.value} · ${activityLabel.value}`;
  if (cardRunning.value) return `${name.value} · 正在回复`;
  return cardUnread.value ? `${name.value} · 有新回复` : undefined;
});
const label = computed(() => {
  if (kind === "add") return "新建 Coda 或群聊";
  if (kind === "folder") return `分组 ${name.value}，${members.length} 个${cardRunning.value ? "，有成员正在运行" : cardUnread.value ? "，有未读回复" : ""}，${open ? "收起" : "展开"}`;
  const runningText = activityLabel.value ? `，${activityLabel.value}` : cardRunning.value ? "，正在回复" : cardUnread.value ? "，有未读回复" : "";
  return `${name.value}${bot?.members ? "（群聊）" : ""}${runningText}${selected ? "，已选中" : ""}${active ? "，再点一次打开操作" : ""}`;
});
</script>

<style scoped lang="scss">
.botCard {
  --cardW: 76px;
  --cardH: 96px;
  --cardAvatar: 40px;
  --folderAvatar: 20px;
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace8);
  width: var(--cardW);
  height: var(--cardH);
  padding: 0 var(--uiSpace6);
  border: none;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  cursor: pointer;
  user-select: none;
  -webkit-user-select: none;
  -webkit-touch-callout: none;
  transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle), opacity var(--uiDurationBase) var(--uiEaseStandard);

  // 窄布局：不分屏时看视口，分屏时看分区宽度（codaPane 容器查询）。
  @media (max-width: 760px) {
    :where(:root:not(.moduleSplit)) & {
      --cardW: 62px;
      --cardH: 80px;
      --cardAvatar: 32px;
      --folderAvatar: 16px;
    }
  }

  @container codaPane (max-width: 760px) {
    --cardW: 62px;
    --cardH: 80px;
    --cardAvatar: 32px;
    --folderAvatar: 16px;
  }

  .surface, .deck i {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: var(--uiBgElevated);
    box-shadow: none;
    transition: background-color var(--uiDurationBase) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard), transform var(--uiDurationSpringGentle) var(--uiSpringGentle), opacity var(--uiDurationBase) var(--uiEaseStandard);
  }

  // 牌背与卡面同样是圆角卡片：deck 铺满整张牌并继承圆角，两张牌背再从它继承。
  .deck {
    position: absolute;
    inset: 0;
    border-radius: inherit;
  }

  .deck i {
    &:first-child { transform: translate(-4px, 3px) rotate(-7deg); }
    &:last-child { transform: translate(4px, 2px) rotate(6deg); }
  }

  // bot 牌的卡面铺一层头像色，只是淡淡一层，不抢头像和名字。
  &.tinted .surface { background: color-mix(in oklch, var(--cardTint) var(--uiCardTintMix), var(--uiBgElevated)); }

  .cardFace, .cardName { position: relative; }

  .cardFace {
    display: flex;
    align-items: center;
    justify-content: center;
    height: var(--cardAvatar);
  }

  .folderFaces {
    display: grid;
    grid-template-columns: repeat(2, var(--folderAvatar));
    gap: 3px;
  }

  .cardName {
    max-width: 100%;
    overflow: hidden;
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    text-overflow: ellipsis;
    white-space: nowrap;
    transition: color var(--uiDurationBase) var(--uiEaseStandard);
  }

  .runningDot, .unreadDot, .timerMark {
    position: absolute;
    top: 7px;
    right: 7px;
  }

  .runningDot, .unreadDot {
    width: 7px;
    height: 7px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
  }

  .runningDot {
    animation: runningPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
  }

  .timerMark { color: var(--uiTextTertiary); }

  &:hover {
    transform: translateY(-6px);
    .deck i:first-child { transform: translate(-7px, 2px) rotate(-11deg); }
    .deck i:last-child { transform: translate(7px, 1px) rotate(10deg); }
  }

  &:active { transform: translateY(-3px) scale(0.97); }

  &:focus-visible {
    outline: none;
    transform: translateY(-6px);
    .surface { background: var(--uiBrandContainer); box-shadow: var(--uiShadowFloat); }
  }

  // 已抽出的牌：浮在牌堆之上，下方一枚指示条。
  &.active {
    transform: translateY(-14px);
    color: var(--uiTextPrimary);

    .surface { box-shadow: var(--uiShadowFloat); }

    &::after {
      content: "";
      position: absolute;
      bottom: -12px;
      left: 50%;
      width: 16px;
      height: 4px;
      margin-left: -8px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);
    }
  }

  // 分组牌：组内成员头像色的淡渐变融成一片；没有成员时退回品牌淡底。牌背同色，展开后与整组底色连成一片。
  &.folder {
    .surface, .deck i { background: linear-gradient(135deg, var(--folderStops, var(--uiBrandTint), var(--uiBrandTint))); }
  }

  &.open {
    color: var(--uiTextPrimary);
    .deck i { opacity: 0; }
    .surface { box-shadow: none; }
  }

  &.dropTarget {
    transform: translateY(-10px) scale(1.08);
    .surface { box-shadow: 0 0 0 2px var(--uiBrand), var(--uiShadowFloat); }
    .deck i:first-child { transform: translate(-10px, 2px) rotate(-14deg); }
    .deck i:last-child { transform: translate(10px, 0) rotate(13deg); }
  }

  &.dropBefore, &.dropAfter {
    &::before {
      content: "";
      position: absolute;
      top: 10px;
      bottom: 10px;
      width: 4px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);
      pointer-events: none;
    }
  }

  &.dropBefore {
    transform: translateX(4px);
    &::before { left: -8px; }
  }

  &.dropAfter {
    transform: translateX(-4px);
    &::before { right: -8px; }
  }

  // Shift 多选：品牌色描边与左上角的勾，和正在对话的牌（抬起加指示条）区分开。
  &.selected {
    color: var(--uiTextPrimary);
    .surface { box-shadow: 0 0 0 2px var(--uiBrand); }
  }

  .selectedMark {
    position: absolute;
    top: -5px;
    left: -5px;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandFill);
    color: var(--uiTextOnBrand);
  }

  // 一起拖动时，拖影右上角显示张数。
  &[data-count]::before {
    content: attr(data-count);
    position: absolute;
    top: -8px;
    right: -8px;
    z-index: 1;
    min-width: 22px;
    height: 22px;
    box-sizing: border-box;
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandFill);
    color: var(--uiTextOnBrand);
    font-size: var(--uiFontLabel);
    font-weight: 600;
    line-height: 22px;
    text-align: center;
  }

  &.dragging { opacity: 0.3; }

  &.editing {
    cursor: default;

    .renameForm {
      width: 100%;
      margin: 0;
      overflow: visible;
    }

    input {
      box-sizing: border-box;
      width: 100%;
      height: 22px;
      padding: 0 var(--uiSpace4);
      border: none;
      border-radius: var(--uiRadiusSm);
      outline: none;
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontLabel);
      text-align: center;
      transition: background-color var(--uiDurationBase) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &:focus { background: var(--uiInputFocusBg); box-shadow: none; }
      &[aria-busy="true"] { color: var(--uiTextTertiary); }
    }
  }

  &.add {
    color: var(--uiTextTertiary);

    .surface {
      border: 1.5px dashed var(--uiBorderDefault);
      background: transparent;
      box-shadow: none;
    }

    .plus { transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy); }

    &:hover {
      color: var(--uiTextPrimary);
      .surface { border-color: var(--uiBorderControl); }
      .plus { transform: rotate(90deg); }
    }
  }
}

@keyframes runningPulse {
  0%, 100% { opacity: 0.35; }
  50% { opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .botCard, .botCard .surface, .botCard .deck i, .botCard .plus { transition: none; }
  .botCard .runningDot { animation: none; }
}
</style>

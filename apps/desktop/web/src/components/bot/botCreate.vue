<template>
  <section
    ref="rootRef"
    class="botCreate"
    aria-label="新建 Coda"
    :data-member-drop="canGroup ? '' : undefined"
    @dragover.prevent="onFileDragOver"
    @dragleave="onFileDragLeave"
    @drop.prevent="onDomFileDrop">
    <div class="hero">
      <span class="halo" aria-hidden="true" />
      <button
        v-if="!isGroup && canEditAvatar"
        type="button"
        class="heroFrame editable"
        data-rise
        title="点击选择内置形象或上传自定义头像"
        aria-label="选择或上传头像"
        :disabled="saving"
        @click="avatarPickerVisible = true">
        <botAvatar
          :key="heroAvatarKey"
          class="heroFace"
          :neutral="!heroPreviewAvatar"
          :avatar="heroPreviewAvatar"
          follow
          size="var(--heroSize)" />
        <span class="avatarBadge" aria-hidden="true"><icon-camera :size="15" /></span>
      </button>
      <span v-else class="heroFrame" data-rise>
        <botAvatar
          :key="isGroup ? 'group' : activePreset?.id ?? 'single'"
          class="heroFace"
          :neutral="!isGroup && !activePreset"
          :avatar="!isGroup ? activePreset?.avatar : undefined"
          :members="isGroup ? pickedMembers : undefined"
          follow
          size="var(--heroSize)" />
      </span>
      <form class="nameForm" @submit.prevent="submit" @keydown.esc.prevent="cancel">
        <div class="nameField">
          <div v-if="!isGroup" class="modelSlot" @keydown.esc.stop>
            <modelPopover v-model="selectedModel" v-model:reasoningEffort="reasoningEffort" compact :active="codaPane.isVisible()" :disabled="saving" :fallback="botLastModel" @picked="rememberBotModel" />
          </div>
          <input
            ref="nameInput"
            v-model="name"
            maxlength="40"
            enterkeyhint="done"
            aria-label="名称，名称就是它的角色"
            :placeholder="isGroup ? '群聊名称，比如：选题会' : activePreset ? `预设名称，比如：${activePreset.defaultName}` : importedCard ? `角色名称，比如：${importedCard.name || importedCard.label}` : '它的角色，比如：数据调研'"
            :disabled="saving" />
          <button type="submit" class="submit" :class="{ ready: canSubmit }" :disabled="!canSubmit" :aria-busy="saving" aria-label="创建">
            <spinnerIcon v-if="saving" class="spin" :size="18" />
            <icon-arrow-up v-else :size="18" stroke="2.2" aria-hidden="true" />
          </button>
        </div>
        <div class="presetPicker" :class="{ dropOver: fileDragOver }" role="group" aria-labelledby="presetPickerLabel">
          <span id="presetPickerLabel" class="pickerLabel">{{ activePreset ? activePreset.description : importedCard ? `已导入角色卡「${importedCard.label}」，创建后将一直扮演该角色` : "预设角色或导入角色卡" }}</span>
          <div class="chips">
            <button
              v-for="preset in visiblePresets"
              :key="preset.id"
              type="button"
              class="chip"
              :class="{ on: selectedPreset === preset.id }"
              :aria-pressed="selectedPreset === preset.id"
              :disabled="saving || existingPresetIds.has(preset.id)"
              @click="pickPreset(preset)">
              <botAvatar :avatar="preset.avatar" :size="24" />
              <span>{{ preset.label }} · {{ preset.defaultName }}{{ existingPresetIds.has(preset.id) ? "（已创建）" : "" }}</span>
            </button>
            <button
              type="button"
              class="chip cardChip"
              :class="{ on: Boolean(importedCard) }"
              :aria-pressed="Boolean(importedCard)"
              :disabled="saving"
              @click="onCardChipClick">
              <icon-file-import :size="18" aria-hidden="true" />
              <span>{{ importedCard ? `角色卡 · ${importedCard.label}` : "导入角色卡" }}</span>
            </button>
            <button
              v-if="hostCapabilities.agentTools && !isGroup"
              type="button"
              class="chip cardChip"
              :class="{ on: Boolean(selectedWorkspace) }"
              :aria-pressed="Boolean(selectedWorkspace)"
              :title="selectedWorkspace || '绑定默认文件夹工作区'"
              :disabled="saving"
              @click="onWorkspaceChipClick">
              <icon-folder :size="18" aria-hidden="true" />
              <span>{{ selectedWorkspace ? `工作区 · ${workspaceDisplayName(selectedWorkspace)}` : "绑定工作区" }}</span>
            </button>
            <input
              ref="cardInput"
              type="file"
              accept=".png,.json,.md,.txt,image/png,application/json,text/markdown,text/plain"
              hidden
              @change="onCardFileChange" />
          </div>
          <workspacePicker v-if="hostCapabilities.agentTools" ref="workspacePickerRef" hideTrigger />
        </div>
        <div v-if="canGroup" ref="picker" class="memberPicker" :class="{ dropReady, dropOver }" role="group" aria-labelledby="memberPickerLabel">
          <span id="memberPickerLabel" class="pickerLabel">{{ pickedMembers.length === 1 ? "再选一位就是群聊" : "选择或拖动卡片到此处，创建群聊" }}</span>
          <span v-if="pickedMembers.length > 6" class="pickerHint">成员超过 6 位时，未 @ 广播会并发唤醒较多模型，建议善用 @ 指定成员</span>
          <transition-group tag="div" name="chip" class="chips">
            <button
              v-for="(bot, index) in memberChoices"
              :key="bot.file"
              type="button"
              class="chip"
              :class="{ on: pickedMembers.includes(bot.file), spill: index >= shownChips }"
              :aria-pressed="pickedMembers.includes(bot.file)"
              :disabled="saving || (!pickedMembers.includes(bot.file) && pickedMembers.length >= maxMembers)"
              @click="toggle(bot.file)">
              <botAvatar :file="bot.file" :size="24" />
              <span>{{ bot.name }}</span>
            </button>
            <span v-if="shownChips < memberChoices.length" key="more" class="more" :style="{ width: `${moreWidth}px` }" aria-hidden="true">…</span>
          </transition-group>
        </div>
      </form>
    </div>
    <botAvatarPicker
      v-if="avatarPickerVisible"
      :draftAvatar="draftAvatarPreview"
      :presetAvatar="activePreset?.avatar"
      @pickDraft="onPickDraftAvatar"
      @close="avatarPickerVisible = false" />
  </section>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { IconArrowUp, IconCamera, IconFileImport, IconFolder } from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";
import { botPresets, getBotPreset, maxCharacterCardBytes, parseCharacterCard, type BotPreset, type BotPresetId } from "@coda/bot";
import { appMode, isModuleAvailable } from "@/lib/appMode";
import { paneContext } from "@/lib/paneContext";
import { workspaceDisplayName } from "@/lib/codaFiles";
import { hostCapabilities } from "@/lib/host";
import { mobileConnection } from "@/lib/mobile";
import { isLinuxWindow, isRemoteConnection } from "@/lib/platform";
import { onFileDrop, type ShellFileDropEvent } from "@/lib/fileDrop";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import modelPopover from "@/components/modelPopover.vue";
import workspacePicker from "@/components/workspacePicker.vue";
import botAvatar from "./botAvatar.vue";
import botAvatarPicker, { type AvatarDraftChoice } from "./botAvatarPicker.vue";
import { draggingFiles, dropKey } from "./cardDrag";
import { botDirectory, botLastModel, botRequest, bots, byCreation, canPickMember, errorMessage, maxMembers, pickedMembers, rememberBotModel, type BotSummary } from "./botState";

// 首次打开和添加新的 bot 都是这一页：正中是头像和名称框，输入角色后回车就建好；也可选内置预设（如养鱼）、导入角色卡、自选或上传头像、绑定默认文件夹工作区，或选两位以上已有的 bot 创建群聊。Esc 取消。
const emit = defineEmits<{ created: [bot: BotSummary]; cancel: [] }>();
// Coda 页不在屏上时收起模型弹层；分屏时非活动分区也算在屏上。
const codaPane = paneContext("bot");
const canEditAvatar = computed(() => !isRemoteConnection || mobileConnection.value.kind === "relay");
const name = ref("");
const selectedPreset = ref<BotPresetId>();
const importedCard = ref<{ label: string; name?: string; persona: string }>();
const avatarDraft = ref<AvatarDraftChoice>();
const avatarPickerVisible = ref(false);
const selectedWorkspace = ref("");
const workspacePickerRef = ref<InstanceType<typeof workspacePicker>>();
const rootRef = ref<HTMLElement>();
const cardInput = ref<HTMLInputElement>();
const fileDragOver = ref(false);
let shellDropPaths: string[] = [];
let unmounted = false;
let stopShellFileDrop: (() => void) | undefined;
const cardMimeTypes: Record<string, string> = {
  png: "image/png",
  json: "application/json",
  md: "text/markdown",
  txt: "text/plain",
};
const selectedModel = ref("");
const reasoningEffort = ref("");
const saving = ref(false);
const nameInput = ref<HTMLInputElement>();
const singles = computed(() => bots.value.filter(bot => !bot.members).sort((left, right) => byCreation(right, left)));
const canGroup = computed(() => singles.value.length >= 2);
// 成员只排一行、与名称框同宽：已选的排最前（拖进来的也看得见），其余从新到旧。
const memberChoices = computed(() => [
  ...pickedMembers.value.flatMap(file => singles.value.filter(bot => bot.file === file)),
  ...singles.value.filter(bot => !pickedMembers.value.includes(bot.file)),
]);
const isGroup = computed(() => pickedMembers.value.length >= 2);
const visiblePresets = computed(() =>
  botPresets.filter(preset => !preset.requiresModule || isModuleAvailable(preset.requiresModule)),
);
const existingPresetIds = computed(() => new Set(bots.value.map(bot => bot.preset).filter((id): id is BotPresetId => Boolean(id))));
const activePreset = computed(() =>
  !pickedMembers.value.length
  && selectedPreset.value
  && !existingPresetIds.value.has(selectedPreset.value)
  && visiblePresets.value.some(item => item.id === selectedPreset.value)
    ? getBotPreset(selectedPreset.value)
    : undefined,
);
watch(visiblePresets, list => {
  if (selectedPreset.value && !list.some(item => item.id === selectedPreset.value)) {
    const previous = getBotPreset(selectedPreset.value);
    selectedPreset.value = undefined;
    if (previous && name.value.trim() === previous.defaultName) name.value = "";
  }
});
const draftAvatarPreview = computed(() => avatarDraft.value?.dataUrl ?? avatarDraft.value?.avatar);
const heroPreviewAvatar = computed(() => draftAvatarPreview.value ?? activePreset.value?.avatar);
const heroAvatarKey = computed(() => draftAvatarPreview.value ? `draft:${avatarDraft.value?.avatar ?? "custom"}` : (activePreset.value?.id ?? "single"));
const canSubmit = computed(() => name.value.trim().length > 0 && pickedMembers.value.length !== 1 && !saving.value);
const dropReady = computed(() => draggingFiles.value.some(canPickMember));
const dropOver = computed(() => dropKey.value === "members");

// 选中群聊成员（含从底部卡牌栏拖入）时自动取消单个 Coda 的预设选择、角色卡、自定义头像与工作区。
watch(pickedMembers, list => {
  if (!list.length) return;
  if (selectedPreset.value) {
    const previous = getBotPreset(selectedPreset.value);
    selectedPreset.value = undefined;
    if (previous && name.value.trim() === previous.defaultName) name.value = "";
  }
  if (importedCard.value) {
    const previousName = importedCard.value.name;
    importedCard.value = undefined;
    if (previousName && name.value.trim() === previousName) name.value = "";
  }
  if (avatarDraft.value) avatarDraft.value = undefined;
  if (selectedWorkspace.value) selectedWorkspace.value = "";
});

// 选中状态与卡牌栏共享，离开新建页即清空。
onBeforeUnmount(() => {
  unmounted = true;
  stopShellFileDrop?.();
  stopShellFileDrop = undefined;
  pickedMembers.value = [];
});

// 按宽度算出一行放得下几位（放不下时留出省略号的位置）：其余的排到省略号之后，换到被裁掉的第二行并隐藏。
// 不用 text-overflow 截断：Chromium 截断时仍会画出头像这类自带图层的子元素。
const picker = ref<HTMLElement>();
const shownChips = ref(Number.POSITIVE_INFINITY);
const moreWidth = 20;
function fitChips() {
  const row = picker.value?.querySelector<HTMLElement>(".chips");
  if (!row) return;
  const widths = [...row.querySelectorAll<HTMLElement>(".chip")].map(chip => chip.offsetWidth);
  const gap = parseFloat(getComputedStyle(row).columnGap) || 0;
  if (widths.reduce((sum, width) => sum + width + gap, -gap) <= row.clientWidth) {
    shownChips.value = widths.length;
    return;
  }
  let used = moreWidth;
  let count = 0;
  while (count < widths.length && used + gap + widths[count] <= row.clientWidth) used += gap + widths[count++];
  shownChips.value = count;
}
const pickerObserver = new ResizeObserver(fitChips);
watch(picker, (element, previous) => {
  if (previous) pickerObserver.unobserve(previous);
  if (element) pickerObserver.observe(element);
}, { flush: "post" });
watch(memberChoices, fitChips, { flush: "post" });
onBeforeUnmount(() => pickerObserver.disconnect());

// 这一层隐藏时无法聚焦，切回 Coda 时再让焦点落到名称框。
watch(() => appMode.value === "bot", async active => {
  if (!active) return;
  await nextTick();
  nameInput.value?.focus({ preventScroll: true });
}, { immediate: true });

function pickPreset(preset: BotPreset) {
  if (existingPresetIds.value.has(preset.id)) return;
  const previous = getBotPreset(selectedPreset.value);
  const previousCardName = importedCard.value?.name;
  importedCard.value = undefined;
  if (selectedPreset.value === preset.id) {
    selectedPreset.value = undefined;
    if (name.value.trim() === preset.defaultName) name.value = "";
    nameInput.value?.focus();
    return;
  }
  pickedMembers.value = [];
  selectedPreset.value = preset.id;
  if (!name.value.trim() || (previous && name.value.trim() === previous.defaultName) || (previousCardName && name.value.trim() === previousCardName)) {
    name.value = preset.defaultName;
  }
  nameInput.value?.focus();
}

async function importCardFile(file: File) {
  const previousPreset = getBotPreset(selectedPreset.value);
  const previousCardName = importedCard.value?.name;
  try {
    if (file.size > maxCharacterCardBytes) {
      throw new Error("角色卡文件不能超过 20MB");
    }
    const bytes = new Uint8Array(await file.arrayBuffer());
    const parsed = await parseCharacterCard(bytes, file.name);
    const baseLabel = file.name.replace(/\.[^.]+$/, "").trim().slice(0, 24) || "角色卡";
    const cardName = parsed.name || baseLabel.slice(0, 40);
    pickedMembers.value = [];
    selectedPreset.value = undefined;
    importedCard.value = { label: parsed.name || baseLabel, name: cardName, persona: parsed.persona };
    if (
      !name.value.trim()
      || (previousPreset && name.value.trim() === previousPreset.defaultName)
      || (previousCardName && name.value.trim() === previousCardName)
    ) {
      name.value = cardName;
    }
    nameInput.value?.focus();
  } catch (error) {
    toast.error(errorMessage(error, "解析角色卡失败"));
  }
}

function onCardChipClick() {
  if (importedCard.value) {
    const previousCardName = importedCard.value.name;
    importedCard.value = undefined;
    if (previousCardName && name.value.trim() === previousCardName) name.value = "";
    nameInput.value?.focus();
    return;
  }
  cardInput.value?.click();
}

async function onWorkspaceChipClick() {
  if (selectedWorkspace.value) {
    selectedWorkspace.value = "";
    nameInput.value?.focus();
    return;
  }
  const chosen = await workspacePickerRef.value?.chooseDirectory();
  if (chosen) selectedWorkspace.value = chosen;
  nameInput.value?.focus();
}

async function onCardFileChange(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (file) await importCardFile(file);
}

function onFileDragOver(event: DragEvent) {
  if (draggingFiles.value.length || !event.dataTransfer?.types.includes("Files")) return;
  fileDragOver.value = true;
}

function onFileDragLeave(event: DragEvent) {
  if (event.currentTarget instanceof HTMLElement && event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget)) return;
  fileDragOver.value = false;
}

async function onDomFileDrop(event: DragEvent) {
  fileDragOver.value = false;
  if (draggingFiles.value.length) return;
  const file = event.dataTransfer?.files?.[0];
  if (file) await importCardFile(file);
}

function hitBotCreate(event: ShellFileDropEvent): boolean {
  const container = rootRef.value;
  if (!container || saving.value || avatarPickerVisible.value || draggingFiles.value.length) return false;
  const rect = container.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return false;
  const ratio = window.devicePixelRatio || 1;
  const hit = document.elementFromPoint(event.x / ratio, event.y / ratio);
  return Boolean(hit && container.contains(hit));
}

async function importLocalCardPath(source: string) {
  const name = source.split(/[\\/]/).filter(Boolean).pop() ?? source;
  const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
  const mimeType = cardMimeTypes[ext];
  if (!mimeType) {
    toast.warning("角色卡仅支持 .png、.json、.md 或 .txt 文件");
    return;
  }
  const dir = botDirectory.value;
  if (!dir) {
    toast.warning("当前工作区未就绪，暂无法导入本地角色卡");
    return;
  }
  const files = useWorkspaceFiles(dir);
  const tempDir = `codaDropTmp-${crypto.randomUUID()}`;
  let created = false;
  try {
    await files.mkdir(tempDir);
    created = true;
    const copied = await files.importLocal(source, `${tempDir}/${crypto.randomUUID()}.${ext}`);
    if (!copied.size || copied.size > maxCharacterCardBytes) {
      throw new Error("角色卡文件不能为空且不能超过 20MB");
    }
    const bytes = await files.read(copied.path);
    if (unmounted) return;
    await importCardFile(new File([bytes], name, { type: mimeType }));
  } catch (error) {
    if (!unmounted) toast.error(errorMessage(error, "读取角色卡失败"));
  } finally {
    if (created) await files.remove(tempDir, true).catch(() => {});
  }
}

function handleShellFileDrop(event: ShellFileDropEvent) {
  if (event.phase === "enter") shellDropPaths = event.paths;
  if (event.phase === "leave") {
    shellDropPaths = [];
    fileDragOver.value = false;
    return;
  }
  const inside = hitBotCreate(event);
  if (event.phase === "enter" || event.phase === "over") {
    fileDragOver.value = inside;
    return;
  }
  const paths = event.paths.length ? event.paths : shellDropPaths;
  shellDropPaths = [];
  fileDragOver.value = false;
  if (!inside || !paths.length) return;
  void importLocalCardPath(paths[0]!);
}

if (isLinuxWindow) {
  stopShellFileDrop = onFileDrop(handleShellFileDrop);
}

function toggle(file: string) {
  pickedMembers.value = pickedMembers.value.includes(file) ? pickedMembers.value.filter(item => item !== file) : [...pickedMembers.value, file];
}

function onPickDraftAvatar(choice: AvatarDraftChoice | null) {
  avatarDraft.value = choice ?? undefined;
  nameInput.value?.focus();
}

function cancel() {
  if (saving.value) return;
  name.value = "";
  selectedPreset.value = undefined;
  importedCard.value = undefined;
  avatarDraft.value = undefined;
  selectedWorkspace.value = "";
  pickedMembers.value = [];
  emit("cancel");
}

async function submit() {
  if (!canSubmit.value) return;
  saving.value = true;
  try {
    const bot = await botRequest<BotSummary>("post", clientApi.botCreate.path, {
      name: name.value.trim(),
      preset: activePreset.value?.id,
      ...(!isGroup.value && !activePreset.value && importedCard.value ? { persona: importedCard.value.persona } : {}),
      ...(!isGroup.value && avatarDraft.value?.avatar ? { avatar: avatarDraft.value.avatar } : {}),
      ...(!isGroup.value && avatarDraft.value?.dataUrl ? { avatarDataBase64: avatarDraft.value.dataUrl } : {}),
      ...(!isGroup.value && selectedWorkspace.value ? { workspace: selectedWorkspace.value } : {}),
      ...(!isGroup.value ? { modelId: selectedModel.value || undefined, thinkingLevel: reasoningEffort.value || undefined } : {}),
      ...(isGroup.value ? { members: pickedMembers.value } : {}),
    });
    emit("created", bot);
  } catch (error) {
    toast.error(errorMessage(error, isGroup.value ? "新建群聊失败" : "新建 Coda 失败"));
    nameInput.value?.focus();
  } finally {
    saving.value = false;
  }
}
</script>

<style scoped lang="scss">
.botCreate {
  display: flex;
  flex: 1;
  align-items: center;
  justify-content: center;
  min-height: 0;

  .hero {
    position: relative;
    display: flex;
    justify-content: center;
  }

  .halo {
    position: absolute;
    top: 50%;
    left: 50%;
    width: 480px;
    height: 480px;
    margin: -240px 0 0 -240px;
    border-radius: 50%;
    background: radial-gradient(circle, var(--uiBrandContainer) 0%, transparent 62%);
    opacity: 0.6;
    pointer-events: none;
    transition: transform 900ms var(--uiEaseStandard), opacity 600ms var(--uiEaseStandard);
  }

  .heroFrame {
    position: relative;
    display: flex;
    padding: var(--uiSpace12);
    border: none;
    background: transparent;
    font: inherit;

    .heroFace { animation: facePop var(--uiDurationSpringGentle) var(--uiSpringGentle); }

    &.editable {
      border-radius: var(--uiRadiusFull);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

      &:hover:not(:disabled) {
        transform: scale(1.03);

        .avatarBadge {
          opacity: 1;
          transform: scale(1);
        }
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        transform: scale(1.03);
      }

      &:disabled {
        cursor: default;
      }
    }

    .avatarBadge {
      position: absolute;
      right: 14px;
      bottom: 14px;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 28px;
      height: 28px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgElevated);
      color: var(--uiTextSecondary);
      box-shadow: none;
      opacity: 0.85;
      transform: scale(0.95);
      transition: opacity var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);
    }

    &.editable:hover:not(:disabled) .avatarBadge {
      color: var(--uiBrand);
    }
  }

  &:hover .halo { transform: scale(1.15); opacity: 0.9; }

  .nameForm {
    position: absolute;
    top: calc(100% + var(--uiSpace16));
    left: 50%;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace16);
    width: min(440px, 86cqw);
    transform: translateX(-50%);
  }

  .nameField {
    position: relative;
    isolation: isolate;
    width: 100%;

    // 与对话输入框相同的模型图标，展开时盖在名称框上；Linux 下收起态收缩实际盒宽避免遮挡名称框左侧热区。
    .modelSlot {
      position: absolute;
      top: 10px;
      left: 10px;
      z-index: 1;
      width: 32px;
      height: 32px;

      html[data-linux="1"] & {
        :deep(.modelPopover.compact) {
          overflow: hidden;
          transition:
            width var(--uiDurationBase) var(--uiEaseStandard),
            clip-path var(--uiDurationBase) var(--uiEaseStandard),
            background-color var(--uiDurationBase) var(--uiEaseStandard);

          @media (prefers-reduced-motion: reduce) {
            transition: none;
          }
        }

        :deep(.modelPopover.compact:not(:hover):not(:focus-within):not(.expanded)) {
          width: 100%;
          clip-path: none;

          .modelSelectHost {
            flex: none;
            width: min(244px, calc(100vw - 64px));
          }
        }
      }
    }

    input {
      box-sizing: border-box;
      width: 100%;
      height: 52px;
      padding: 0 56px;
      border: none;
      border-radius: var(--uiRadiusFull);
      outline: none;
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontTitle);
      text-align: center;
      transition: background-color var(--uiDurationBase) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &::placeholder { color: var(--uiTextTertiary); }
      &:focus { background: var(--uiInputFocusBg); box-shadow: none; }
    }

    .submit {
      position: absolute;
      top: 8px;
      right: 8px;
      display: flex;
      align-items: center;
      justify-content: center;
      width: 36px;
      height: 36px;
      border: none;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillStrong);
      color: var(--uiTextDisabled);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

      &.ready { background: var(--uiInkFill); color: var(--uiTextOnInk); }
      &.ready:hover { background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk)); transform: translateY(-2px); }
      &.ready:active, &.ready:focus-visible { outline: none; background: var(--uiInkFillPressed); color: var(--uiTextOnInk); }
      &:not(.ready):focus-visible { outline: none; background: var(--uiFocusPlate); }
      &:disabled { cursor: default; }

      .spin { animation: spin 0.9s linear infinite; }
    }
  }

  .presetPicker, .memberPicker {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace8);
    width: 100%;

    // 拖动单个 Coda 的卡牌时提示投放区（伸出到四周，不改变成员行的宽度），指针移到新建页上方时加深。
    &::before {
      content: "";
      position: absolute;
      inset: calc(var(--uiSpace8) * -1) calc(var(--uiSpace12) * -1);
      border: 1.5px dashed transparent;
      border-radius: var(--uiRadiusMd);
      pointer-events: none;
      transition: border-color var(--uiDurationBase) var(--uiEaseStandard), background-color var(--uiDurationBase) var(--uiEaseStandard);
    }

    &.dropReady::before { border-color: var(--uiBorderDefault); }
    &.dropOver::before { border-color: var(--uiBrand); background: var(--uiBrandTint); }
    &.dropReady .pickerLabel, &.dropOver .pickerLabel { color: var(--uiBrandText); }

    .pickerLabel {
      position: relative;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      transition: color var(--uiDurationBase) var(--uiEaseStandard);
    }

    .pickerHint {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      text-align: center;
    }

    // 只显示第一行：行距大于上下留白，第二行整行落在裁切区外。上下留白容纳选中后抬起的 2px。
    .chips {
      --chipHeight: 36px;
      position: relative;
      display: flex;
      flex-wrap: wrap;
      justify-content: center;
      gap: var(--uiSpace8) var(--uiSpace6);
      box-sizing: border-box;
      width: 100%;
      height: calc(var(--chipHeight) + var(--uiSpace4) * 2);
      padding: var(--uiSpace4) 0;
      overflow: hidden;
    }

    .more {
      order: 1;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      height: var(--chipHeight);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontBodySm);
    }

    .chip {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      max-width: 160px;
      height: var(--chipHeight);
      padding: 0 var(--uiSpace12) 0 var(--uiSpace6);
      border: none;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

      // 放不下的排在省略号之后；隐藏后不可聚焦，但仍可从底部卡牌栏拖进来。
      &.spill { order: 2; visibility: hidden; }
      &.cardChip { padding: 0 var(--uiSpace12); }
      span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      &:hover { background: var(--uiFillDefault); }
      &.on { background: var(--uiFillStrong); color: var(--uiTextPrimary); transform: translateY(-2px); }
      &:disabled { opacity: 0.4; cursor: default; }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    }
  }
}

@keyframes facePop {
  from { transform: scale(0.7); }
}

@keyframes spin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .botCreate .heroFrame .heroFace, .botCreate .halo { transition: none; animation: none; }
}
</style>

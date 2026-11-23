<template>
  <modalDialog :modelValue="true" width="420px" alignCenter @close="emit('close')">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge"><icon-photo /></span>
      <span :id="titleId" :class="titleClass">{{ bot ? `更换「${bot.name}」的头像` : "选择 Coda 头像" }}</span>
    </template>
    <div class="avatarPickerBody">
      <div class="currentRow">
        <botAvatar
          :file="bot?.file"
          :avatar="previewAvatar"
          :neutral="!bot && !previewAvatar"
          :size="56" />
        <div class="currentInfo">
          <strong>{{ currentSummary }}</strong>
          <span>支持上传 PNG、JPG、WebP、GIF（最大 5MB）</span>
        </div>
      </div>
      <div class="uploadActions">
        <actionButton variant="primary" size="medium" compactTouch :loading="saving" @click="triggerUpload">
          <icon-upload v-if="!saving" :size="16" aria-hidden="true" />
          <span>上传本地图片</span>
        </actionButton>
        <actionButton v-if="canReset" variant="secondary" size="medium" compactTouch :disabled="saving" @click="resetAvatar">
          <icon-refresh :size="16" aria-hidden="true" />
          <span>{{ bot || presetAvatar ? "恢复默认" : "恢复随机" }}</span>
        </actionButton>
        <input
          ref="fileInput"
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif,.png,.jpg,.jpeg,.webp,.gif"
          hidden
          @change="onFileChange" />
      </div>
      <div class="builtinSection">
        <span class="sectionLabel">内置动态形象</span>
        <div class="builtinGrid" role="listbox" aria-label="内置动态形象">
          <button
            v-for="item in builtinOptions"
            :key="item.id"
            type="button"
            class="builtinItem"
            :class="{ active: activeBuiltinId === item.id }"
            :title="item.label"
            :aria-label="item.label"
            :aria-selected="activeBuiltinId === item.id"
            :disabled="saving"
            @click="pickBuiltin(item.id)">
            <botAvatar :avatar="item.id" :size="44" />
            <span v-if="activeBuiltinId === item.id" class="checkBadge" aria-hidden="true">
              <icon-check :size="11" stroke="3" />
            </span>
          </button>
        </div>
      </div>
    </div>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { ElMessage } from "element-plus";
import { IconCheck, IconPhoto, IconRefresh, IconUpload } from "@tabler/icons-vue";
import { allBotAvatarIds, getBotPreset, isBuiltinBotAvatarId, isCustomBotAvatar, type BuiltinBotAvatarId } from "@coda/bot";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import botAvatar from "./botAvatar.vue";
import { errorMessage, updateBotAvatar, type BotSummary } from "./botState";

export type AvatarDraftChoice = { avatar?: BuiltinBotAvatarId; dataUrl?: string };

const { bot, draftAvatar, presetAvatar } = defineProps<{
  bot?: BotSummary;
  draftAvatar?: string;
  presetAvatar?: string;
}>();

const emit = defineEmits<{
  close: [];
  pickDraft: [choice: AvatarDraftChoice | null];
}>();

const avatarLabels: Record<BuiltinBotAvatarId, string> = {
  codaAvatar: "默认双马尾",
  pinkShortHair: "樱粉短发",
  lavenderPonytail: "薰衣草马尾",
  mintDoubleBuns: "薄荷双丸子头",
  peachHimeCut: "蜜桃公主切",
  creamYellowShortHair: "奶黄短发",
  iceBlueSideBraid: "冰蓝侧编发",
  skyBlueWavyHair: "天蓝微卷发",
  silverBlueCurlyHair: "银蓝卷发",
  lilacSingleBun: "丁香丸子头",
  periwinkleLowTwintails: "长春花双马尾",
  fishMaid: "小鲸鱼女仆",
};

const builtinOptions = allBotAvatarIds.map(id => ({ id, label: avatarLabels[id] }));
const fileInput = ref<HTMLInputElement>();
const saving = ref(false);

const effectiveAvatar = computed(() => {
  if (bot) return bot.avatar ?? (bot.isDefault ? "codaAvatar" : undefined);
  return draftAvatar ?? presetAvatar;
});

const previewAvatar = computed(() => bot ? undefined : effectiveAvatar.value);

const activeBuiltinId = computed(() => (
  isBuiltinBotAvatarId(effectiveAvatar.value) ? effectiveAvatar.value : undefined
));

const currentSummary = computed(() => {
  const current = effectiveAvatar.value;
  if (!current) return bot ? "当前使用默认色块头像" : "创建时将自动分配不重复的形象";
  if (current.startsWith("data:image/") || isCustomBotAvatar(current)) return "当前使用自定义图片头像";
  if (isBuiltinBotAvatarId(current)) return `当前形象：${avatarLabels[current]}`;
  return "当前头像";
});

const canReset = computed(() => {
  if (!bot) return Boolean(draftAvatar);
  const current = effectiveAvatar.value;
  if (!current) return false;
  if (isCustomBotAvatar(current)) return true;
  if (bot.isDefault) return current !== "codaAvatar";
  const preset = getBotPreset(bot.preset);
  if (preset) return current !== preset.avatar;
  return current === "codaAvatar" || current === "fishMaid";
});

function triggerUpload() {
  if (saving.value) return;
  fileInput.value?.click();
}

function readFileAsDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => typeof reader.result === "string" ? resolve(reader.result) : reject(new Error("读取图片失败"));
    reader.onerror = () => reject(new Error("读取图片失败"));
    reader.readAsDataURL(blob);
  });
}

function loadHtmlImage(url: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () => resolve(image);
    image.onerror = () => reject(new Error("无法解码所选图片，请选择有效的 PNG、JPG、WebP 或 GIF 文件"));
    image.src = url;
  });
}

const maxUploadBytes = 5 * 1024 * 1024;
const maxStaticCropBytes = 1.5 * 1024 * 1024;
const targetAvatarSize = 512;

async function prepareAvatarDataUrl(file: File): Promise<string> {
  const lowerName = file.name.toLowerCase();
  const isGif = file.type === "image/gif" || lowerName.endsWith(".gif");
  const isWebp = file.type === "image/webp" || lowerName.endsWith(".webp");
  if (isGif) {
    if (file.size > maxUploadBytes) throw new Error("GIF 动图不能超过 5MB");
    return readFileAsDataUrl(file);
  }
  // 小体积 WebP 直接原样上传，保留可能的动态 WebP 帧与透明通道。
  if (isWebp && file.size <= maxUploadBytes) {
    const objectUrl = URL.createObjectURL(file);
    try {
      const img = await loadHtmlImage(objectUrl);
      if (img.naturalWidth <= 1024 && img.naturalHeight <= 1024) {
        return await readFileAsDataUrl(file);
      }
    } finally {
      URL.revokeObjectURL(objectUrl);
    }
  }
  const objectUrl = URL.createObjectURL(file);
  try {
    const img = await loadHtmlImage(objectUrl);
    const width = img.naturalWidth;
    const height = img.naturalHeight;
    if (!width || !height) throw new Error("图片尺寸无效");
    if (width <= targetAvatarSize && height <= targetAvatarSize && width === height && file.size <= maxStaticCropBytes) {
      return await readFileAsDataUrl(file);
    }
    const side = Math.min(width, height);
    const outSide = Math.min(side, targetAvatarSize);
    const canvas = document.createElement("canvas");
    canvas.width = outSide;
    canvas.height = outSide;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      if (file.size > maxUploadBytes) throw new Error("图片不能超过 5MB");
      return await readFileAsDataUrl(file);
    }
    const sx = Math.floor((width - side) / 2);
    const sy = Math.floor((height - side) / 2);
    ctx.clearRect(0, 0, outSide, outSide);
    ctx.drawImage(img, sx, sy, side, side, 0, 0, outSide, outSide);
    const isJpeg = file.type === "image/jpeg" || lowerName.endsWith(".jpg") || lowerName.endsWith(".jpeg");
    const preferredMime = isJpeg ? "image/jpeg" : "image/webp";
    let dataUrl = canvas.toDataURL(preferredMime, 0.9);
    if (!isJpeg && !dataUrl.startsWith("data:image/webp")) {
      dataUrl = canvas.toDataURL("image/png");
    }
    return dataUrl;
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}

async function pickBuiltin(id: BuiltinBotAvatarId) {
  if (saving.value) return;
  if (!bot) {
    emit("pickDraft", { avatar: id });
    emit("close");
    return;
  }
  if (activeBuiltinId.value === id) {
    emit("close");
    return;
  }
  saving.value = true;
  try {
    await updateBotAvatar(bot.file, { action: "set", avatar: id });
    ElMessage.success("已更换头像");
    emit("close");
  } catch (error) {
    ElMessage.error(errorMessage(error, "更换头像失败，请重试"));
  } finally {
    saving.value = false;
  }
}

async function onFileChange(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || saving.value) return;
  saving.value = true;
  try {
    const dataUrl = await prepareAvatarDataUrl(file);
    if (!bot) {
      emit("pickDraft", { dataUrl });
      emit("close");
      return;
    }
    await updateBotAvatar(bot.file, { action: "set", dataBase64: dataUrl });
    ElMessage.success("已更换自定义头像");
    emit("close");
  } catch (error) {
    ElMessage.error(errorMessage(error, "上传头像失败，请重试"));
  } finally {
    saving.value = false;
  }
}

async function resetAvatar() {
  if (saving.value) return;
  if (!bot) {
    emit("pickDraft", null);
    emit("close");
    return;
  }
  saving.value = true;
  try {
    await updateBotAvatar(bot.file, { action: "reset" });
    ElMessage.success("已恢复默认头像");
    emit("close");
  } catch (error) {
    ElMessage.error(errorMessage(error, "恢复默认头像失败，请重试"));
  } finally {
    saving.value = false;
  }
}
</script>

<style scoped lang="scss">
.avatarPickerBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.currentRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .currentInfo {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 2px;
    min-width: 0;

    strong {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
    }

    span {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
    }
  }
}

.uploadActions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
}

.builtinSection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  .sectionLabel {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }
}

.builtinGrid {
  display: grid;
  grid-template-columns: repeat(6, minmax(0, 1fr));
  gap: var(--uiSpace8);

  @media (max-width: 420px) {
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }
}

.builtinItem {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  aspect-ratio: 1;
  padding: var(--uiSpace4);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }

  &.active {
    background: var(--uiBrandTint);

    &:hover:not(:disabled) {
      background: var(--uiBrandTintStrong);
    }
  }

  &:disabled {
    opacity: 0.6;
    cursor: not-allowed;
  }

  .checkBadge {
    position: absolute;
    right: 3px;
    bottom: 3px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandFill);
    color: var(--uiTextOnBrand);
  }
}
</style>

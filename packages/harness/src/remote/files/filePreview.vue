<template>
  <section class="filePreview" aria-label="文件预览">
    <header class="previewHead">
      <span class="previewName" :title="path">{{ name }}</span>
      <span v-if="data" class="previewMeta">{{ formatSize(data.size) }}</span>
      <button type="button" class="previewClose" aria-label="关闭预览" @click="emit('close')">
        <icon-x :size="13" aria-hidden="true" />
      </button>
    </header>
    <p v-if="loading" class="previewNote">正在读取…</p>
    <p v-else-if="error" class="previewNote danger" role="alert">{{ error }}</p>
    <template v-else-if="data">
      <pre v-if="data.kind === 'text'" class="previewText" dir="ltr">{{ data.text }}</pre>
      <div v-else-if="data.kind === 'image'" class="previewImage">
        <img :src="`data:${data.mime};base64,${data.dataBase64}`" :alt="name" />
      </div>
      <p v-else class="previewNote">{{ data.kind === "tooLarge" ? "图片超过 8 MiB，无法预览，可右键下载" : "二进制文件，无法预览" }}</p>
      <p v-if="data.truncated" class="previewNote">仅显示前 1 MiB</p>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconX } from "@tabler/icons-vue";
import type { HarnessRemoteFilePreview } from "@coda/contracts/harnessRemote";
import { baseName, formatSize } from "./filesFormat";

const props = defineProps<{ path: string; data?: HarnessRemoteFilePreview; loading: boolean; error: string }>();
const emit = defineEmits<{ close: [] }>();
const name = computed(() => baseName(props.path));
</script>

<style lang="scss" scoped>
.filePreview {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-height: 0;
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .previewHead {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace8);
    font-size: var(--uiFontCaption);
  }

  .previewName {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextPrimary);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .previewMeta {
    color: var(--uiTextTertiary);
  }

  .previewClose {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
    }
  }

  .previewText {
    flex: 1;
    min-height: 0;
    margin: 0;
    overflow: auto;
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono, ui-monospace, monospace);
    font-size: var(--uiFontCaption);
    line-height: 1.5;
    white-space: pre;
  }

  .previewImage {
    display: grid;
    flex: 1;
    min-height: 0;
    place-items: center;
    overflow: auto;

    img {
      max-width: 100%;
      max-height: 100%;
      object-fit: contain;
    }
  }

  .previewNote {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);

    &.danger {
      color: var(--uiDangerText);
    }
  }
}
</style>

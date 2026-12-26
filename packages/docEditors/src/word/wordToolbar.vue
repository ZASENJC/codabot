<template>
  <div class="wordToolbar" role="toolbar" aria-label="Word 编辑工具栏">
    <div class="tbGroup">
      <button type="button" class="tbBtn" :disabled="!canUndo || readOnly" :title="`撤销 (${undoShortcut})`" @click="emit('undo')">撤销</button>
      <button type="button" class="tbBtn" :disabled="!canRedo || readOnly" :title="`重做 (${redoShortcut})`" @click="emit('redo')">重做</button>
    </div>

    <div v-if="!readOnly" class="tbGroup">
      <select class="tbSelect" aria-label="段落样式" :value="activeHeading" @change="onHeadingSelect">
        <option value="0">正文</option>
        <option value="1">标题 1</option>
        <option value="2">标题 2</option>
        <option value="3">标题 3</option>
      </select>
      <button type="button" class="tbBtn" :class="{ active: activeMarks.bold }" title="加粗" @click="emit('format', 'bold')"><strong>B</strong></button>
      <button type="button" class="tbBtn" :class="{ active: activeMarks.italic }" title="斜体" @click="emit('format', 'italic')"><em>I</em></button>
      <button type="button" class="tbBtn" :class="{ active: activeMarks.underline }" title="下划线" @click="emit('format', 'underline')"><u>U</u></button>
      <button type="button" class="tbBtn" :class="{ active: activeMarks.strike }" title="删除线" @click="emit('format', 'strike')"><s>S</s></button>
      <button type="button" class="tbBtn" :class="{ active: activeMarks.code }" title="行内代码" @click="emit('format', 'code')">`</button>
    </div>

    <div v-if="!readOnly" class="tbGroup">
      <button type="button" class="tbBtn" title="左对齐" @click="emit('align', 'left')">左</button>
      <button type="button" class="tbBtn" title="居中" @click="emit('align', 'center')">中</button>
      <button type="button" class="tbBtn" title="右对齐" @click="emit('align', 'right')">右</button>
      <button type="button" class="tbBtn" title="两端对齐" @click="emit('align', 'justify')">齐</button>
      <button type="button" class="tbBtn" title="插入 3×3 表格" @click="emit('insertTable')">表格</button>
      <button type="button" class="tbBtn" title="插入本地图片" @click="imgInputRef?.click()">图片</button>
      <input ref="imgInputRef" type="file" accept="image/png,image/jpeg,image/gif,image/bmp" class="hiddenInput" @change="onImagePicked" />
    </div>

    <div class="tbGroup">
      <button
        v-if="!readOnly"
        type="button"
        class="tbBtn"
        :class="{ active: trackChanges }"
        title="切换 Word 原生修订追踪模式"
        @click="emit('toggleTrackChanges')"
      >
        {{ trackChanges ? "修订：开" : "修订：关" }}
      </button>
      <button
        type="button"
        class="tbBtn"
        :class="{ active: viewMode === 'paper' }"
        @click="emit('toggleViewMode')"
      >
        {{ viewMode === "paper" ? "纸张宽度" : "连续流式" }}
      </button>
      <button type="button" class="tbBtn" title="导出为 .docx 文件" @click="emit('exportDocx')">导出 .docx</button>
      <button type="button" class="tbBtn" title="导出为原生排版 PDF 文件" @click="emit('exportPdf')">导出 PDF</button>
      <button
        v-if="!readOnly"
        type="button"
        class="tbBtn primary"
        :disabled="saving || !dirty"
        @click="emit('save')"
      >
        {{ saving ? "保存中…" : dirty ? "保存" : "已保存" }}
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref } from "vue";

defineProps<{
  readOnly: boolean;
  dirty: boolean;
  saving: boolean;
  canUndo: boolean;
  canRedo: boolean;
  trackChanges: boolean;
  viewMode: "flow" | "paper";
  activeHeading: number;
  activeMarks: {
    bold: boolean;
    italic: boolean;
    underline: boolean;
    strike: boolean;
    code: boolean;
  };
}>();

const emit = defineEmits<{
  undo: [];
  redo: [];
  heading: [level: number];
  format: [kind: "bold" | "italic" | "underline" | "strike" | "code"];
  align: [align: "left" | "center" | "right" | "justify"];
  insertTable: [];
  insertImage: [file: File];
  toggleTrackChanges: [];
  toggleViewMode: [];
  exportDocx: [];
  exportPdf: [];
  save: [];
}>();

const imgInputRef = ref<HTMLInputElement | null>(null);
const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const undoShortcut = isLinux ? "Ctrl+Z" : "Ctrl/Cmd+Z";
const redoShortcut = isLinux ? "Ctrl+Shift+Z" : "Ctrl/Cmd+Shift+Z";

function onHeadingSelect(event: Event) {
  const val = Number((event.target as HTMLSelectElement).value);
  if (Number.isFinite(val)) emit("heading", val);
}

function onImagePicked(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (file) emit("insertImage", file);
}
</script>

<style scoped lang="scss">
.wordToolbar {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;

  .tbGroup {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .tbSelect {
    height: 26px;
    padding: 0 6px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-size: 12px;
  }

  .tbBtn {
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-size: 12px;
    cursor: pointer;

    &:disabled {
      opacity: 0.45;
      cursor: not-allowed;
    }

    &.active {
      border-color: var(--uiBrand);
      background: var(--uiBrandTint, rgba(37, 99, 235, 0.12));
      color: var(--uiBrandText, var(--uiBrand));
    }

    &.primary {
      background: var(--uiBrand);
      border-color: var(--uiBrand);
      color: var(--uiTextOnBrand);
    }
  }

  .hiddenInput {
    display: none;
  }
}
</style>

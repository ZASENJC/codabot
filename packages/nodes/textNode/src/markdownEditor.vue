<template>
  <section class="nodeMarkdownEditor">
    <div class="editorToolbar" role="toolbar" aria-label="Markdown 编辑工具">
      <button type="button" :disabled="locked || sourceMode || !ready" @mousedown.prevent @click="run('heading')">标题</button>
      <button type="button" :disabled="locked || sourceMode || !ready" @mousedown.prevent @click="run('bold')">加粗</button>
      <button type="button" :disabled="locked || sourceMode || !ready" @mousedown.prevent @click="run('italic')">斜体</button>
      <button type="button" :disabled="locked || sourceMode || !ready" @mousedown.prevent @click="run('list')">列表</button>
      <button type="button" :disabled="locked || sourceMode || !ready" @mousedown.prevent @click="run('undo')">撤销</button>
      <button type="button" :disabled="locked || sourceMode || !ready" @mousedown.prevent @click="run('redo')">重做</button>
      <span class="toolbarSpacer" />
      <button type="button" @click="copyText">复制正文</button>
      <button type="button" :aria-pressed="sourceMode" @click="sourceMode = !sourceMode">{{ sourceMode ? '富文本' : '原文' }}</button>
    </div>
    <p v-if="error" class="editorError" role="alert">{{ error }}</p>
    <textarea v-if="sourceMode" class="sourceEditor" :value="modelValue" :readonly="readonly" :disabled="disabled" :aria-label="ariaLabel || '编辑 Markdown 原文'" spellcheck="false" @input="updateSource" />
    <editor-content v-if="editor && !sourceMode" :editor="editor" class="richHost" />
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { Editor, EditorContent } from "@tiptap/vue-3";
import type { MarkdownProps } from "./markdownContent";
import markdownExtensions, { parseMarkdownContent, serializeMarkdown } from "./markdownExtensions";

const props = withDefaults(defineProps<MarkdownProps>(), { active: true });
const emit = defineEmits<{ "update:modelValue": [value: string] }>();
const sourceMode = ref(false);
const editor = shallowRef<Editor>();
const ready = computed(() => !!editor.value);
const error = ref("");
const locked = computed(() => !!(props.disabled || props.readonly));
let lastMarkdown = "";

function destroyEditor() {
  editor.value?.destroy();
  editor.value = undefined;
}
function rebuild() {
  destroyEditor();
  if (!props.active || sourceMode.value) return;
  error.value = "";
  try {
    lastMarkdown = props.modelValue;
    editor.value = new Editor({
      extensions: markdownExtensions({ files: props.files, resource: { path: props.path || "" } }),
      content: parseMarkdownContent(props.modelValue),
      editable: !locked.value,
      editorProps: {
        attributes: { class: "textNodeMarkdown", "aria-label": props.ariaLabel || "编辑文本内容", role: "textbox", "aria-multiline": "true" },
        transformPastedHTML: parseMarkdownContent,
        handlePaste(_view, event) {
          const current = editor.value;
          const clipboard = event.clipboardData;
          if (!current || locked.value || current.isActive("codeBlock") || clipboard?.getData("text/html")) return false;
          const text = clipboard?.getData("text/markdown") || clipboard?.getData("text/plain");
          return !!text && current.commands.insertContent(parseMarkdownContent(text));
        },
      },
      onUpdate({ editor: current }) {
        if (!props.active || sourceMode.value) return;
        lastMarkdown = serializeMarkdown(current);
        // 同步更新节点输出，关闭弹窗或保存工作台时不等待防抖回调。
        emit("update:modelValue", lastMarkdown);
      },
    });
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : "编辑器加载失败，可切换原文继续编辑";
  }
}

watch([() => props.active, sourceMode, () => props.files, () => props.path], rebuild, { immediate: true, flush: "post" });
watch(() => props.modelValue, value => {
  if (!editor.value || !props.active || value === lastMarkdown) return;
  try {
    editor.value.commands.setContent(parseMarkdownContent(value), { emitUpdate: false });
    lastMarkdown = value;
  } catch (cause) { error.value = cause instanceof Error ? cause.message : "正文更新失败"; }
});
watch(locked, value => editor.value?.setEditable(!value, false));
onBeforeUnmount(destroyEditor);

function run(action: "heading" | "bold" | "italic" | "list" | "undo" | "redo") {
  if (!editor.value || locked.value || !props.active) return;
  const chain = editor.value.chain().focus();
  if (action === "heading") chain.toggleHeading({ level: 2 }).run();
  else if (action === "bold") chain.toggleBold().run();
  else if (action === "italic") chain.toggleItalic().run();
  else if (action === "list") chain.toggleBulletList().run();
  else if (action === "undo") chain.undo().run();
  else chain.redo().run();
}
function updateSource(event: Event) {
  if (!locked.value && props.active) emit("update:modelValue", (event.target as HTMLTextAreaElement).value);
}
async function copyText() {
  try {
    if (props.writeClipboardText) await props.writeClipboardText(props.modelValue);
    else await navigator.clipboard.writeText(props.modelValue);
  } catch (cause) { error.value = cause instanceof Error ? cause.message : "复制失败，请在原文中选择并复制"; }
}
</script>

<style scoped lang="scss">
.nodeMarkdownEditor {
  display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0;
  .editorToolbar { display: flex; flex-wrap: wrap; gap: var(--uiSpace4); padding: var(--uiSpace4) 0 var(--uiSpace8); flex-shrink: 0;
    button { border: 0; border-radius: var(--uiRadiusFull); padding: 4px 10px; color: var(--uiTextPrimary); background: var(--uiFillDefault); font-size: var(--uiFontLabel); font-weight: 500; cursor: pointer; transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);
      &:hover:not(:disabled) { background: var(--uiFillStrong); }
      &:focus-visible:not(:disabled) { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
      &[aria-pressed="true"] { background: var(--uiInkFill); color: var(--uiTextOnInk); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
    .toolbarSpacer { flex: 1; }
  }
  .editorError { flex-shrink: 0; margin: 0 0 var(--uiSpace6); color: var(--uiDangerText); font-size: var(--uiFontLabel); }
  .sourceEditor, .richHost { box-sizing: border-box; width: 100%; border: 0; border-radius: var(--uiRadiusMd); background: var(--uiFillDefault); caret-color: var(--uiBrand); transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);
    &:focus, &:focus-within { outline: none; background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim), var(--uiShadowNode); }
  }
  .sourceEditor { flex: 1; min-height: 0; resize: none; padding: var(--uiSpace12); color: var(--uiTextPrimary); font: 14px/1.8 var(--uiFontMono); }
  .richHost { flex: 1; min-height: 0; overflow: auto; overscroll-behavior: contain;
    :deep(.ProseMirror) { min-height: 180px; padding: var(--uiSpace12) var(--uiSpace16); outline: none; white-space: pre-wrap; word-break: break-word; }
    :deep(.ProseMirror-selectednode) { border-radius: var(--uiRadiusSm); background: var(--uiBrandTint); }
  }
}
</style>

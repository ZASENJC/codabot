<template>
  <div class="nodeMarkdownPreview">
    <div v-if="error" class="previewError" role="status">{{ error }}</div>
    <div ref="content" class="textNodeMarkdown" @click="openLink" />
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import { loadMarkdownImage, markdownDom, resolveMarkdownPath, type MarkdownProps } from "./markdownContent";

const props = withDefaults(defineProps<MarkdownProps>(), { active: true });
const content = ref<HTMLElement>();
const error = ref("");
let frame: number | undefined;
let releases: (() => void)[] = [];
let displayed: HTMLElement | undefined;
function clearPreview() {
  if (frame !== undefined) cancelAnimationFrame(frame);
  frame = undefined;
  releases.forEach(release => release());
  releases = [];
  displayed?.replaceChildren();
  displayed = undefined;
}
watch([content, () => props.modelValue, () => props.path, () => props.files, () => props.active], () => {
  if (frame !== undefined) cancelAnimationFrame(frame);
  frame = undefined;
  const element = content.value;
  error.value = "";
  if (!element || !props.active) { clearPreview(); return; }
  frame = requestAnimationFrame(() => {
    frame = undefined;
    if (!props.active || content.value !== element) { clearPreview(); return; }
    const nextReleases: (() => void)[] = [];
    try {
      const dom = markdownDom(props.modelValue);
      for (const checkbox of dom.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')) checkbox.disabled = true;
      for (const image of dom.querySelectorAll<HTMLImageElement>("img")) nextReleases.push(loadMarkdownImage(image, image.getAttribute("src") || "", props.path || "", props.files));
      // 新批次先持有图片，再释放旧预览，避免同一路径的共享缓存归零后重取。
      clearPreview();
      element.replaceChildren(...dom.childNodes);
      releases = nextReleases;
      displayed = element;
    } catch (cause) {
      nextReleases.forEach(release => release());
      clearPreview();
      error.value = cause instanceof Error ? cause.message : "Markdown 预览失败";
    }
  });
}, { immediate: true, flush: "post" });
onBeforeUnmount(clearPreview);

async function openLink(event: MouseEvent) {
  const link = event.target instanceof Element ? event.target.closest<HTMLAnchorElement>("a[href]") : null;
  if (!link) return;
  const source = link.getAttribute("href") || "";
  if (/^(https?:|mailto:|#)/i.test(source)) return;
  event.preventDefault();
  try {
    const path = resolveMarkdownPath(source, props.path);
    if (path && props.openFile) await props.openFile(path);
    else error.value = "请从文件树打开工作区内的链接";
  } catch (cause) { error.value = cause instanceof Error ? cause.message : "无法打开链接"; }
}
</script>

<style lang="scss">
.nodeMarkdownPreview .previewError { color: var(--uiDangerText); font-size: var(--uiFontLabel); }
.textNodeMarkdown {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBody);
  line-height: 1.8;
  overflow-wrap: anywhere;
  > :first-child { margin-top: 0; }
  > :last-child { margin-bottom: 0; }
  p { margin: 0.55em 0; }
  h1, h2, h3, h4, h5, h6 { line-height: 1.4; margin: 1em 0 0.5em; font-weight: 600; }
  h1 { font-size: 1.8em; } h2 { font-size: 1.5em; } h3 { font-size: 1.25em; }
  ul, ol { padding-left: 1.7em; }
  li { margin: 0.2em 0; }
  ul[data-type="taskList"] {
    list-style: none;
    padding-left: 0;
    > li {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace8);
      > label { flex-shrink: 0; }
      > div { flex: 1; min-width: 0; > p { margin: 0; } }
    }
  }
  blockquote { margin: 0.75em 0; padding: 0.1em 1em; border-left: 3px solid var(--uiBorderDefault); color: var(--uiTextSecondary); }
  pre { padding: var(--uiSpace12); overflow: auto; border-radius: var(--uiRadiusSm); background: var(--uiFillSubtle); white-space: pre; }
  code { font-family: var(--uiFontMono); border-radius: var(--uiRadiusSm); background: var(--uiFillSubtle); padding: 0.1em 0.3em; }
  pre code { padding: 0; border-radius: 0; background: transparent; }
  a { color: inherit; text-decoration: underline; text-decoration-color: color-mix(in srgb, currentColor 35%, transparent); text-underline-offset: 3px; }
  img { max-width: 100%; height: auto; border-radius: var(--uiRadiusSm); }
  table { border-collapse: collapse; width: 100%; margin: 0.7em 0; }
  td, th { border: 1px solid var(--uiBorderDefault); padding: 6px 10px; min-width: 40px; vertical-align: top; }
  th { background: var(--uiFillSubtle); }
  mark { padding: 0 0.2em; border-radius: 4px; background: var(--uiWarningTint); color: var(--uiWarningText); }
  hr { border: 0; border-top: 1px solid var(--uiBorderDefault); margin: 1.2em 0; }
  li[data-item-type="task"] { list-style: none; position: relative; }
  li[data-item-type="task"]::before {
    content: "";
    position: absolute;
    top: 0.35em;
    left: -1.45em;
    box-sizing: border-box;
    width: 16px;
    height: 16px;
    border: 1.5px solid var(--uiBorderControl);
    border-radius: 4px;
    background: var(--uiBgSurface);
  }
  li[data-item-type="task"][data-checked="true"]::before {
    border-color: var(--uiAccent);
    background: var(--uiAccent);
  }
  li[data-item-type="task"][data-checked="true"]::after {
    content: "";
    position: absolute;
    top: calc(0.35em + 3px);
    left: calc(-1.45em + 5px);
    box-sizing: border-box;
    width: 5px;
    height: 8px;
    border-right: 1.75px solid var(--uiOnAccent);
    border-bottom: 1.75px solid var(--uiOnAccent);
    transform: rotate(40deg);
  }
  li[data-item-type="task"]:has(> input[type="checkbox"], > label input[type="checkbox"])::before,
  li[data-item-type="task"]:has(> input[type="checkbox"], > label input[type="checkbox"])::after { content: none; }
}
</style>

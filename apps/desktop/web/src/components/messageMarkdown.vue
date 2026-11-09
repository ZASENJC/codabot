<template>
  <div class="messageMarkdown">
    <markdown
      v-for="(chunk, index) in chunks"
      :key="index"
      v-memo="[chunk, streaming && index === chunks.length - 1, codeOptions, directory, markdownLocale]"
      class="markdownChunk"
      :content="chunk"
      :mode="streaming && index === chunks.length - 1 ? 'streaming' : 'static'"
      :enableAnimate="false"
      :shikiOptions="shikiOptions"
      :codeOptions="codeOptions"
      :controls="markdownControls"
      :linkOptions="{ safetyCheck: false }"
      :cdnOptions="cdnOptions"
      :components="markdownOverlays"
      :nodeRenderers="nodeRenderers"
      :postnormalize="resolveImageReferences"
      :parseMarkdownIntoBlocks="splitMarkdownBlocks"
      :locale="markdownLocale" />
  </div>
</template>

<script setup lang="ts">
import { computed, h } from "vue";
import { Markdown, COMPONENT_RENDERERS, parseMarkdownIntoBlocks } from "vue-stream-markdown";
import { MarkdownAstParser, postnormalize, type DefinitionNode, type ParsedNode, type SyntaxTree } from "@markmend/ast";
import type { CodeOptions, ControlsConfig, ImageNodeRendererProps, LinkNodeRendererProps, ShikiOptions } from "vue-stream-markdown";
import { translate } from "@coda/i18n/vue";
import "vue-stream-markdown/index.css";
import "vue-stream-markdown/theme.css";
import markdownOverlays from "./markdownOverlays";
import markdownImage from "./markdownImage.vue";
import workspaceMedia from "./workspaceMedia.vue";
import { markdownLocale } from "@/lib/i18n";
import { isMediaFile } from "@/lib/workspaceFiles";

const { content, streaming = false, codeOptions, directory } = defineProps<{ content: string; streaming?: boolean; codeOptions?: CodeOptions; directory?: string }>();
const renderImage = (image: ImageNodeRendererProps) => h(markdownImage, { image, directory: directory! });
const nodeRenderers = computed(() => directory ? { image: renderImage, link: renderLink } : {});
const shikiOptions: ShikiOptions = { theme: ["github-light", "github-dark"] };
const cdnOptions = { shiki: false } as const;
const markdownControls: ControlsConfig = {
  code: {
    customize: controls => controls.map(control => {
      if (control.key !== "collapse") return control;
      // vue-stream-markdown 1.1.0 的公开控件只在箭头样式中提供折叠状态；保留原事件与其他控件。
      const expanded = control.iconStyle?.transform !== "rotate(180deg)";
      return { ...control, name: translate(expanded ? "折叠" : "展开"), "aria-expanded": expanded };
    }),
  },
};
const blocks = computed(() => parseMarkdownIntoBlocks(content));
const definitionParser = new MarkdownAstParser({ mode: "static" });
const isDefinition = (block: string) => /^ {0,3}\[(?!\^)[^\]\n]+\]:/.test(block)
  && definitionParser.markdownToAst(block).children.every(node => node.type === "definition");
const definitions = computed(() => blocks.value.length > 1 ? blocks.value.filter(isDefinition).join("\n\n") : "");
const splitMarkdownBlocks = (value: string) => definitions.value ? [value] : parseMarkdownIntoBlocks(value);

// 工作区相对路径的媒体链接（如生成的视频）。加固无法解析相对地址，交给库渲染只会显示“已拦截”。
function workspaceMediaPath(link: LinkNodeRendererProps) {
  const { url } = link.node;
  if (/^(?:[a-z][a-z\d+.-]*:|[\\/]|#)/i.test(url) || link.markdownParser.hasLoadingNode([link.node])) return undefined;
  try {
    const path = decodeURIComponent(url.split(/[?#]/, 1)[0]!);
    return isMediaFile(path) ? path : undefined;
  } catch { return undefined; }
}

function renderLink(link: LinkNodeRendererProps) {
  const renderedLink = h(COMPONENT_RENDERERS.link, link);
  const mediaPath = workspaceMediaPath(link);
  if (mediaPath) return h(workspaceMedia, { path: mediaPath, directory: directory! });
  let url: URL;
  try { url = new URL(link.node.url.startsWith("//") ? `https:${link.node.url}` : link.node.url); }
  catch { return renderedLink; }
  // ACT: 只预览带图片后缀的纯文字链接；普通网页和已含缩略图的链接保持原样。
  if (!/^https?:$/.test(url.protocol) || !/\.(?:png|jpe?g|webp|gif|avif|bmp)$/i.test(url.pathname)
    || !link.node.children.every(node => node.type === "text")) return renderedLink;
  return h("span", { class: "imageLink" }, [renderedLink, h("br"), renderImage({
    ...link, nodeKey: `${link.nodeKey}:image`,
    node: { type: "image", url: url.href, alt: "网络图片", loading: link.markdownParser.hasLoadingNode([link.node]) },
  })]);
}

function resolveImageReferences(tree: SyntaxTree) {
  const imageDefinitions = new Map<string, DefinitionNode>();
  function collect(nodes: ParsedNode[]) {
    for (const node of nodes) {
      if (node.type === "definition" && !imageDefinitions.has(node.identifier)) imageDefinitions.set(node.identifier, node);
      if ("children" in node) collect(node.children);
    }
  }
  function resolve(nodes: ParsedNode[]) {
    for (const [index, node] of nodes.entries()) {
      if (node.type === "imageReference") {
        const definition = imageDefinitions.get(node.identifier);
        if (definition) nodes[index] = { type: "image", alt: node.alt, title: definition.title, url: definition.url, loading: node.loading || definition.loading };
      }
      if ("children" in node) resolve(node.children);
    }
  }
  collect(tree.children);
  tree = postnormalize(tree);
  resolve(tree.children);
  return tree;
}

const chunks = computed(() => {
  if (blocks.value.length < 2) return blocks.value;
  const groups: string[] = [];
  let current = "";
  // ACT: 不拆语法块，稳定组不重渲染；单个语法块仍完整交给库处理。
  for (const block of blocks.value) {
    if (isDefinition(block)) continue;
    if (current && current.length + block.length > 8192) {
      groups.push(current);
      current = "";
    }
    current += block;
  }
  if (current) groups.push(current);
  // 定义放在组前，避免落入末尾尚未闭合的代码块。
  return definitions.value ? groups.map(group => `${definitions.value}\n\n${group}`) : groups;
});
</script>

<style scoped lang="scss">
.messageMarkdown {
  min-width: 0;

  // 虚拟消息行通过 transform 定位；sticky 工具栏会随外层滚动滑入代码正文。
  // 让工具栏留在代码块顶部，同时保留内部按钮的绝对定位参照。
  :deep([data-stream-markdown="code-block-header"]) {
    position: relative;
    top: auto;
  }

  .markdownChunk {
    --background: var(--el-bg-color);
    --foreground: var(--el-text-color-primary);
    --muted: var(--el-fill-color-light);
    --muted-foreground: var(--el-text-color-secondary);
    --border: var(--el-border-color-lighter);
    --primary: var(--el-color-primary);
    font-size: inherit;
    line-height: inherit;

    & + .markdownChunk {
      margin-top: 12px;
    }
  }
}
</style>

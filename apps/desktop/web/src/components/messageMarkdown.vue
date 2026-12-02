<template>
  <div class="messageMarkdown">
    <markdown
      v-for="(chunk, index) in chunks"
      :key="index"
      v-memo="[chunk, streaming, index === chunks.length - 1, definitionState.signature, generatedImage, codeOptions, effectiveDirectory, effectiveWorkspace, effectiveStoreId, markdownLocale]"
      class="markdownChunk"
      :class="{ isStreamingChunk: streaming && index === chunks.length - 1 }"
      :content="chunk"
      :mode="streaming && index === chunks.length - 1 ? 'streaming' : 'static'"
      :enableAnimate="false"
      :shikiOptions="shikiOptions"
      :codeOptions="codeOptions"
      :controls="markdownControls"
      :linkOptions="{ safetyCheck: false }"
      :cdnOptions="cdnOptions"
      :components="markdownComponents"
      :nodeRenderers="nodeRenderers"
      :postnormalize="resolveImageReferences"
      :parseMarkdownIntoBlocks="splitMarkdownBlocks"
      :locale="markdownLocale" />
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, h } from "vue";
import { toast } from "@/components/ui/toast";
import { Markdown, NodeList, parseMarkdownIntoBlocks } from "vue-stream-markdown";
import { MarkdownAstParser, postnormalize, type DefinitionNode, type ParsedNode, type SyntaxTree } from "@markmend/ast";
import type { CodeOptions, ControlsConfig, ImageNodeRendererProps, LinkNodeRendererProps, ShikiOptions } from "vue-stream-markdown";
import { translate } from "@coda/i18n/vue";
import "vue-stream-markdown/index.css";
import "vue-stream-markdown/theme.css";
import "katex/dist/katex.min.css";
import markdownOverlays from "./markdownOverlays";
import markdownImage from "./markdownImage.vue";
import workspaceMedia from "./workspaceMedia.vue";
import chatImage from "./bot/chatImage.vue";
import { useAgentScope } from "@/components/agent/scope";
import { fileDataset, openDialogFile, parseMarkdownLink, resolveDialogFile, type ResolvedDialogFile } from "@/lib/codaFiles";
import { markdownLocale } from "@/lib/i18n";
import { isMediaFile } from "@/lib/workspaceFiles";
import { createMarkdownBlocks } from "./markdownBlocks";

const { content, streaming = false, codeOptions, directory, workspace, storeId, generatedImage } = defineProps<{
  content: string;
  streaming?: boolean;
  codeOptions?: CodeOptions;
  directory?: string;
  workspace?: string;
  storeId?: string;
  generatedImage?: string;
}>();
const scope = useAgentScope();
const markdownComponents = scope.kind === "bot" ? { ...markdownOverlays, Image: chatImage } : markdownOverlays;
const effectiveDirectory = computed(() => directory ?? scope.directory());
const effectiveWorkspace = computed(() => workspace ?? scope.workspace?.());
const effectiveStoreId = computed(() => storeId ?? scope.storeId?.());
const renderImage = (image: ImageNodeRendererProps) => h(markdownImage, {
  image,
  directory: effectiveDirectory.value!,
  workspace: effectiveWorkspace.value,
  storeId: effectiveStoreId.value,
  streaming,
  generatedImage,
});
const nodeRenderers = computed(() => ({
  link: renderLink,
  ...(effectiveDirectory.value ? { image: renderImage } : {}),
}));
const shikiOptions: ShikiOptions = { theme: ["github-light", "github-dark"] };
const cdnOptions = { shiki: false, katex: false } as const;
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
const splitContent = createMarkdownBlocks();
const blocks = computed(() => splitContent(content, streaming));
const definitionParser = new MarkdownAstParser({ mode: "static" });
function collectDefinitions(nodes: ParsedNode[], target: Map<string, DefinitionNode>) {
  for (const node of nodes) {
    if (node.type === "definition" && !target.has(node.identifier)) target.set(node.identifier, node);
    if ("children" in node) collectDefinitions(node.children, target);
  }
}
const isDefinition = (block: string) => /^ {0,3}\[(?!\^)[^\]\n]+\]:/.test(block)
  && definitionParser.markdownToAst(block).children.every(node => node.type === "definition");
// 引用定義可跨行，但不能跨空行。保留完整前文給 AST 判斷巢狀作用域；最後一項定義後新增正文時，沿用同一份定義表。
const definitionSource = computed(() => {
  const last = content.lastIndexOf("]:");
  if (last < 0) return "";
  const boundary = content.indexOf("\n\n", last + 2);
  return boundary < 0 ? content : content.slice(0, boundary + 2);
});
const parsedDefinitions = computed(() => {
  const map = new Map<string, DefinitionNode>();
  if (definitionSource.value) collectDefinitions(definitionParser.markdownToAst(definitionSource.value).children, map);
  return map;
});
const definitionState = computed(() => {
  const map = new Map(parsedDefinitions.value);
  if (map.size && streaming && definitionSource.value === content && !/\n\s*$/.test(content)) {
    const tailBlock = blocks.value.at(-1) ?? "";
    if (tailBlock.includes("]:")) {
      const tailDefinitions = new Map<string, DefinitionNode>();
      collectDefinitions(definitionParser.markdownToAst(tailBlock).children, tailDefinitions);
      const lastIdentifier = [...tailDefinitions.keys()].at(-1);
      // 流式末尾尚未换行的定义可能只输出到目录前缀，暂不发布到定义表，待换行或流式结束后一次性解析。
      if (lastIdentifier) map.delete(lastIdentifier);
    }
  }
  if (!map.size) return { map, header: "", signature: "" };
  const lines: string[] = [];
  const sigParts: string[] = [];
  for (const [id, def] of map) {
    const safeUrl = def.url.replace(/[<>\\\r\n]/g, "");
    lines.push(`[${id}]: <${safeUrl}>`);
    sigParts.push(`${id}=${def.url}`);
  }
  return { map, header: lines.join("\n\n"), signature: sigParts.join("|") };
});
const definitions = computed(() => definitionState.value.header);
// 帶定義的組保留完整 Markdown 語法上下文（包括區塊公式）；不能用外層分塊器代替 AST。
const splitMarkdownBlocks = (value: string) => definitions.value ? [value] : parseMarkdownIntoBlocks(value);

function renderLinkChildren(link: LinkNodeRendererProps) {
  return h(NodeList, {
    markdownParser: link.markdownParser,
    nodeRenderers: link.nodeRenderers,
    blocks: link.blocks,
    blockIndex: link.blockIndex,
    deep: link.deep + 1,
    nodeKey: link.nodeKey,
    parentNode: link.node,
    nodes: link.node.children,
    hideCaret: link.hideCaret,
  });
}

async function handleOpenLocalFile(target: ResolvedDialogFile) {
  try {
    await openDialogFile(target);
  } catch (error) {
    const message = axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开此文件"
      : error instanceof Error && error.message ? error.message : "无法打开此文件";
    toast.error(message);
  }
}

function renderLink(link: LinkNodeRendererProps) {
  const isLoading = Boolean(link.node.loading) || (streaming && link.markdownParser.hasLoadingNode([link.node]));
  const children = renderLinkChildren(link);
  if (isLoading || !link.node.url) {
    return h("span", { class: "markdownLinkLoading" }, [children]);
  }

  const parsed = parseMarkdownLink(link.node.url);
  if (parsed.kind === "local") {
    const resolved = resolveDialogFile(parsed.path, {
      directory: effectiveDirectory.value,
      workspace: effectiveWorkspace.value,
      storeId: effectiveStoreId.value,
    });
    if (resolved && isMediaFile(parsed.path)) {
      return h(workspaceMedia, {
        path: resolved.path,
        directory: resolved.directory,
        fallbackDirectory: resolved.fallbackDirectory,
        fallbackPath: resolved.fallbackPath,
        absolutePath: resolved.absolutePath,
      });
    }
    if (resolved) {
      return h(
        "a",
        {
          role: "button",
          tabindex: 0,
          class: "markdownFileLink",
          title: resolved.absolutePath,
          ...fileDataset(resolved),
          onClick: (event: MouseEvent) => {
            event.preventDefault();
            void handleOpenLocalFile(resolved);
          },
          onKeydown: (event: KeyboardEvent) => {
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              void handleOpenLocalFile(resolved);
            }
          },
        },
        [children],
      );
    }
    return h("span", { class: "markdownLinkPlain" }, [children]);
  }

  if (parsed.kind === "hash") {
    return h("a", { href: parsed.href, class: "markdownExternalLink" }, [children]);
  }

  if (parsed.kind === "external") {
    const anchor = h(
      "a",
      {
        href: parsed.href,
        target: "_blank",
        rel: "noopener noreferrer",
        class: "markdownExternalLink",
      },
      [children],
    );
    let url: URL;
    try { url = new URL(parsed.href); }
    catch { return anchor; }
    // ACT: 只预览带图片后缀的纯文字链接；普通网页和已含缩略图的链接保持原样。
    if (
      !effectiveDirectory.value
      || !/^https?:$/.test(url.protocol)
      || !/\.(?:png|jpe?g|webp|gif|avif|bmp)$/i.test(url.pathname)
      || !link.node.children.every(node => node.type === "text")
    ) {
      return anchor;
    }
    return h("span", { class: "imageLink" }, [anchor, h("br"), renderImage({
      ...link, nodeKey: `${link.nodeKey}:image`,
      node: { type: "image", url: url.href, alt: "网络图片", loading: isLoading },
    })]);
  }

  return h("span", { class: "markdownLinkPlain" }, [children]);
}

function resolveImageReferences(tree: SyntaxTree) {
  const imageDefinitions = new Map<string, DefinitionNode>(definitionState.value.map);
  if (!streaming) collectDefinitions(tree.children, imageDefinitions);
  function resolve(nodes: ParsedNode[]) {
    for (const [index, node] of nodes.entries()) {
      if (node.type === "imageReference") {
        const definition = imageDefinitions.get(node.identifier);
        if (definition) {
          nodes[index] = {
            type: "image",
            alt: node.alt,
            title: definition.title,
            url: definition.url,
            loading: Boolean(node.loading || definition.loading),
          };
        }
      }
      if ("children" in node) resolve(node.children);
    }
  }
  tree = postnormalize(tree);
  resolve(tree.children);
  return tree;
}

const chunks = computed(() => {
  if (blocks.value.length < 2 && !definitions.value) return blocks.value;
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
    --background: var(--uiBgSurface);
    --foreground: var(--uiTextPrimary);
    --muted: var(--uiFillSubtle);
    --muted-foreground: var(--uiTextSecondary);
    --border: var(--uiBorderSubtle);
    --primary: var(--uiBrandText);
    font-size: inherit;
    line-height: inherit;

    & + .markdownChunk {
      margin-top: var(--uiSpace12);
    }

    // 流式末尾新到达块 120ms 柔和渐显，停止生成后类移除立即定格（§9.4）。
    &.isStreamingChunk :deep(> :last-child) {
      animation: markdownBlockReveal 120ms var(--uiEaseOutExpo) backwards;
    }
  }

  :deep(.markdownExternalLink),
  :deep(.markdownFileLink) {
    color: var(--uiBrandText);
    text-decoration: underline;
    text-underline-offset: 2px;
    overflow-wrap: anywhere;
    cursor: pointer;

    &:hover { opacity: 0.85; }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); border-radius: var(--uiRadiusSm); }
  }

  :deep(.markdownLinkLoading) {
    color: var(--uiTextSecondary);
    overflow-wrap: anywhere;
  }
}

@keyframes markdownBlockReveal {
  from { opacity: 0; }
  to { opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .messageMarkdown .markdownChunk.isStreamingChunk :deep(> :last-child) {
    animation: none;
  }
}
</style>

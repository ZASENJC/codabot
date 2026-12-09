<template>
  <div class="messageMarkdown">
    <markdown
      v-for="(chunk, index) in chunks"
      :key="index"
      v-memo="[chunk, streaming, index === chunks.length - 1, definitionState.signature, generatedImage, codeOptions, effectiveDirectory, effectiveWorkspace, effectiveStoreId, markdownLocale, remoteImages, localFiles, touchInput]"
      class="markdownChunk"
      :class="{ isStreamingChunk: streaming && index === chunks.length - 1 }"
      :content="chunk"
      :mode="streaming && index === chunks.length - 1 ? 'streaming' : 'static'"
      :enableAnimate="false"
      :shikiOptions="shikiOptions"
      :codeOptions="codeOptions"
      :controls="markdownControls"
      :previewers="localFiles && remoteImages ? undefined : false"
      :uiOptions="{ hideTooltip: touchInput }"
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
import { touchInput } from "@/lib/viewport";
import { isMediaFile } from "@/lib/workspaceFiles";
import { createMarkdownBlocks } from "./markdownBlocks";

const { content, streaming = false, codeOptions, directory, workspace, storeId, generatedImage, remoteImages = true, localFiles = true } = defineProps<{
  content: string;
  streaming?: boolean;
  codeOptions?: CodeOptions;
  directory?: string;
  workspace?: string;
  storeId?: string;
  generatedImage?: string;
  /** 为 false 时远程图片只显示为链接：不自动下载、不写进工程目录，也不预览图片后缀的网址（用于外部 ACP 内核等不可信来源的正文）。 */
  remoteImages?: boolean;
  /** 为 false 时禁用本地/工作区/UNC/file:// 文件解析与打开（用于外部新闻资讯等不可信内容）。 */
  localFiles?: boolean;
}>();
const scope = useAgentScope();
const markdownComponents = computed(() => (localFiles ? { ...markdownOverlays, Image: chatImage } : markdownOverlays));
const effectiveDirectory = computed(() => (localFiles ? (directory ?? scope.directory()) : ""));
const effectiveWorkspace = computed(() => (localFiles ? (workspace ?? scope.workspace?.()) : undefined));
const effectiveStoreId = computed(() => (localFiles ? (storeId ?? scope.storeId?.()) : undefined));
const isRemoteUrl = (url: string) => /^(?:https?:)?\/\//i.test(url);
const renderImage = (image: ImageNodeRendererProps) => {
  const url = image.node.url ?? "";
  if ((!localFiles && !isRemoteUrl(url)) || ((!remoteImages || !localFiles) && (isRemoteUrl(url) || !effectiveDirectory.value))) {
    const label = image.node.alt || url;
    if (!isRemoteUrl(url)) return h("span", { class: "markdownLinkPlain" }, label);
    return h("a", {
      href: url.startsWith("//") ? `https:${url}` : url,
      target: "_blank",
      rel: "noopener noreferrer",
      class: "markdownExternalLink",
      title: url,
    }, label);
  }
  return h(markdownImage, {
    image,
    directory: effectiveDirectory.value!,
    workspace: effectiveWorkspace.value,
    storeId: effectiveStoreId.value,
    streaming,
    generatedImage,
  });
};
// 关掉远程图片或禁用本地文件时始终接管图片渲染，没有工程目录也不落到默认的 <img> 直接加载。
const nodeRenderers = computed(() => ({
  link: renderLink,
  ...(effectiveDirectory.value || !remoteImages || !localFiles ? { image: renderImage } : {}),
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
    if (scope.openFile) {
      const handled = await scope.openFile(target);
      if (handled !== false) return;
    }
    await openDialogFile(target);
  } catch (error) {
    const message = axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开此文件"
      : error instanceof Error && error.message ? error.message : "无法打开此文件";
    toast.error(message);
  }
}

function formatFileLinkTitle(file: ResolvedDialogFile) {
  if (!file.line) return file.absolutePath;
  return file.endLine && file.endLine > file.line
    ? `${file.absolutePath}:${file.line}-${file.endLine}`
    : `${file.absolutePath}:${file.line}`;
}

function renderLink(link: LinkNodeRendererProps) {
  const isLoading = Boolean(link.node.loading) || (streaming && link.markdownParser.hasLoadingNode([link.node]));
  const children = renderLinkChildren(link);
  if (isLoading || !link.node.url) {
    return h("span", { class: "markdownLinkLoading" }, [children]);
  }

  const parsed = parseMarkdownLink(link.node.url);
  if (parsed.kind === "local") {
    if (!localFiles) {
      return h("span", { class: "markdownLinkPlain" }, [children]);
    }
    const resolved = resolveDialogFile(parsed.path, {
      directory: effectiveDirectory.value,
      workspace: effectiveWorkspace.value,
      storeId: effectiveStoreId.value,
    }, { line: parsed.line, endLine: parsed.endLine });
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
          title: formatFileLinkTitle(resolved),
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
      !remoteImages
      || !effectiveDirectory.value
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

  // 会话内表格：不压成超窄竖条，保持自然列宽并允许左右滑动；虚拟消息行经 transform 定位，工具栏与代码块一致固定在表格上方右上角，避免随滚动滑入单元格。
  :deep([data-stream-markdown="table-wrapper"]) {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: var(--uiSpace6);
    width: 100%;
    max-width: 100%;
  }

  :deep([data-stream-markdown="table-wrapper"] > [data-stream-markdown="table-controls"]) {
    position: relative;
    top: auto;
    z-index: 3;
    align-self: flex-end;
    width: auto;
    padding: var(--uiSpace2) var(--uiSpace4);
    border-radius: var(--uiRadiusFull);
    background: var(--uiMaterialGlass);
    -webkit-backdrop-filter: blur(12px) saturate(160%);
    backdrop-filter: blur(12px) saturate(160%);
    box-shadow: var(--uiShadowFloat);
  }

  :deep([data-stream-markdown="table-inner-wrapper"]) {
    width: 100%;
    max-width: 100%;
    max-height: min(56vh, 440px);
    overflow-x: auto;
    overflow-y: auto;
    border-radius: var(--uiRadiusSm);

    table {
      width: max-content;
      min-width: 100%;
      border-collapse: collapse;
    }

    th {
      white-space: nowrap;
      position: sticky;
      top: 0;
      z-index: 1;
      background: var(--uiBgSurface);
    }

    td {
      min-width: 120px;
      max-width: 320px;
      white-space: normal;
      word-break: break-word;
      vertical-align: top;
    }

    th:first-child,
    td:first-child {
      min-width: 44px;
    }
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

  // 设计规范 §11.1 link：主文字 + 35% 下划线，悬停下划线加深，键盘焦点叠品牌色 16% 底板。
  :deep(.markdownExternalLink),
  :deep(.markdownFileLink) {
    color: inherit;
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, currentColor 35%, transparent);
    text-decoration-thickness: 1px;
    text-underline-offset: 3px;
    overflow-wrap: anywhere;
    cursor: pointer;
    transition: text-decoration-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover { text-decoration-color: currentColor; }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); border-radius: var(--uiRadiusSm); }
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

<style lang="scss">
.markdownModalOverlay {
  --background: var(--uiBgElevated);
  --foreground: var(--uiTextPrimary);
  --muted: var(--uiFillSubtle);
  --muted-foreground: var(--uiTextSecondary);
  --border: var(--uiBorderSubtle);
  --primary: var(--uiBrandText);
  position: fixed;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  padding:
    max(var(--uiSpace24), var(--windowInsetTop, 0px), calc(env(safe-area-inset-top, 0px) + var(--uiSpace12)))
    var(--uiSpace24)
    max(var(--uiSpace24), calc(env(safe-area-inset-bottom, 0px) + var(--uiSpace12)));
  background: var(--uiScrim);
  box-sizing: border-box;

  .markdownModalPanel {
    display: flex;
    flex-direction: column;
    width: min(92vw, 1080px);
    max-height: min(84vh, 760px);
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    box-shadow: var(--uiShadowModal);
    overflow: hidden;

    .markdownModalHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);
      flex-shrink: 0;
      height: 44px;
      padding: 0 var(--uiSpace16);
      border-bottom: 1px solid var(--uiBorderSubtle);
      color: var(--uiTextSecondary);

      .markdownModalTitle {
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
        color: var(--uiTextPrimary);
      }

      .markdownModalActions {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        margin-left: auto;
      }
    }

    .markdownModalBody {
      flex: 1;
      min-height: 0;
      overflow: auto;

      [data-stream-markdown="table-fullscreen"] {
        padding: var(--uiSpace16);
        height: auto;
        min-height: 100%;
        box-sizing: border-box;

        table {
          width: max-content;
          min-width: 100%;
          border-collapse: collapse;
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
        }

        th {
          white-space: nowrap;
          padding: var(--uiSpace8) var(--uiSpace12);
          background: var(--uiBgElevated);
          border-bottom: 1.5px solid var(--uiBorderDefault);
          color: var(--uiTextSecondary);
          font-weight: 600;
          text-align: left;
        }

        td {
          padding: var(--uiSpace8) var(--uiSpace12);
          border-bottom: 1px solid var(--uiBorderSubtle);
          max-width: 360px;
          vertical-align: top;
        }
      }
    }
  }
}

.markdownModalFade-enter-active,
.markdownModalFade-leave-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseStandard);

  .markdownModalPanel {
    transition: transform var(--uiDurationBase) var(--uiEaseOutExpo);
  }
}

.markdownModalFade-enter-from,
.markdownModalFade-leave-to {
  opacity: 0;

  .markdownModalPanel {
    transform: scale(0.96);
  }
}

@media (prefers-reduced-motion: reduce) {
  .markdownModalFade-enter-active,
  .markdownModalFade-leave-active,
  .markdownModalFade-enter-active .markdownModalPanel,
  .markdownModalFade-leave-active .markdownModalPanel {
    transition: none;
  }
}
</style>

<template>
  <markdown
    class="harnessMarkdown"
    :content="content"
    mode="static"
    :enableAnimate="false"
    :shikiOptions="shikiOptions"
    :cdnOptions="cdnOptions"
    :linkOptions="{ safetyCheck: false }"
    :nodeRenderers="nodeRenderers"
    :locale="markdownLocale" />
</template>

<script setup lang="ts">
import { computed, h } from "vue";
import { Markdown as markdown, NodeList, type ImageNodeRendererProps, type LinkNodeRendererProps, type ShikiOptions } from "vue-stream-markdown";
import "vue-stream-markdown/index.css";
import "vue-stream-markdown/theme.css";
import "katex/dist/katex.min.css";
import { markdownLocale } from "@/lib/i18n";
import harnessMarkdownImage from "./harnessMarkdownImage.vue";

// Harness 文档预览（远端 Markdown 文件）的只读渲染：不接对话里的工作区文件解析。链接一律渲染成带原始 `href` 的普通 `<a>`
// （渲染器自带的链接没有 href、自己开新窗口），点击由 Harness 在外层接管（网址经转发打开、相对路径按远端解析）；
// 文档里的相对图片经 `resolveImage` 换成可显示的地址（Harness 从远端读出转成 data URL）。
const props = defineProps<{ content: string; resolveImage?: (src: string) => Promise<string | undefined> }>();

const shikiOptions: ShikiOptions = { theme: ["github-light", "github-dark"] };
const cdnOptions = { shiki: false, katex: false } as const;
function renderLink(link: LinkNodeRendererProps) {
  const children = h(NodeList, {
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
  return link.node.url ? h("a", { href: link.node.url, class: "harnessMarkdownLink", title: link.node.title ?? undefined }, [children]) : h("span", [children]);
}

const nodeRenderers = computed(() => {
  const resolve = props.resolveImage;
  return {
    link: renderLink,
    ...(resolve ? { image: (image: ImageNodeRendererProps) => h(harnessMarkdownImage, { image, resolve }) } : {}),
  };
});
</script>

<style lang="scss" scoped>
// 与对话里的 Markdown 链接一致：沿用正文颜色，下划线淡一些。
.harnessMarkdown :deep(.harnessMarkdownLink) {
  color: inherit;
  text-decoration: underline;
  text-decoration-color: color-mix(in srgb, currentColor 35%, transparent);
  text-decoration-thickness: 1px;
  text-underline-offset: 3px;
  overflow-wrap: anywhere;
  cursor: pointer;
}
</style>

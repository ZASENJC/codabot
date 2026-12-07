<template>
  <span ref="element" class="projectCover" aria-hidden="true">
    <svg v-if="previewKind === 'canvas-1'" class="previewArt" viewBox="0 0 160 120" fill="none">
      <rect width="160" height="120" fill="var(--uiBgSurface)" />
      <path d="M24 96 L64 30 L104 96 Z" fill="var(--uiTextPrimary)" />
      <rect x="96" y="28" width="32" height="32" rx="4" fill="var(--uiBrand)" />
      <line x1="24" y1="106" x2="112" y2="106" stroke="var(--uiBorderControl)" stroke-width="2" />
    </svg>
    <svg v-else-if="previewKind === 'canvas-2'" class="previewArt" viewBox="0 0 160 120" fill="none">
      <rect width="160" height="120" fill="#17181C" />
      <rect x="18" y="22" width="124" height="58" rx="6" stroke="#C3C7CF" stroke-opacity="0.24" />
      <path d="M72 41 L92 51 L72 61 Z" fill="var(--uiBrand)" />
      <rect x="22" y="90" width="22" height="10" rx="2" fill="#C3C7CF" fill-opacity="0.45" />
      <rect x="48" y="90" width="22" height="10" rx="2" fill="#C3C7CF" fill-opacity="0.7" />
      <rect x="74" y="90" width="22" height="10" rx="2" fill="var(--uiBrand)" />
      <rect x="100" y="90" width="38" height="10" rx="2" fill="#C3C7CF" fill-opacity="0.3" />
    </svg>
    <svg v-else-if="previewKind === 'canvas-3'" class="previewArt" viewBox="0 0 160 120" fill="none">
      <rect width="160" height="120" fill="var(--uiBgSurface)" />
      <path
        d="M16 62 H34 L40 42 L48 82 L56 32 L64 88 L72 48 L80 74 L88 38 L96 82 L104 54 L112 68 L120 46 L128 62 H144"
        stroke="var(--uiBrand)"
        stroke-width="2.4"
        stroke-linecap="round"
        stroke-linejoin="round" />
      <line x1="16" y1="98" x2="88" y2="98" stroke="var(--uiBorderControl)" stroke-width="2" />
    </svg>
    <svg v-else-if="previewKind === 'canvas-4'" class="previewArt" viewBox="0 0 160 120" fill="none">
      <rect width="160" height="120" fill="var(--uiBgSurface)" />
      <rect x="22" y="20" width="44" height="64" rx="4" fill="var(--uiTextPrimary)" />
      <rect x="76" y="20" width="62" height="28" rx="4" fill="var(--uiBrand)" />
      <path d="M76 62 H138 M76 74 H122 M22 98 H96" stroke="var(--uiTextTertiary)" stroke-width="2.2" stroke-linecap="round" />
    </svg>
    <img v-else-if="coverUrl && !failed" :src="coverUrl" alt="" draggable="false" decoding="async" @error="failed = true" />
    <icon-folder v-else :size="40" stroke="1.25" />
  </span>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconFolder } from "@tabler/icons-vue";
import { useHost } from "../host";

const { useWorkspaceFiles } = useHost();

const props = defineProps<{ directory: string }>();
const previewKind = computed(() => (props.directory.startsWith("guidePreview://") ? props.directory.slice("guidePreview://".length) : ""));
const element = ref<HTMLElement>();
const visible = ref(false);
const coverUrl = ref("");
const failed = ref(false);
let observer: IntersectionObserver | undefined;

onMounted(() => {
  if (previewKind.value) return;
  observer = new IntersectionObserver(([entry]) => {
    if (!entry?.isIntersecting) return;
    visible.value = true;
    observer?.disconnect();
  }, { rootMargin: "200px" });
  if (element.value) observer.observe(element.value);
});
onBeforeUnmount(() => observer?.disconnect());

watch([visible, () => props.directory], async ([visible, directory], _previous, onCleanup) => {
  coverUrl.value = "";
  failed.value = false;
  if (!visible || !directory || directory.startsWith("guidePreview://")) return;
  const controller = new AbortController();
  let release = () => {};
  onCleanup(() => { controller.abort(); release(); });
  const files = useWorkspaceFiles(directory);
  const directories = ["assets"];
  try {
    // ACT: 按目录层级和文件名查找首图，找到即停止；封面仍读取原图，大图优化可改用服务端缩略图。
    for (let index = 0; index < directories.length && !controller.signal.aborted; index++) {
      const { entries } = await files.list(directories[index]!, controller.signal).catch(() => ({ entries: [] }));
      if (controller.signal.aborted) return;
      const image = entries.find(entry => entry.type === "file" && /\.(avif|apng|bmp|gif|ico|jpe?g|png|svg|webp)$/i.test(entry.name));
      if (image) {
        const preview = files.acquireUrl(image.path);
        release = preview.release;
        const url = await preview.url;
        if (!controller.signal.aborted) coverUrl.value = url;
        return;
      }
      directories.push(...entries.filter(entry => entry.type === "directory").map(entry => entry.path));
    }
  } catch {
    // 封面读取失败不影响打开项目，继续显示文件夹图标。
  }
});
</script>

<style lang="scss" scoped>
.projectCover {
  position: relative;
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 100%;
  aspect-ratio: var(--coverAspect, 4 / 3);
  overflow: hidden;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextTertiary);

  img,
  .previewArt {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    pointer-events: none;
  }
}
</style>

<template>
  <div class="pdfSidebar">
    <div class="pdfSidebarTabs" role="tablist">
      <button
        type="button"
        class="pdfTabBtn"
        role="tab"
        :aria-selected="activeTab === 'thumbnails'"
        :class="{ active: activeTab === 'thumbnails' }"
        @click="activeTab = 'thumbnails'"
      >
        缩略图
      </button>
      <button
        type="button"
        class="pdfTabBtn"
        role="tab"
        :aria-selected="activeTab === 'outline'"
        :class="{ active: activeTab === 'outline' }"
        @click="activeTab = 'outline'"
      >
        大纲 ({{ outlineCount }})
      </button>
    </div>

    <div v-if="activeTab === 'thumbnails'" class="pdfThumbList">
      <button
        v-for="meta in pages"
        :key="meta.page"
        type="button"
        class="pdfThumbItem"
        :class="{ active: meta.page === currentPage }"
        @click="emit('selectPage', meta.page)"
      >
        <div class="pdfThumbFrame">
          <img v-if="thumbUrls[meta.page]" :src="thumbUrls[meta.page]" :alt="`第 ${meta.page} 页`" />
          <span v-else class="pdfThumbPlaceholder">{{ meta.label || meta.page }}</span>
        </div>
        <span class="pdfThumbLabel">{{ meta.label || meta.page }}</span>
      </button>
    </div>

    <div v-else class="pdfOutlineList">
      <div v-if="!flatOutline.length" class="pdfOutlineEmpty">当前文档无书签大纲</div>
      <button
        v-for="(item, idx) in flatOutline"
        :key="idx"
        type="button"
        class="pdfOutlineItem"
        :class="{ active: item.page === currentPage }"
        :style="{ paddingLeft: `${10 + item.depth * 14}px` }"
        :disabled="!item.page"
        @click="item.page && emit('selectPage', item.page)"
      >
        <span class="pdfOutlineTitle">{{ item.title }}</span>
        <span v-if="item.page" class="pdfOutlinePage">{{ item.page }}</span>
      </button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useDocHost } from "../../host";
import type { PdfOutlineNode, PdfPageMeta } from "../../types";

const props = defineProps<{
  sessionId: string;
  pages: PdfPageMeta[];
  outline: PdfOutlineNode[];
  currentPage: number;
}>();

const emit = defineEmits<{
  selectPage: [page: number];
}>();

const host = useDocHost();
const activeTab = ref<"thumbnails" | "outline">("thumbnails");
const thumbUrls = reactive<Record<number, string>>({});
let loadAbort: AbortController | null = null;

interface FlatOutlineItem {
  title: string;
  page?: number | null;
  depth: number;
}

const flatOutline = computed<FlatOutlineItem[]>(() => {
  const out: FlatOutlineItem[] = [];
  const walk = (nodes: PdfOutlineNode[], depth: number) => {
    for (const node of nodes) {
      out.push({ title: node.title, page: node.page, depth: Math.min(depth, 5) });
      if (node.children?.length) walk(node.children, depth + 1);
    }
  };
  walk(props.outline, 0);
  return out;
});

const outlineCount = computed(() => flatOutline.value.length);

function clearThumbUrls() {
  loadAbort?.abort();
  loadAbort = null;
  for (const key of Object.keys(thumbUrls)) {
    delete thumbUrls[Number(key)];
  }
}

async function loadNearbyThumbnails() {
  if (!props.sessionId || activeTab.value !== "thumbnails" || !props.pages.length) return;
  loadAbort?.abort();
  const controller = new AbortController();
  loadAbort = controller;

  const start = Math.max(1, props.currentPage - 4);
  const end = Math.min(props.pages.length, props.currentPage + 8);
  for (let p = start; p <= end; p++) {
    if (controller.signal.aborted) break;
    if (thumbUrls[p]) continue;
    try {
      const { bitmap } = await host.transport.fetchTile(
        {
          sessionId: props.sessionId,
          page: p,
          zoom: 0.5,
          dpr: 1,
          tileX: 0,
          tileY: 0,
          preview: true,
          format: "jpeg",
        },
        controller.signal,
      );
      if (controller.signal.aborted) {
        bitmap.close();
        break;
      }
      const canvas = document.createElement("canvas");
      const scale = Math.min(1, 140 / Math.max(bitmap.width, 1));
      canvas.width = Math.max(1, Math.round(bitmap.width * scale));
      canvas.height = Math.max(1, Math.round(bitmap.height * scale));
      const ctx = canvas.getContext("2d");
      if (ctx) {
        ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
        thumbUrls[p] = canvas.toDataURL("image/jpeg", 0.72);
      }
      bitmap.close();
    } catch {
      // 忽略单页缩略图失败
    }
  }
}

watch(
  () => props.sessionId,
  () => {
    clearThumbUrls();
    void loadNearbyThumbnails();
  },
  { immediate: true },
);

watch(
  () => [props.currentPage, activeTab.value, props.pages.length],
  () => {
    void loadNearbyThumbnails();
  },
);

onBeforeUnmount(() => {
  clearThumbUrls();
});
</script>

<style scoped lang="scss">
.pdfSidebar {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;

  .pdfSidebarTabs {
    display: flex;
    gap: 4px;
    padding: 8px;
    border-bottom: 1px solid var(--uiBorderSubtle);

    .pdfTabBtn {
      flex: 1;
      height: 28px;
      border: 1px solid transparent;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: 12px;
      cursor: pointer;

      &.active {
        background: var(--uiFillStrong);
        border-color: var(--uiBorderSubtle);
        color: var(--uiTextPrimary);
        font-weight: 500;
      }
    }
  }

  .pdfThumbList {
    flex: 1;
    overflow: auto;
    padding: 10px 8px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;

    .pdfThumbItem {
      width: 148px;
      padding: 6px;
      border: 1.5px solid transparent;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      cursor: pointer;
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 4px;

      &:hover {
        background: var(--uiFillDefault);
      }
      &.active {
        border-color: var(--uiBrand);
        background: var(--uiFillDefault);
      }

      .pdfThumbFrame {
        width: 128px;
        min-height: 92px;
        background: #ffffff;
        border-radius: 3px;
        box-shadow: 0 1px 4px rgba(0, 0, 0, 0.12);
        display: flex;
        align-items: center;
        justify-content: center;
        overflow: hidden;

        img {
          display: block;
          width: 100%;
          height: auto;
        }
        .pdfThumbPlaceholder {
          font-size: 12px;
          color: var(--uiTextTertiary);
        }
      }
      .pdfThumbLabel {
        font-size: 11px;
        color: var(--uiTextSecondary);
        font-variant-numeric: tabular-nums;
      }
    }
  }

  .pdfOutlineList {
    flex: 1;
    overflow: auto;
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 2px;

    .pdfOutlineEmpty {
      padding: 16px 8px;
      text-align: center;
      font-size: 12px;
      color: var(--uiTextTertiary);
    }

    .pdfOutlineItem {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      width: 100%;
      padding: 6px 8px;
      border: none;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font-size: 12px;
      text-align: left;
      cursor: pointer;

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
      }
      &.active {
        background: var(--uiFillStrong);
        font-weight: 600;
      }
      &:disabled {
        opacity: 0.55;
        cursor: default;
      }

      .pdfOutlineTitle {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
      .pdfOutlinePage {
        flex-shrink: 0;
        font-size: 11px;
        color: var(--uiTextTertiary);
        font-variant-numeric: tabular-nums;
      }
    }
  }
}
</style>

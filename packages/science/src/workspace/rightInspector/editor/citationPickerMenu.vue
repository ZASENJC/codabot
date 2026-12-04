<template>
  <teleport to="body">
    <transition name="sciPopover">
      <div
        v-if="visible"
        class="citationPickerMenu"
        data-placement="bottom"
        role="listbox"
        aria-label="插入文献引文"
        :style="menuStyle"
        @pointerdown.prevent
        @mousedown.prevent>
      <div class="pickerHeader">
        <span class="pickerTitle">插入文献引文</span>
        <span class="pickerHint tabularNums">{{ filteredPapers.length }} 篇</span>
      </div>

      <p v-if="!filteredPapers.length" class="pickerEmpty">未找到匹配文献（先在左栏导入文献或换个关键词）。</p>

      <div v-else class="pickerList">
        <button
          v-for="(paper, idx) in filteredPapers"
          :key="paper.slug"
          type="button"
          role="option"
          class="pickerOption"
          :class="{ active: idx === highlightIndex }"
          :aria-selected="idx === highlightIndex"
          @mouseenter="emit('update:highlightIndex', idx)"
          @click="emit('select', paper)">
          <span class="optionHead">
            <span class="optionKey tabularNums">@{{ paper.citeKey || paper.slug }}</span>
            <span v-if="paper.year" class="optionYear tabularNums">{{ paper.year }}</span>
          </span>
          <span class="optionTitle">{{ paper.title }}</span>
          <span v-if="paper.authors.length" class="optionAuthors">{{ paper.authors.slice(0, 2).join(", ") }}</span>
        </button>
      </div>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { SciencePaper } from "../../../api";

const props = defineProps<{
  visible: boolean;
  query: string;
  papers: readonly SciencePaper[];
  coords: { left: number; top: number };
  highlightIndex: number;
}>();

const emit = defineEmits<{
  select: [paper: SciencePaper];
  "update:highlightIndex": [index: number];
}>();

const filteredPapers = computed(() => {
  const q = props.query.trim().toLowerCase();
  if (!q) return props.papers.slice(0, 12);
  return props.papers
    .filter(p =>
      p.title.toLowerCase().includes(q)
      || p.slug.toLowerCase().includes(q)
      || (p.citeKey?.toLowerCase().includes(q) ?? false)
      || p.authors.some(a => a.toLowerCase().includes(q))
      || (p.year ? String(p.year).includes(q) : false),
    )
    .slice(0, 12);
});

const menuStyle = computed(() => {
  if (typeof window === "undefined") return {};
  const width = 320;
  const left = Math.min(Math.max(8, props.coords.left), Math.max(8, window.innerWidth - width - 8));
  const top = Math.min(Math.max(8, props.coords.top + 8), Math.max(8, window.innerHeight - 280));
  return { left: `${Math.round(left)}px`, top: `${Math.round(top)}px` };
});

defineExpose({
  filteredPapers,
});
</script>

<style scoped lang="scss">
.citationPickerMenu {
  position: fixed;
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  width: 320px;
  max-width: calc(100vw - var(--uiSpace16));
  max-height: 270px;
  padding: var(--uiSpace6);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowDialog);
  color: var(--uiTextPrimary);

  .pickerHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: var(--uiSpace4) var(--uiSpace8) var(--uiSpace6);

    .pickerTitle {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 600;
    }

    .pickerHint {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
    }
  }

  .pickerEmpty {
    margin: 0;
    padding: var(--uiSpace12) var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .pickerList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    overflow-y: auto;

    .pickerOption {
      display: flex;
      flex-direction: column;
      gap: 2px;
      width: 100%;
      padding: var(--uiSpace6) var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: inherit;
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &.active {
        background: var(--uiBrandTint);
      }

      .optionHead {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);

        .optionKey {
          color: var(--uiBrandText);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontCaption);
          font-weight: 600;
        }

        .optionYear {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
        }
      }

      .optionTitle {
        overflow: hidden;
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .optionAuthors {
        overflow: hidden;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }
}
</style>

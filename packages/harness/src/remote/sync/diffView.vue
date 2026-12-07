<template>
  <div class="diffView">
    <p v-if="diff.binary" class="diffNote">二进制文件，不显示内容对比。</p>
    <template v-else>
      <div class="diffHead"><span>{{ diff.beforeLabel }}</span><span>→</span><span>{{ diff.afterLabel }}</span></div>
      <p v-if="!changed" class="diffNote">两侧内容相同。</p>
      <div v-else class="diffBody" role="table" aria-label="文件差异">
        <template v-for="(row, index) in rows" :key="index">
          <div v-if="row.kind === 'gap'" class="diffGap">… 省略 {{ row.hidden }} 行未变内容 …</div>
          <div v-else class="diffLine" :class="row.kind" role="row">
            <span class="lineNo">{{ row.before ?? "" }}</span>
            <span class="lineNo">{{ row.after ?? "" }}</span>
            <span class="lineSign">{{ row.kind === "add" ? "+" : row.kind === "del" ? "-" : " " }}</span>
            <code class="lineText">{{ row.text }}</code>
          </div>
        </template>
      </div>
      <p v-if="diff.truncated" class="diffNote">内容已截断（每侧最多对比 256 KiB）。</p>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { HarnessSyncDiff } from "@coda/contracts/harnessRemote";
import { collapseDiff, diffLines } from "./lineDiff";

const props = defineProps<{ diff: HarnessSyncDiff }>();

const lines = computed(() => (props.diff.binary ? [] : diffLines(props.diff.before ?? "", props.diff.after ?? "")));
const changed = computed(() => lines.value.some(line => line.kind !== "same"));
const rows = computed(() => collapseDiff(lines.value));
</script>

<style lang="scss" scoped>
.diffView {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
}

.diffHead {
  display: flex;
  gap: var(--uiSpace6);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.diffNote {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.diffBody {
  max-height: 280px;
  overflow: auto;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
}

.diffLine {
  display: flex;
  min-width: max-content;

  &.add {
    background: var(--uiDiffAddTint);
    color: var(--uiDiffAddText);
  }

  &.del {
    background: var(--uiDiffDelTint);
    color: var(--uiDiffDelText);
  }
}

.lineNo {
  flex: 0 0 36px;
  padding-right: var(--uiSpace6);
  color: var(--uiTextTertiary);
  text-align: right;
  user-select: none;
}

.lineSign {
  flex: 0 0 14px;
  text-align: center;
  user-select: none;
}

.lineText {
  white-space: pre;
  font: inherit;
}

.diffGap {
  padding: 0 var(--uiSpace8);
  color: var(--uiTextTertiary);
  text-align: center;
  user-select: none;
}
</style>

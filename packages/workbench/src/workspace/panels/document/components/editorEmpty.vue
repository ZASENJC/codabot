<template>
  <div class="editorEmpty" role="status" aria-label="文档空状态">
    <icon-file-text class="emptyIcon" :size="48" stroke="1.25" aria-hidden="true" />
    <p class="emptyTitle">尚未打开文档</p>
    <p class="emptyDescription">从左侧文件树选择文件或工作台节点</p>
  </div>
</template>

<script setup lang="ts">
import { IconFileText } from "@tabler/icons-vue";
</script>

<style scoped lang="scss">
.editorEmpty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  width: 100%;
  height: 100%;
  box-sizing: border-box;
  padding: var(--uiSpace24);
  text-align: center;
  color: var(--uiTextSecondary);

  .emptyIcon { color: var(--uiTextTertiary); }
  .emptyTitle { margin: var(--uiSpace16) 0 var(--uiSpace8); font-size: var(--uiFontTitle); font-weight: 600; line-height: var(--uiLineTitle); color: var(--uiTextPrimary); }
  .emptyDescription { margin: 0; font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); }
}
</style>

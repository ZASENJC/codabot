<template>
  <el-dialog v-model="visible" class="homeAssetLibraryDialog" title="素材库" width="600px" alignCenter appendToBody destroyOnClose>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-library-photo aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">素材库</span>
    </template>
    <assetLibrary v-model="visible" expanded />
  </el-dialog>
</template>

<script setup lang="ts">
import { IconLibraryPhoto } from "@tabler/icons-vue";
import assetLibrary from "@/pages/workspace/panels/canvas/components/assetLibrary.vue";

const visible = defineModel<boolean>({ default: false });
</script>

<style lang="scss">
.homeAssetLibraryDialog.el-dialog {
  .el-dialog__body {
    min-width: 0;
    padding: 0;
  }

  .assetBrowser {
    flex-direction: column;
    height: auto;

    .browserSidebar {
      flex: 0 0 auto;
      width: 100%;
      padding: 0 0 12px;
      border-bottom: 1px solid var(--uiBorderSubtle);

      .allAssets { padding: 8px 10px; }
      .directoryHeading { margin: 10px 10px 4px; }
      .directoryScroll { flex: 0 1 auto; max-height: 120px; }
    }

    .browserMain {
      .browserHeader {
        padding: 12px 0 0;

        .headingRow {
          flex-direction: column;
          align-items: stretch;
          gap: 10px;
          margin-top: 8px;

          .headerActions {
            width: 100%;

            .searchInput { flex: 1; width: auto; }
          }
        }

        .filterRow { margin-top: 12px; }
      }

      .newFolderRow {
        gap: 8px;
        margin: 12px 0 0;
        padding: 10px;
      }

      .assetScroll .assetGrid {
        grid-template-columns: repeat(3, minmax(0, 1fr));
        gap: 12px;
        padding: 12px 2px 4px;
      }
    }

    @media (max-width: 480px) {
      .browserMain .assetScroll .assetGrid {
        grid-template-columns: repeat(2, minmax(0, 1fr));
      }
    }
  }
}
</style>

<template>
  <el-dialog v-model="visible" class="homeAssetLibraryDialog dualPaneDialog" title="素材库" width="860px" alignCenter appendToBody destroyOnClose>
    <assetLibrary v-model="visible" expanded />
  </el-dialog>
</template>

<script setup lang="ts">
import assetLibrary from "./workspace/panels/canvas/components/assetLibrary.vue";

const visible = defineModel<boolean>({ default: false });
</script>

<style lang="scss">
// D53 桌面双栏工作窗：宽 min(860px, 100vw - 48px) × min(640px, 85vh)，重阅读窗口保持实色 bgElevated。
.homeAssetLibraryDialog.el-dialog {
  position: relative;
  display: flex;
  flex-direction: column;
  width: min(860px, calc(100vw - 48px));
  max-width: calc(100vw - 48px);
  height: min(640px, 85vh);
  max-height: 85vh;
  margin: auto;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusLg);
  background: var(--uiBgElevated);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowDialog);
  overflow: hidden;

  .el-dialog__header {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 2;
    height: 0;
    margin: 0;
    padding: 0;
    pointer-events: none;
  }

  .el-dialog__title {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  .el-dialog__headerbtn {
    position: absolute;
    top: var(--uiSpace12);
    right: var(--uiSpace16);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border-radius: var(--uiRadiusFull);
    color: var(--uiTextSecondary);
    pointer-events: auto;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    .el-dialog__close {
      color: inherit;
    }

    &:hover {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }
  }

  .el-dialog__body {
    display: flex;
    flex: 1;
    min-width: 0;
    min-height: 0;
    padding: 0;
    overflow: hidden;
  }
}

@media (max-width: 640px) {
  .el-overlay-dialog:has(> .homeAssetLibraryDialog.el-dialog) {
    display: flex;
    align-items: flex-end;
    padding: 0;
  }

  .homeAssetLibraryDialog.el-dialog {
    width: 100%;
    max-width: 100vw;
    height: min(88dvh, calc(var(--appHeight, 100dvh) - max(12px, env(safe-area-inset-top))));
    max-height: calc(var(--appHeight, 100dvh) - max(12px, env(safe-area-inset-top)));
    margin: auto 0 0;
    padding-top: var(--uiSpace16);
    padding-bottom: env(safe-area-inset-bottom);
    border-radius: var(--uiRadiusLg) var(--uiRadiusLg) 0 0;

    &::before {
      content: "";
      position: absolute;
      top: 8px;
      left: 50%;
      width: 36px;
      height: 4px;
      transform: translateX(-50%);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillStrong);
      pointer-events: none;
    }

    .el-dialog__headerbtn {
      top: var(--uiSpace16);
      right: var(--uiSpace16);
    }
  }
}
</style>

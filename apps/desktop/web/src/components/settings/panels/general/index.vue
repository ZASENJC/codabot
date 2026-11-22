<template>
  <div class="general">
    <div class="settingRow">
      <div class="settingRowText">
        <span id="canvasCompositingTitle" class="settingRowTitle">工作台合成优化</span>
        <span class="settingRowDesc">可能增加显存占用并导致模糊。</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="generalSettings.canvasCompositingEnabled"
          aria-labelledby="canvasCompositingTitle"
          @change="value => updateGeneralSettings({ canvasCompositingEnabled: value })" />
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="canvasEdgeAnimationTitle" class="settingRowTitle">节点连线动画</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="generalSettings.canvasEdgeAnimationEnabled"
          aria-labelledby="canvasEdgeAnimationTitle"
          @change="value => updateGeneralSettings({ canvasEdgeAnimationEnabled: value })" />
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span id="canvasEdgeColorTitle" class="settingRowTitle">节点连线高亮颜色</span>
      </div>
      <div class="settingRowControl">
        <el-select
          class="edgeColorSelect"
          :modelValue="generalSettings.canvasEdgeColorMode"
          aria-label="节点连线颜色模式"
          @change="value => updateGeneralSettings({ canvasEdgeColorMode: value })">
          <el-option label="不使用高亮颜色" value="none" />
          <el-option label="跟随主题色" value="theme" />
          <el-option label="自选颜色" value="custom" />
        </el-select>
        <el-color-picker
          v-if="generalSettings.canvasEdgeColorMode === 'custom'"
          :modelValue="generalSettings.canvasEdgeColor"
          colorFormat="hex"
          aria-label="节点连线自选颜色"
          @change="value => updateGeneralSettings({ canvasEdgeColor: value || '#FF3D24' })" />
      </div>
    </div>

    <nodeMenuSettings />
    <canvasShortcuts />
  </div>
</template>

<script setup lang="ts">
import { generalSettings, updateGeneralSettings } from "@/stores/settings";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import canvasShortcuts from "./canvasShortcuts.vue";
import nodeMenuSettings from "./nodeMenuSettings.vue";
</script>

<style lang="scss" scoped>
.general {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .edgeColorSelect {
    width: 152px;
  }
}
</style>

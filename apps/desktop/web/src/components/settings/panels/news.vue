<template>
  <div class="settingRow">
    <div class="settingRowText">
      <span id="newsDrawerTitle" class="settingRowTitle">显示 News 边栏</span>
      <span class="settingRowDesc">在其他页面拖动 News 图标可调整高度或切换到另一侧。关闭后隐藏图标并停用边栏快捷键，仍可从一级入口打开 News。</span>
    </div>
    <div class="settingRowControl">
      <toggleSwitch v-model="newsDrawerEnabled" aria-labelledby="newsDrawerTitle" />
    </div>
  </div>
</template>

<script setup lang="ts">
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { newsDrawerEnabled } from "@/lib/newsDrawerPreferences";
</script>

<template>
  <div class="workspaceMenu">
    <el-card class="workspaceMenuCard" shadow="never" :bodyStyle="{ padding: '4px' }">
      <div class="menuContent">
        <el-button class="toolButton" text :loading="leaving" :aria-busy="leaving" aria-label="退出项目" title="退出项目" @click="exitProject">
          <icon-logout v-if="!leaving" :size="18" aria-hidden="true" />
        </el-button>
        <el-button
          class="toolButton"
          text
          :aria-label="darkTheme ? '切换为浅色模式' : '切换为深色模式'"
          :title="darkTheme ? '切换为浅色模式' : '切换为深色模式'"
          @click="toggleTheme">
          <icon-sun v-if="darkTheme" :size="18" aria-hidden="true" />
          <icon-moon v-else :size="18" aria-hidden="true" />
        </el-button>
        <el-button class="toolButton" text :aria-label="hasDesktopUpdate ? '设置，有新版本可用' : '设置'" title="设置" @click="emit('openSettings')">
          <el-badge isDot :hidden="!hasDesktopUpdate">
            <icon-settings :size="18" aria-hidden="true" />
          </el-badge>
        </el-button>
      </div>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { useRouter } from "vue-router";
import { IconLogout, IconMoon, IconSettings, IconSun } from "@tabler/icons-vue";
import { hasDesktopUpdate } from "@/stores/desktopUpdate";
import { changeTheme, darkTheme } from "@/stores/settings";

const emit = defineEmits<{ openSettings: [] }>();
const router = useRouter();
const leaving = ref(false);

// 圆心取按钮中心：键盘触发的 click 没有有效坐标。
function toggleTheme(event: MouseEvent) {
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
  changeTheme(darkTheme.value ? "light" : "dark", { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 });
}

// 工作台实时保存，退出不再确认；还有任务在运行时由工作台的离开守卫提醒。
async function exitProject() {
  if (leaving.value) return;
  leaving.value = true;
  try {
    await router.push("/home");
  } finally {
    leaving.value = false;
  }
}
</script>

<style scoped lang="scss">
.workspaceMenu {
  .workspaceMenuCard {
    height: 40px;
    box-sizing: border-box;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiMaterialGlass);
    backdrop-filter: blur(16px) saturate(140%);
    -webkit-backdrop-filter: blur(16px) saturate(140%);
    box-shadow: var(--uiShadowFloat);
  }

  .menuContent {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 32px;

    .toolButton {
      width: 32px;
      height: 32px;
      margin: 0;
      padding: 0;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextPrimary);

      &:hover:not(:disabled) {
        background: var(--uiFillDefault);
      }
    }
  }
}
</style>

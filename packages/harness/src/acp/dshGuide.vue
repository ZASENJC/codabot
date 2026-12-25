<template>
  <!-- DeepSeek Harness 引导卡：本机没有 dsh（或指定的路径不可用）、已安装的版本不在 Coda 的支持版本表内时显示，两种情况都不启动 dsh -->
  <div class="dshGuide" role="region" :aria-label="title">
    <div class="dshGuideHead">
      <h3>{{ title }}</h3>
    </div>

    <template v-if="versionBlocked">
      <p class="dshGuideDesc">
        请换成已验证的版本，或等待 Coda 更新。
      </p>
      <dl class="dshGuideFacts">
        <div>
          <dt>当前版本</dt>
          <dd class="tabularNums">{{ currentVersion || "未知" }}</dd>
        </div>
        <div>
          <dt>已验证版本</dt>
          <dd class="tabularNums">{{ verified.length ? verified.join("、") : "暂无" }}</dd>
        </div>
      </dl>
    </template>
    <p v-else class="dshGuideDesc">
      {{ status?.error || "本机还没有安装 DeepSeek Harness。" }}
    </p>

    <p class="dshGuideNote">可以由 Coda 单独装一份，也可以更新你原有的；历史会话都会保留。</p>

    <div class="dshGuidePath">
      <textInput
        v-model="pathDraft"
        size="small"
        placeholder="dsh 可执行文件的绝对路径"
        aria-label="dsh 可执行文件绝对路径"
        @keydown.enter.prevent="applyPath" />
      <actionButton variant="secondary" size="small" :disabled="store.loadingStatus.value" @click="applyPath">
        保存并检测
      </actionButton>
    </div>

    <div class="dshGuideActions">
      <actionButton size="small" variant="ink" @click="emit('openSettings', 'kernels')">
        {{ status?.binaryPath ? "去处理" : "去安装" }}
      </actionButton>
      <actionButton size="small" variant="secondary" :disabled="store.loadingStatus.value" @click="store.refreshStatus(true)">
        重新检测
      </actionButton>
      <actionButton size="small" variant="secondary" @click="emit('switchToCoda')">
        切回 Coda
      </actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useHost } from "../host";
import type { AcpSessionStore } from "./acpSession";

const props = defineProps<{
  store: AcpSessionStore;
}>();

const emit = defineEmits<{
  switchToCoda: [];
  openSettings: [panel: "kernels"];
}>();

const {
  toast,
  components: { actionButton, textInput },
} = useHost();

const status = computed(() => props.store.status.value);
const versionBlocked = computed(() => props.store.versionBlocked.value);
const verified = computed(() => status.value?.versionCheck?.verified ?? []);
const currentVersion = computed(() => status.value?.versionCheck?.current || status.value?.binaryVersion || "");
const title = computed(() => {
  if (versionBlocked.value) return "当前版本尚未验证";
  return status.value?.binaryPath ? "无法运行 dsh" : "未找到 dsh";
});

const pathDraft = ref("");
watch(
  () => status.value?.configuredPath,
  path => {
    pathDraft.value = path ?? "";
  },
  { immediate: true },
);

// 绝对路径：POSIX 以 `/` 开头，Windows 为盘符 `C:\` / `C:/` 或 UNC `\\`；留空表示清除、回到自动探测。
const absolutePath = /^(\/|[A-Za-z]:[\\/]|\\\\)/;

async function applyPath() {
  const path = pathDraft.value.trim();
  if (path && !absolutePath.test(path)) {
    toast.warning("请填写 dsh 可执行文件的绝对路径");
    return;
  }
  await props.store.saveSettings({ path });
}
</script>

<style lang="scss" scoped>
.dshGuide {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .dshGuideHead h3 {
    margin: 0;
    font-size: var(--uiFontBodySm);
    font-weight: 600;
  }

  .tabularNums {
    font-variant-numeric: tabular-nums;
  }

  .dshGuideDesc {
    margin: 0;
    font-size: var(--uiFontBodySm);
    line-height: 1.6;
    color: var(--uiTextSecondary);
  }

  .dshGuideNote {
    margin: 0;
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    color: var(--uiTextTertiary);
  }

  .dshGuideFacts {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    margin: 0;

    > div {
      display: flex;
      gap: var(--uiSpace12);
      font-size: var(--uiFontBodySm);
      line-height: 1.5;
    }

    dt {
      flex: 0 0 76px;
      color: var(--uiTextSecondary);
    }

    dd {
      margin: 0;
      min-width: 0;
      color: var(--uiTextPrimary);
      overflow-wrap: anywhere;
    }
  }

  .dshGuidePath {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    > :first-child {
      flex: 1;
      min-width: 0;
    }
  }

  .dshGuideActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }
}
</style>

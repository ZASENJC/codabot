<template>
  <!-- DeepSeek Harness 引导卡：本机没有 dsh（或指定的路径不可用）、已安装的版本不在 Coda 的支持版本表内时显示，两种情况都不启动 dsh -->
  <div class="dshGuide" role="region" :aria-label="title">
    <div class="dshGuideHead">
      <img :src="deepseekLogo" class="dshGuideLogo" width="20" height="20" alt="" aria-hidden="true" />
      <h3>{{ title }}</h3>
    </div>

    <template v-if="versionBlocked">
      <p class="dshGuideDesc">
        本机的 DeepSeek Harness 版本还没有经过 Coda 验证，为避免行为不一致，暂不启动它。新版本要等 Coda 验证后随更新放行；现在可以安装已验证的版本：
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
      {{ status?.error || "请先在本机安装 DeepSeek Harness（需要 Node.js ≥ 24.9），或在下方指定 dsh 可执行文件的绝对路径：" }}
    </p>

    <div class="dshGuideCommand">
      <code class="dshGuideCode">{{ installCommand }}</code>
      <actionButton variant="ghost" size="small" @click="copyCommand">{{ copied ? "已复制" : "复制" }}</actionButton>
    </div>

    <p class="dshGuideNote">安装或更新到支持的版本后，原来的 DeepSeek Harness 会话会重新出现在左栏。</p>

    <div class="dshGuidePath">
      <textInput
        v-model="pathDraft"
        size="small"
        placeholder="例如 /usr/local/bin/dsh 或 C:\Users\…\AppData\Roaming\npm\dsh.cmd"
        aria-label="dsh 可执行文件绝对路径"
        @keydown.enter.prevent="applyPath" />
      <actionButton variant="ink" size="small" :disabled="store.loadingStatus.value" @click="applyPath">
        保存并重检
      </actionButton>
    </div>

    <div class="dshGuideActions">
      <actionButton size="small" variant="secondary" :disabled="store.loadingStatus.value" @click="store.refreshStatus(true)">
        重新检测
      </actionButton>
      <actionButton size="small" variant="secondary" @click="emit('switchToCoda')">
        切回 Coda 内核
      </actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useHost } from "../host";
import type { AcpSessionStore } from "./acpSession";
import deepseekLogo from "./deepseekLogo.svg";

const props = defineProps<{
  store: AcpSessionStore;
}>();

const emit = defineEmits<{
  switchToCoda: [];
}>();

const {
  toast,
  remote,
  components: { actionButton, textInput },
} = useHost();

// 状态里没有支持版本表（还没探测到 dsh）时，引导安装当前首批验证过的版本。
const fallbackVersion = "0.2.2-rc.5";

const status = computed(() => props.store.status.value);
const versionBlocked = computed(() => props.store.versionBlocked.value);
const verified = computed(() => status.value?.versionCheck?.verified ?? []);
const currentVersion = computed(() => status.value?.versionCheck?.current || status.value?.binaryVersion || "");
const installCommand = computed(() => `npm i -g @deepseek-ai/dsh@${verified.value[0] ?? fallbackVersion}`);
const title = computed(() => {
  if (versionBlocked.value) return "此版本的 DeepSeek Harness 暂未验证";
  return status.value?.binaryPath ? "DeepSeek Harness 暂不可用" : "未检测到 DeepSeek Harness（dsh）";
});

const pathDraft = ref("");
watch(
  () => status.value?.configuredPath,
  path => {
    pathDraft.value = path ?? "";
  },
  { immediate: true },
);

const copied = ref(false);
let copyTimer: ReturnType<typeof setTimeout> | undefined;

async function copyCommand() {
  try {
    if (remote.writeClipboard) await remote.writeClipboard(installCommand.value);
    else await navigator.clipboard.writeText(installCommand.value);
    copied.value = true;
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => { copied.value = false; }, 1600);
  } catch { /* 忽略剪贴板异常 */ }
}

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
  margin: auto;
  box-sizing: border-box;
  max-width: 480px;
  width: 100%;
  padding: var(--uiSpace20);
  border-radius: var(--uiRadiusMd);
  border: 1px solid var(--uiBorderDefault);
  background: var(--uiFillSubtle);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .dshGuideHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiTextPrimary);

    h3 {
      margin: 0;
      font-size: 15px;
      font-weight: 600;
    }
  }

  .dshGuideLogo {
    flex-shrink: 0;
  }

  .tabularNums {
    font-variant-numeric: tabular-nums;
  }

  .dshGuideDesc {
    margin: 0;
    font-size: 13px;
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
      font-size: 13px;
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

  .dshGuideCommand {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace6) var(--uiSpace6) var(--uiSpace6) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);

    .dshGuideCode {
      flex: 1;
      min-width: 0;
      font-family: var(--uiFontMono);
      font-size: 12px;
      color: var(--uiTextPrimary);
      overflow-wrap: anywhere;
      user-select: all;
    }
  }

  .dshGuidePath {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    > :first-child {
      flex: 1;
    }
  }

  .dshGuideActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }
}
</style>

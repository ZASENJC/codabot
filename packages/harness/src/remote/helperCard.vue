<template>
  <section v-if="visible" class="helperCard" aria-label="远端助手确认">
    <div class="helperHead">
      <strong>是否启用远端助手？</strong>
      <span class="helperSize">{{ sizeText }}</span>
    </div>
    <p class="helperText">
      助手是一个很小的程序，让这台服务器上的文件改动可以实时同步、大文件只传变化的部分。它只在你连接期间运行，连接断开或应用退出时随通道一起退出，不会作为服务常驻，也不会修改服务器的其他设置。
    </p>
    <p class="helperText">位置：<code>{{ status?.location }}</code>（只写入这一个缓存目录，可在主机设置里一键清理）。不启用也完全可用，同步会改用不需要安装任何东西的方式，速度稍慢。</p>
    <p v-if="error" class="helperError" role="alert">{{ error }}</p>
    <div class="helperActions">
      <actionButton variant="ink" size="small" :loading="busy" @click="choose('allowed')">允许</actionButton>
      <actionButton variant="secondary" size="small" :disabled="busy" @click="choose('declined')">不使用</actionButton>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import type { HarnessRemoteHelperStatus } from "@coda/contracts/harnessRemote";
import { errorMessage, getHelper, setHelperConsent } from "./remoteApi";

// 「远端助手确认」卡（设计 §6.10、§7.1）：每台主机连接后、尚未表态时显示；选择后不再出现，可在之后随时改。
const props = defineProps<{ hostId: string }>();

const status = ref<HarnessRemoteHelperStatus>();
const busy = ref(false);
const error = ref("");

const visible = computed(() => status.value?.consent === "unset");
const sizeText = computed(() => {
  const bytes = status.value?.artifact?.sizeBytes ?? 0;
  if (!bytes) return "约 1–2 MiB";
  return bytes >= 1024 * 1024 ? `约 ${(bytes / 1024 / 1024).toFixed(1)} MiB` : `约 ${Math.max(1, Math.round(bytes / 1024))} KiB`;
});

onMounted(async () => {
  try {
    status.value = await getHelper(props.hostId);
  } catch {
    status.value = undefined;
  }
});

async function choose(consent: "allowed" | "declined") {
  busy.value = true;
  error.value = "";
  try {
    status.value = await setHelperConsent(props.hostId, consent);
  } catch (e) {
    error.value = errorMessage(e, "保存选择失败");
  } finally {
    busy.value = false;
  }
}
</script>

<style lang="scss" scoped>
.helperCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  margin: var(--uiSpace6) var(--uiSpace8) 0;
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);

  .helperHead {
    display: flex;
    align-items: baseline;
    gap: var(--uiSpace8);
    color: var(--uiTextPrimary);
  }

  .helperSize {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .helperText,
  .helperError {
    margin: 0;
  }

  .helperError {
    color: var(--uiDangerText);
  }

  .helperActions {
    display: flex;
    gap: var(--uiSpace8);
  }
}
</style>

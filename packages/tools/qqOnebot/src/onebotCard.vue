<template>
  <el-card class="qqOnebotCard" shadow="never" @keydown.stop @keyup.stop>
    <div class="cardHeader">
      <span class="cardTitle">QQ三方连接器</span>
      <el-tag size="small" :type="tagType">{{ statusLabel }}</el-tag>
    </div>
    <p v-if="summaryText" class="summaryText">{{ summaryText }}</p>
    <div v-if="qrDataUrl && !isConnected" class="qrBox">
      <img class="qrImage" :src="qrDataUrl" alt="QQ 扫码登录二维码" />
      <p class="qrHint">请使用手机 QQ 扫描二维码确认登录（单会话绑定单账号）</p>
      <el-button size="small" :loading="refreshing" @click="refreshQr">刷新二维码</el-button>
    </div>
  </el-card>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import axios from "axios";
import { ElButton, ElCard, ElTag } from "element-plus";
import "element-plus/es/components/base/style/css";
import "element-plus/es/components/button/style/css";
import "element-plus/es/components/card/style/css";
import "element-plus/es/components/tag/style/css";
import type { ToolCall } from "@coda/tools-scaffold/runtime";
import type { QqConnectionStatus } from "./onebotTypes";

const props = defineProps<{ tool: ToolCall }>();
const liveStatus = ref<QqConnectionStatus>();
const refreshing = ref(false);
let pollTimer: ReturnType<typeof setTimeout> | undefined;
let unmounted = false;

const parsed = computed<Record<string, unknown> | undefined>(() => {
  if (!props.tool.result) return undefined;
  try {
    const data = JSON.parse(props.tool.result);
    return data && typeof data === "object" ? (data as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
});

const isQrFlow = computed(() =>
  props.tool.args?.action === "startQr" || parsed.value?.action === "startQr",
);

const isConnected = computed(() =>
  liveStatus.value?.connected === true || parsed.value?.connected === true,
);

const qrDataUrl = computed(() => {
  if (liveStatus.value?.qrDataUrl?.startsWith("data:image/")) {
    return liveStatus.value.qrDataUrl;
  }
  const url = parsed.value?.qrDataUrl;
  return typeof url === "string" && url.startsWith("data:image/") ? url : "";
});

const statusLabel = computed(() => {
  if (props.tool.status === "running") return "执行中…";
  if (props.tool.status === "error") return "操作失败";
  if (liveStatus.value?.phase === "ready" || isConnected.value) return "已连接";
  if (liveStatus.value?.phase === "expired") return "二维码已过期";
  if (qrDataUrl.value) return "等待手机 QQ 扫码";
  if (parsed.value?.sentAs) return "已就绪";
  return "已完成";
});

const tagType = computed(() => {
  if (props.tool.status === "error" || liveStatus.value?.phase === "expired") return "danger";
  if (isConnected.value || parsed.value?.sentAs) return "success";
  if (qrDataUrl.value) return "warning";
  return "info";
});

const summaryText = computed(() => {
  if (props.tool.status === "error") return props.tool.result || "调用失败";
  if (liveStatus.value?.connected && liveStatus.value.account) {
    return `已连接 QQ 账号：${liveStatus.value.account.nickname}（${liveStatus.value.account.id}）`;
  }
  if (liveStatus.value?.message) {
    return liveStatus.value.message;
  }
  const r = parsed.value;
  if (!r) return "";
  if (typeof r.message === "string" && r.message) return r.message;
  if (typeof r.selfNickname === "string" && r.connected === true) {
    return `已连接 QQ 账号：${r.selfNickname}${r.selfId ? `（${String(r.selfId)}）` : ""}`;
  }
  if (typeof r.sentAs === "string" && typeof r.chatKey === "string") {
    return `已向 ${r.chatKey} 发送消息${r.messageId ? `（msgId: ${String(r.messageId)}）` : ""}`;
  }
  if (r.action === "setReplyPolicy") {
    const groups = Array.isArray(r.proactiveGroupWhitelist) && r.proactiveGroupWhitelist.length ? r.proactiveGroupWhitelist.join("、") : "无";
    return `已更新回复策略：被@回复 ${String(r.autoReplyProbability ?? 100)}%，主动回复 ${String(r.proactiveReplyProbability ?? 0)}%，白名单群：${groups}`;
  }
  return "";
});

async function pollStatus() {
  if (unmounted || !isQrFlow.value || isConnected.value) return;
  try {
    const response = await axios.post(
      "/api/tools/action",
      { name: "qqOnebot", action: "status", input: {} },
      { headers: { "x-coda-workspace": "1" } },
    );
    if (response.data?.code === 200 && response.data.data) {
      liveStatus.value = response.data.data as QqConnectionStatus;
    }
  } catch {}
  if (!unmounted && isQrFlow.value && !isConnected.value && liveStatus.value?.phase !== "expired" && liveStatus.value?.phase !== "error") {
    pollTimer = setTimeout(() => void pollStatus(), 2000);
  }
}

async function refreshQr() {
  if (refreshing.value) return;
  refreshing.value = true;
  if (pollTimer) clearTimeout(pollTimer);
  try {
    const response = await axios.post(
      "/api/tools/action",
      { name: "qqOnebot", action: "refreshQr", input: {} },
      { headers: { "x-coda-workspace": "1" } },
    );
    if (response.data?.code === 200 && response.data.data) {
      liveStatus.value = response.data.data as QqConnectionStatus;
      pollTimer = setTimeout(() => void pollStatus(), 2000);
    }
  } catch {} finally {
    refreshing.value = false;
  }
}

onMounted(() => {
  if (isQrFlow.value) {
    pollTimer = setTimeout(() => void pollStatus(), 1500);
  }
});

onBeforeUnmount(() => {
  unmounted = true;
  if (pollTimer) clearTimeout(pollTimer);
});
</script>

<style scoped lang="scss">
.qqOnebotCard {
  .cardHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;

    .cardTitle {
      font-weight: 600;
    }
  }

  .summaryText {
    margin: 8px 0 0;
    font-size: 13px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .qrBox {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    margin-top: 12px;

    .qrImage {
      display: block;
      width: 200px;
      height: 200px;
      object-fit: contain;
      border-radius: 8px;
      background: #ffffff;
      padding: 6px;
    }

    .qrHint {
      margin: 0;
      font-size: 12px;
      color: var(--el-text-color-secondary);
      text-align: center;
    }
  }
}
</style>

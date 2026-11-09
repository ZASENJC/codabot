<template>
  <el-card class="qqOfficialCard" shadow="never" @keydown.stop @keyup.stop>
    <div class="cardHeader">
      <span class="cardTitle">QQ 官方机器人</span>
      <el-tag size="small" :type="tagType">{{ statusLabel }}</el-tag>
    </div>
    <p v-if="summaryText" class="summaryText">{{ summaryText }}</p>
    <div v-if="qrDataUrl" class="qrBox">
      <img class="qrImage" :src="qrDataUrl" alt="QQ 官方机器人扫码绑定二维码" />
      <p class="qrHint">请使用手机 QQ 扫描二维码选择机器人并确认授权（单会话绑定单账号）</p>
    </div>
  </el-card>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { ElCard, ElTag } from "element-plus";
import "element-plus/es/components/base/style/css";
import "element-plus/es/components/card/style/css";
import "element-plus/es/components/tag/style/css";
import type { ToolCall } from "@coda/tools-scaffold/runtime";

const props = defineProps<{ tool: ToolCall }>();

const parsed = computed<Record<string, unknown> | undefined>(() => {
  if (!props.tool.result) return undefined;
  try {
    const data = JSON.parse(props.tool.result);
    return data && typeof data === "object" ? (data as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
});

const qrDataUrl = computed(() => {
  const url = parsed.value?.qrDataUrl;
  return typeof url === "string" && url.startsWith("data:image/") ? url : "";
});

const statusLabel = computed(() => {
  if (props.tool.status === "running") return "执行中…";
  if (props.tool.status === "error") return "操作失败";
  if (qrDataUrl.value) return "等待手机 QQ 扫码";
  if (parsed.value?.connected === true || parsed.value?.ok === true) return "已就绪";
  return "已完成";
});

const tagType = computed(() => {
  if (props.tool.status === "error") return "danger";
  if (qrDataUrl.value) return "warning";
  if (parsed.value?.connected === true || parsed.value?.ok === true) return "success";
  return "info";
});

const summaryText = computed(() => {
  if (props.tool.status === "error") return props.tool.result || "调用失败";
  const r = parsed.value;
  if (!r) return "";
  if (typeof r.message === "string" && r.message) return r.message;
  if (typeof r.selfNickname === "string" && r.connected === true) {
    return `已连接官方机器人：${r.selfNickname}${r.selfId ? `（ID: ${String(r.selfId)}）` : ""}`;
  }
  if (r.ok === true && typeof r.chatKey === "string") {
    return `已向 ${r.chatKey} 发送消息${r.messageId ? `（msgId: ${String(r.messageId)}）` : ""}`;
  }
  if (typeof r.savedPath === "string") {
    return `已保存图片至工作区：${r.savedPath}`;
  }
  return "";
});
</script>

<style scoped lang="scss">
.qqOfficialCard {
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

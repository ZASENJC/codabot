<template>
  <div class="botProgress" role="status">
    <transition name="progressFade">
      <span v-if="summary" class="progressText">{{ summary }}</span>
    </transition>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { botTools, harnessTools, hostTools } from "@coda/bot";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import type { AgentMessage } from "@/components/agent/types";

// 输入框上方的一行纯文字进度：回复进行中显示当前这一步的摘要，正文开始流出后消失。思考全文不显示，也不能展开。
const { messages, running, compacting } = defineProps<{ messages: AgentMessage[]; running: boolean; compacting: boolean }>();
const thinking = "正在思考";
const toolLabels: Record<string, string> = {
  [harnessTools.list]: "正在查看最近工程",
  [harnessTools.open]: "正在打开 Work",
  [botTools.list]: "正在查看其他 Coda",
  [botTools.read]: "正在读取对话",
  [botTools.message]: "正在等回复",
  [botTools.routine]: "正在设置例行任务",
  read: "正在读取文件",
  ls: "正在查看文件",
  write: "正在写文件",
  edit: "正在修改文件",
  downloadImage: "正在下载图片",
  generateImage: "正在生成图片",
  generateVideo: "正在生成视频",
  generateAudio: "正在生成音频",
  generateMusic: "正在生成音乐",
  web_search: "正在搜索",
  web_fetch: "正在读取网页",
  memory: "正在查看记忆",
  [hostTools.bash]: "正在运行命令",
  [hostTools.otherMemory]: "正在读取其他 Agent 的记忆",
};

function plainText(text: string) {
  return text.replace(/^(?:#{1,6}\s+|>\s*|[-*]\s+|\d+\.\s+)/, "").replace(/[*_`]/g, "").trim();
}

// ACT: 摘要从思考文本本地提取，不额外调用模型、不多耗算力：优先取最新的小标题，否则取最新一段写完的第一句。
// 没有写完的句子时显示“正在思考”，文字不会逐字跳动。要更准确时可改由服务端生成摘要。
function summarize(text: string) {
  const lines = text.split("\n").map(line => line.trim()).filter(Boolean);
  for (const line of [...lines].reverse()) {
    const title = /^#{1,6}\s+(.+)$|^\*\*(.+?)\*\*/.exec(line);
    if (title) return plainText(title[1] ?? title[2]!).replace(/[：:]$/, "");
    const sentence = /^.+?(?:[。！？!?；;]|\.(?=\s|$))/.exec(plainText(line));
    if (sentence) return sentence[0].replace(/[。；;.]$/, "");
  }
  return "";
}

function toolSummary(tool: AgentToolCall) {
  if (tool.status !== "running") return thinking;
  if (tool.question) return tool.question.permission ? "等你授权" : "等你回答";
  try {
    const { status } = JSON.parse(typeof tool.result === "string" ? tool.result : "") as { status?: unknown };
    if (typeof status === "string" && status) return `正在调用 ${status}`;
  } catch { /* 结果还不是 JSON，用工具自己的文案 */ }
  return toolLabels[tool.name] ?? `正在调用 ${tool.name}`;
}

const summary = computed(() => {
  if (compacting) return "正在压缩上下文";
  if (!running) return "";
  const reply = messages.at(-1);
  if (reply?.role !== "assistant") return thinking;
  const part = reply.parts?.findLast(item => item.type === "tool" && item.tool.status === "running") ?? reply.parts?.at(-1);
  if (part?.type === "text") return part.content ? "" : thinking;
  if (part?.type === "tool") return toolSummary(part.tool);
  return (part && summarize(part.content)) || thinking;
});
</script>

<style scoped lang="scss">
// 高度常驻，进度出现或消失时消息区和输入框都不跳动；文字对齐输入框里的文字。
.botProgress {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  box-sizing: border-box;
  height: 28px;
  margin: 0 12px 4px;
  padding-left: 52px;

  .progressText {
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.progressFade-enter-active, .progressFade-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseStandard); }
.progressFade-enter-from, .progressFade-leave-to { opacity: 0; }
</style>

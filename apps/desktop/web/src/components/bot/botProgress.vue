<template>
  <div class="botProgress" role="status">
    <!-- 每换一句，旧的上移淡出、新的从下方弹入。文字上有循环动画，指明只等过渡，否则 Vue 会按循环动画的时长才移除。 -->
    <transition name="progressSwap" type="transition">
      <span v-if="summary" :key="summary" class="progressText">{{ summary }}</span>
    </transition>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import type { AgentMessage } from "@/components/agent/types";
import { toolLabel } from "./botToolLabels";

// 输入框上方的一行纯文字进度：回复进行中显示当前这一步的摘要，正文开始流出后消失。思考全文不显示，也不能展开。
const { messages, running, compacting } = defineProps<{ messages: AgentMessage[]; running: boolean; compacting: boolean }>();
const thinking = "正在思考";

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
  if (tool.question && !tool.question.answered) return tool.question.permission ? "等你授权" : tool.question.modelChoice ? "等你选模型" : "等你回答";
  try {
    const { status } = JSON.parse(typeof tool.result === "string" ? tool.result : "") as { status?: unknown };
    if (typeof status === "string" && status) return `正在调用 ${status}`;
  } catch { /* 结果还不是 JSON，用工具自己的文案 */ }
  return toolLabel(tool.name, "running");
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

  // 一道明暗变化持续扫过文字，表示还在进行；两端同色，循环时没有接缝。
  .progressText {
    min-width: 0;
    overflow: hidden;
    background: linear-gradient(90deg, var(--uiTextSecondary) 30%, var(--uiTextPrimary) 50%, var(--uiTextSecondary) 70%) 0 0 / 200% 100%;
    background-clip: text;
    color: transparent;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-overflow: ellipsis;
    white-space: nowrap;
    animation: progressShade 2s linear infinite;
  }
}

.progressSwap-enter-active { transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo), transform var(--uiDurationSpring) var(--uiEaseSpring); }
// 离开的一句叠在原位淡出，不占位置。
.progressSwap-leave-active {
  position: absolute;
  max-width: calc(100% - 52px);
  transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationBase) var(--uiEaseExit);
}
.progressSwap-enter-from { opacity: 0; transform: translateY(8px); }
.progressSwap-leave-to { opacity: 0; transform: translateY(-8px); }

@keyframes progressShade {
  from { background-position: 200% 0; }
  to { background-position: 0 0; }
}

@media (prefers-reduced-motion: reduce) {
  .botProgress .progressText {
    background: none;
    color: var(--uiTextSecondary);
    animation: none;
  }
}
</style>

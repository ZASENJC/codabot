<template>
  <!-- 群聊里交给成员的消息：运行期间与无回复完成时不占位，产出回复正文或失败时以成员身份显示。 -->
  <div v-if="memberReply" class="memberMessage">
    <!-- 左键进入和这位成员的单聊，右键弹出 @ 与详情菜单，由 botChat 统一处理。 -->
    <button type="button" class="memberAvatar" :data-member-file="target!.file" :aria-label="`打开和 ${target!.name} 的对话`" :title="`左键打开对话，右键 @${target!.name} 或查看详情`">
      <botAvatar :file="target!.file" :size="28" />
    </button>
    <div v-if="replyBubbles.length" class="memberBubbles">
      <div v-for="(segment, index) in replyBubbles" :key="index" class="memberBody" :style="{ '--bubbleIndex': Math.min(index, 8) }">
        <span v-if="index === 0" class="memberName">{{ target!.name }}</span>
        <messageMarkdown :content="segment" :directory="directory" :workspace="targetBot?.workspace" :storeId="targetBot?.storeId" />
      </div>
    </div>
    <div v-else class="memberBody">
      <span class="memberName">{{ target!.name }}</span>
      <messageMarkdown v-if="reply" :content="reply" :directory="directory" :workspace="targetBot?.workspace" :storeId="targetBot?.storeId" />
      <p v-else class="memberStatus" role="alert">{{ errorText }}</p>
    </div>
  </div>
  <div v-else-if="!hiddenGroupMessage" class="botToolLine" :data-status="tool.status">
    <button
      type="button"
      class="lineToggle"
      v-bind="fileDataset(toolFile)"
      :title="toolFile?.absolutePath"
      :aria-expanded="detail ? expanded : undefined"
      :disabled="!detail && !(tool.status === 'success' && toolFile)"
      @click="onLineClick">
      <!-- 状态变化时图标重新挂载，回复进行中由样式弹一下。 -->
      <component :is="icon" :key="tool.status" class="lineIcon" :size="14" aria-hidden="true" />
      <span class="lineLabel">{{ label }}</span>
      <span v-if="target" class="lineTarget"><botAvatar :file="target.file" :size="16" />{{ target.name }}</span>
      <span v-if="suffix" class="lineSuffix">{{ suffix }}</span>
      <span v-if="toolElapsed" class="lineElapsed">{{ toolElapsed }}</span>
    </button>
    <div v-if="expanded && detail" class="lineDetail">
      <messageMarkdown :content="detail" :directory="effectiveDirectory" :workspace="effectiveWorkspace" :storeId="effectiveStoreId" />
    </div>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { IconAlertCircle, IconBook, IconClock, IconCopy, IconFlask, IconFolder, IconMessageForward, IconPhoto, IconTool, IconUsers } from "@tabler/icons-vue";
import { botTools, hostTools, scienceTools } from "@coda/bot";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { useAgentScope } from "@/components/agent/scope";
import messageMarkdown from "@/components/messageMarkdown.vue";
import { toast } from "@/components/ui/toast";
import { fileDataset, openDialogFile, resolveDialogFile } from "@/lib/codaFiles";
import botAvatar from "./botAvatar.vue";
import { splitBotReplyBubbles } from "./botReplyBubbles";
import { findBotByRef } from "./botState";
import { formatElapsed, latestToolOutputLine, toolActionFromArgs, toolLabel } from "./botToolLabels";

const { tool, directory, workspace, storeId } = defineProps<{ tool: AgentToolCall; directory?: string; workspace?: string; storeId?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();
const scope = useAgentScope();
const effectiveDirectory = computed(() => directory ?? scope.directory());
const effectiveStoreId = computed(() => storeId ?? scope.storeId?.());
const effectiveWorkspace = computed(() => workspace ?? (storeId !== undefined ? undefined : scope.workspace?.()));
const expanded = ref(false);
const toolElapsedSeconds = ref(0);
let elapsedTimer: ReturnType<typeof setInterval> | undefined;

function stopElapsedTimer() {
  if (!elapsedTimer) return;
  clearInterval(elapsedTimer);
  elapsedTimer = undefined;
}

watch(() => tool.status, status => {
  stopElapsedTimer();
  toolElapsedSeconds.value = 0;
  if (status === "success" && tool.name === hostTools.bash) expanded.value = false;
  if (status !== "running") return;
  const startedAt = Date.now();
  elapsedTimer = setInterval(() => {
    toolElapsedSeconds.value = Math.max(0, Math.floor((Date.now() - startedAt) / 1000));
  }, 1000);
}, { immediate: true });

onBeforeUnmount(stopElapsedTimer);

// 单个工具持续运行满 5 秒后显示已耗时，结束后收起，不留历史数字。
const toolElapsed = computed(() => tool.status === "running" && toolElapsedSeconds.value >= 5 ? formatElapsed(toolElapsedSeconds.value) : "");

type Details = { bot?: unknown; fromBot?: unknown; name?: unknown; displayName?: unknown; file?: unknown; storeId?: unknown; group?: unknown; reply?: unknown; status?: unknown; progress?: unknown; action?: unknown; title?: unknown; targetPath?: unknown; docPath?: unknown; artifactPath?: unknown; workspace?: unknown; activeDirectory?: unknown };
const args = computed(() => (tool.args && typeof tool.args === "object" ? tool.args : {}) as { bot?: unknown; fromBot?: unknown; name?: unknown; displayName?: unknown; message?: unknown; action?: unknown; title?: unknown; path?: unknown; sourcePath?: unknown; targetPath?: unknown; target?: unknown; output?: unknown; outputPath?: unknown; directory?: unknown; command?: unknown; query?: unknown; url?: unknown; label?: unknown; suffix?: unknown });
// 运行中与完成后的结果都是 JSON；失败时结果是错误文字。
const details = computed(() => {
  try {
    const value: unknown = JSON.parse(typeof tool.result === "string" ? tool.result : "");
    return (value && typeof value === "object" ? value : {}) as Details;
  } catch { return {} as Details; }
});
const text = (value: unknown) => typeof value === "string" && value ? value : undefined;
const reply = computed(() => text(details.value.reply));
const replyBubbles = computed(() => (reply.value ? splitBotReplyBubbles(reply.value, false) : []));
const failed = computed(() => tool.status === "error" || tool.status === "interrupted");
const errorText = computed(() => tool.status === "interrupted" ? "已中断" : text(tool.result) ?? "未完成");
const targetBot = computed(() => {
  if (tool.name !== botTools.message && tool.name !== botTools.read && tool.name !== botTools.copy) return undefined;
  const ref = text(details.value.file) ?? text(args.value.bot) ?? text(details.value.storeId) ?? text(args.value.fromBot);
  if (!ref) return undefined;
  return findBotByRef(ref, { singleOnly: tool.name === botTools.message || tool.name === botTools.copy });
});
function readableBotFallback(ref: string): string {
  const trimmed = ref.trim().replace(/^@+/, "").trim();
  if (!trimmed || /\.jsonl$/i.test(trimmed) || /^cd-[0-9a-f-]{8,}$/i.test(trimmed)) return "Coda";
  return trimmed;
}
const target = computed(() => {
  if (tool.name !== botTools.message && tool.name !== botTools.read && tool.name !== botTools.copy) return undefined;
  const ref = text(details.value.file) ?? text(args.value.bot) ?? text(details.value.storeId) ?? text(args.value.fromBot);
  if (!ref) return undefined;
  const matched = targetBot.value;
  return { file: matched?.file ?? ref, name: text(details.value.bot) ?? text(details.value.fromBot) ?? text(details.value.name) ?? matched?.name ?? readableBotFallback(ref) };
});
const inGroupScope = computed(() => tool.name === botTools.message && (details.value.group === true || scope.group?.() === true));
const hiddenGroupMessage = computed(() => inGroupScope.value && (tool.status === "running" || (!failed.value && !reply.value)));
const isGroupMemberTarget = computed(() =>
  tool.name === botTools.message
  && (details.value.group === true || (scope.group?.() === true && Boolean(targetBot.value && !targetBot.value.members))),
);
const memberReply = computed(() => isGroupMemberTarget.value && !hiddenGroupMessage.value && Boolean(target.value));
const subStatus = computed(() => {
  const status = text(details.value.status);
  const stage = text(details.value.progress);
  const action = status ? toolLabel(status, "running") : "";
  if (stage && action && stage !== action) return `${stage} · ${action}`;
  return stage || action || "";
});
const action = computed(() => text(details.value.action) ?? toolActionFromArgs(tool.name, tool.args));
const icon = computed(() => failed.value ? IconAlertCircle
  : {
      [botTools.list]: IconUsers, [botTools.read]: IconBook, [botTools.message]: IconMessageForward, [botTools.copy]: IconCopy,
      [botTools.routine]: IconClock, [botTools.avatar]: IconPhoto, [botTools.workspace]: IconFolder, [botTools.groupMembers]: IconUsers,
      [scienceTools.literatureSearch]: IconFlask, [scienceTools.literatureFeed]: IconFlask, [scienceTools.zoteroLibrary]: IconBook,
      [scienceTools.listScienceProjects]: IconFolder, [scienceTools.createScienceProject]: IconFolder, [scienceTools.scienceKnowledge]: IconBook, [scienceTools.scienceManuscript]: IconBook,
      [scienceTools.runScienceFigure]: IconFlask, [scienceTools.scienceOcrWorkflow]: IconBook,
      codaNotice: IconMessageForward,
    }[tool.name] ?? IconTool);
const label = computed(() => {
  if (tool.name === "codaNotice") return text(args.value.label) ?? "QQ触发了对话";
  const state = tool.status === "running" ? "running" : failed.value ? "failed" : "done";
  if (tool.name === botTools.message) return { running: "正在等回复", failed: "没能发消息给", done: "已发消息给" }[state];
  if (tool.name === botTools.routine && state === "done") return { save: "已更新 例行任务", remove: "已删除 例行任务" }[action.value ?? ""] ?? "查看了例行任务";
  return toolLabel(tool.name, state, action.value);
});
const generatedPathMatch = computed(() => {
  if (typeof tool.result !== "string") return undefined;
  if (tool.name === "generateImage" || tool.name === "generateVideo" || tool.name === "generateAudio") {
    return /^工作区文件：(.+)$/m.exec(tool.result)?.[1]?.trim();
  }
  if (tool.name === "downloadImage") {
    return /^图片已保存到工作区：(.+)$/m.exec(tool.result)?.[1]?.trim();
  }
  return undefined;
});
const rawToolFilePath = computed(() => {
  if (generatedPathMatch.value) return generatedPathMatch.value;
  if (tool.name === "write" || tool.name === "edit" || tool.name === "read") return text(args.value.path);
  if (tool.name === botTools.copy) return text(details.value.targetPath) ?? text(args.value.targetPath);
  if (tool.name === "workspaceFiles") {
    const act = action.value;
    if (act === "writeBinary" || act === "mkdir") return text(args.value.path);
    if (act === "rename") return text(args.value.target) ?? text(args.value.path);
    return undefined;
  }
  if (tool.name === "ffmpeg") return text(args.value.output) ?? text(args.value.outputPath);
  if (tool.name === "pluginBuilder") return text(details.value.docPath);
  return undefined;
});
const toolFile = computed(() => {
  if (tool.status !== "success" || !rawToolFilePath.value) return undefined;
  return resolveDialogFile(rawToolFilePath.value, {
    directory: effectiveDirectory.value,
    workspace: effectiveWorkspace.value,
    storeId: effectiveStoreId.value,
  });
});
const liveBashLine = computed(() => tool.status === "running" && tool.name === hostTools.bash ? latestToolOutputLine(tool.result, 60) : "");
// 行尾补上这次操作的对象，和协作行里的对话对象一样一眼看出做了什么；长耗时命令执行中附带最新一行输出。
const suffix = computed(() => {
  if (tool.name === "codaNotice") return text(args.value.suffix);
  if (tool.name === botTools.message) return tool.status === "running" && subStatus.value ? subStatus.value : undefined;
  if (tool.name === botTools.routine) return tool.status !== "running" && action.value === "save" ? text(details.value.title) ?? text(args.value.title) : undefined;
  if (tool.name === botTools.workspace) return text(details.value.workspace) ?? text(args.value.directory) ?? text(details.value.activeDirectory);
  if (tool.name === botTools.copy) return text(details.value.targetPath) ?? text(args.value.targetPath) ?? text(args.value.sourcePath);
  if (tool.name === "pluginBuilder") return text(details.value.displayName) ?? text(args.value.displayName) ?? text(details.value.artifactPath) ?? text(args.value.name);
  if (generatedPathMatch.value) return generatedPathMatch.value;
  if (tool.name === hostTools.bash && liveBashLine.value) return [text(args.value.command), liveBashLine.value].filter(Boolean).join(" · ");
  const { path, command, query, url, title, directory: dirArg } = args.value;
  return text(path) ?? text(command) ?? text(query) ?? text(url) ?? text(details.value.title) ?? text(title) ?? text(dirArg);
});
const detail = computed(() => {
  if (failed.value) return errorText.value;
  if (tool.name === hostTools.bash && tool.status === "running" && text(tool.result)) {
    return `~~~text\n${String(tool.result).slice(-4000)}\n~~~`;
  }
  if (tool.name !== botTools.message) return undefined;
  const message = text(args.value.message);
  return [message && `**发出**\n\n${message}`, reply.value && `**回复**\n\n${reply.value}`].filter(Boolean).join("\n\n") || undefined;
});

async function onLineClick() {
  if (detail.value) {
    expanded.value = !expanded.value;
    return;
  }
  if (tool.status === "success" && toolFile.value) {
    if (scope.previewDocument?.(toolFile.value)) return;
    try {
      await openDialogFile(toolFile.value);
    } catch (error) {
      const message = axios.isAxiosError<{ message?: string }>(error)
        ? error.response?.data?.message || "无法打开此文件"
        : error instanceof Error && error.message ? error.message : "无法打开此文件";
      toast.error(message);
    }
  }
}
</script>

<style scoped lang="scss">
.botToolLine {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace4) 0;

  .lineToggle {
    // 保持一行：动作文案不压缩，行尾的命令、路径过长时截断，不另起一行铺满宽度。
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    max-width: 100%;
    padding: 4px 10px;
    border: none;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    cursor: pointer;
    transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

    &:hover:not(:disabled), &:focus-visible { outline: none; background: var(--uiFillSubtle); }
    &:active:not(:disabled) { transform: scale(0.96); transition-duration: var(--uiDurationInstant); }
    &:disabled { cursor: default; }

    > svg, > span:not(.lineSuffix) { flex-shrink: 0; white-space: nowrap; }

    .lineTarget {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      color: var(--uiTextPrimary);
    }

    .lineSuffix {
      min-width: 0;
      max-width: 100%;
      overflow: hidden;
      color: var(--uiTextTertiary);
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .lineElapsed {
      color: var(--uiTextTertiary);
      font-variant-numeric: tabular-nums;
    }
  }

  &[data-status="error"] .lineToggle,
  &[data-status="interrupted"] .lineToggle { color: var(--uiDangerText); }

  // 运行中的动作文案和输入框上方的进度一样，有一道明暗循环扫过。
  &[data-status="running"] .lineLabel {
    background: linear-gradient(90deg, var(--uiTextSecondary) 30%, var(--uiTextPrimary) 50%, var(--uiTextSecondary) 70%) 0 0 / 200% 100%;
    background-clip: text;
    color: transparent;
    animation: lineShade var(--uiDurationShimmer) linear infinite;
  }

  .lineDetail {
    align-self: stretch;
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    font-size: var(--uiFontBodySm);
    transform-origin: center top;
    animation: detailOpen var(--uiDurationSlow) var(--uiEaseOutExpo) both;
  }
}

// 回复进行中图标弹出、失败时一晃，依赖祖先的 streamingMessage，写在 messageList.vue 的全局样式里
// （scoped 样式里的 :global(祖先) 会把整条选择器编译成祖先本身）。

@keyframes lineShade {
  from { background-position: 200% 0; }
  to { background-position: 0 0; }
}

@keyframes detailOpen {
  from { opacity: 0; transform: translateY(-4px) scale(0.98); }
}

@media (prefers-reduced-motion: reduce) {
  .botToolLine[data-status="running"] .lineLabel { background: none; color: inherit; animation: none; }
}

.memberMessage {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace4) 0;

  .memberAvatar {
    display: inline-flex;
    flex-shrink: 0;
    padding: 2px;
    margin: -2px;
    border: none;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

    &:hover { transform: scale(1.08); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); transform: scale(1.08); }
  }

  .memberBubbles {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--uiSpace8);
    min-width: 0;
    max-width: 85%;

    > .memberBody {
      max-width: 100%;
    }
  }

  .memberBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    min-width: 0;
    max-width: 85%;
    box-sizing: border-box;
    padding: 8px 12px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiChatBubbleAssistant, var(--uiFillSubtle));
    box-shadow: none;
  }

  .memberName {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }

  .memberStatus {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }
}
</style>

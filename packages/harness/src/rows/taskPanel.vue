<template>
  <div class="taskPanel" data-text-links>
    <template v-if="kind === 'subagent'">
      <div class="panelBar" data-quote-skip="1">
        <div v-if="tabs.length > 1 || current !== 'result'" class="panelTabs" role="tablist" aria-label="子代理详情">
          <button
            v-for="tab in tabs"
            :key="tab.key"
            type="button"
            role="tab"
            class="panelTab"
            :class="{ active: tab.key === current }"
            :aria-selected="tab.key === current"
            @click="picked = tab.key">
            {{ tab.label }}
          </button>
        </div>
        <span class="panelMeta" :title="metaText">{{ metaText }}</span>
        <button v-if="copyable" type="button" class="panelIconBtn" :aria-label="copied ? '已复制' : '复制'" :title="copied ? '已复制' : '复制'" @click="copy">
          <component :is="copied ? IconCheck : IconCopy" :size="14" aria-hidden="true" />
        </button>
      </div>
      <component :is="subagents!.view" v-if="current === 'process'" class="panelScroll" :agentId="agentId!" :running="running" :hidePrompt="Boolean(prompt)" />
      <div v-else-if="copyable" class="panelScroll panelProse" :class="{ plain: !messageMarkdown }" tabindex="0">
        <component :is="messageMarkdown" v-if="messageMarkdown" :content="copyable" :streaming="false" :directory="directory" :remoteImages="false" :localFiles="!remoteFiles" />
        <template v-else>{{ copyable }}</template>
      </div>
      <p v-else class="panelEmpty">{{ running ? "正在执行…" : "没有返回内容" }}</p>
    </template>

    <template v-else>
      <div class="panelTerminal">
        <div v-if="command" class="panelCommand"><span class="panelPrompt" data-quote-skip="1" aria-hidden="true">$</span>{{ command }}</div>
        <button v-if="copyable" type="button" class="panelIconBtn floating" :aria-label="copied ? '已复制' : '复制输出'" :title="copied ? '已复制' : '复制输出'" @click="copy">
          <component :is="copied ? IconCheck : IconCopy" :size="14" aria-hidden="true" />
        </button>
        <pre class="panelOutput" tabindex="0" aria-label="任务输出">{{ copyable || (running ? "正在执行…" : "(无输出)") }}</pre>
      </div>
      <span v-if="metaText" class="panelMeta" :title="metaText">{{ metaText }}</span>
    </template>

    <template v-if="truncated && !fullText && current === 'result'">
      <button v-if="loadFull" type="button" class="panelMore" :disabled="loading" @click="load">{{ loading ? "正在读取…" : "显示完整输出" }}</button>
      <p v-else class="panelEmpty">后面还有内容，续接会话后可查看</p>
    </template>
  </div>
</template>

<script setup lang="ts">
// 子代理或后台任务的详情，消息流里点开的子代理与任务弹窗共用：子代理分「结果 / 过程 / 指令」，运行中先看过程、完成后先看结果；
// 后台任务是命令加终端输出。
import { computed, inject, onBeforeUnmount, ref, watch } from "vue";
import { IconCheck, IconCopy } from "@tabler/icons-vue";
import { useHost } from "../host";
import { subagentSlotKey } from "./subagentSlot";

const props = defineProps<{
  kind: "subagent" | "background";
  running?: boolean;
  result?: string;
  prompt?: string;
  command?: string;
  /** 有自己的会话记录时才能看过程。 */
  agentId?: string;
  /** 类型、模型、步数、用量等。 */
  meta?: readonly string[];
  directory?: string;
  /** 会话在远端主机上：正文里的路径不当成本机文件。 */
  remoteFiles?: boolean;
  /** 结果只有开头：`loadFull` 取回全文，会话已结束时取不到就不传。 */
  truncated?: boolean;
  loadFull?: () => Promise<string>;
}>();

type PanelTab = "result" | "process" | "prompt";

const { remote, toast, components: { messageMarkdown } } = useHost();
const subagents = inject(subagentSlotKey, null);
const picked = ref<PanelTab>();
const fullText = ref("");
const loading = ref(false);
const copied = ref(false);
let copiedTimer: ReturnType<typeof setTimeout> | undefined;

const metaText = computed(() => props.meta?.join(" · ") ?? "");
const tabs = computed(() => {
  const list: Array<{ key: PanelTab; label: string }> = [];
  if (props.result) list.push({ key: "result", label: "结果" });
  if (props.agentId && subagents) list.push({ key: "process", label: "过程" });
  if (props.prompt) list.push({ key: "prompt", label: "指令" });
  return list;
});
const current = computed<PanelTab>(() => {
  if (props.kind === "background") return "result";
  return tabs.value.find(tab => tab.key === picked.value)?.key ?? tabs.value[0]?.key ?? "result";
});
const copyable = computed(() => {
  if (current.value === "result") return fullText.value || props.result || "";
  return current.value === "prompt" ? props.prompt ?? "" : "";
});

// 换了任务或结果更新：之前取回的全文作废。
watch(() => props.result, () => { fullText.value = ""; });

async function load() {
  if (!props.loadFull || loading.value) return;
  loading.value = true;
  try {
    fullText.value = await props.loadFull();
  } finally {
    loading.value = false;
  }
}

async function copy() {
  try {
    if (remote.writeClipboard) await remote.writeClipboard(copyable.value);
    else await navigator.clipboard.writeText(copyable.value);
    copied.value = true;
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => { copied.value = false; }, 1600);
  } catch {
    toast.error("复制失败，请重试");
  }
}

onBeforeUnmount(() => clearTimeout(copiedTimer));
</script>

<style lang="scss" scoped>
.taskPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
}

.panelBar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
}

.panelTabs {
  display: flex;
  flex-shrink: 0;
  gap: var(--uiSpace2);
}

.panelTab {
  height: 24px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;
  user-select: none;

  &:hover { color: var(--uiTextPrimary); }

  &.active {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-weight: 500;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.panelMeta {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
  line-height: var(--uiLineCaption);
  text-overflow: ellipsis;
  white-space: nowrap;

  .panelTabs + & { text-align: right; }
}

.panelIconBtn {
  display: grid;
  flex-shrink: 0;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }

  &.floating {
    position: absolute;
    top: var(--uiSpace6);
    right: var(--uiSpace6);
  }
}

.panelScroll {
  max-height: min(52vh, 480px);
  overflow-y: auto;
  overscroll-behavior: contain;

  &:focus-visible { outline: none; }
}

.panelProse {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  &.plain { white-space: pre-wrap; }
}

.panelTerminal {
  position: relative;
  min-width: 0;
  overflow: hidden;
  border-radius: var(--uiRadiusMd);
  background: var(--uiTerminalBg);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontMonoSize);
  line-height: var(--uiLineMono);

  .panelCommand {
    padding: var(--uiSpace10) calc(var(--uiSpace12) + 24px) 0 var(--uiSpace12);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .panelPrompt {
    margin-right: var(--uiSpace8);
    color: var(--uiTextTertiary);
    user-select: none;
  }

  .panelOutput {
    max-height: min(48vh, 420px);
    margin: 0;
    padding: var(--uiSpace8) var(--uiSpace12) var(--uiSpace10);
    overflow: auto;
    overscroll-behavior: contain;
    color: var(--uiTextSecondary);
    font: inherit;
    white-space: pre-wrap;
    overflow-wrap: anywhere;

    &:focus-visible { outline: none; }
  }
}

.panelMore {
  align-self: flex-start;
  padding: 0 var(--uiSpace4);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  font: inherit;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  cursor: pointer;

  &:hover:not(:disabled) { color: var(--uiTextPrimary); }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.panelEmpty {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}
</style>

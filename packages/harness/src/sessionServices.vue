<template>
  <popoverPanel
    v-if="items.length"
    v-model:visible="open"
    trigger="click"
    placement="bottom-start"
    :width="400"
    panelLabel="后台服务">
    <template #reference>
      <button
        type="button"
        class="servicePill electrobun-webkit-app-region-no-drag"
        :data-state="running.length ? 'running' : 'ended'"
        :aria-label="pillTitle"
        :title="pillTitle">
        <icon-player-play-filled v-if="running.length" :size="10" aria-hidden="true" />
        <icon-player-stop-filled v-else :size="10" aria-hidden="true" />
        <span class="tabularNums">{{ running.length || items.length }}</span>
        <span class="servicePillText">{{ running.length ? "个进程" : "个已结束" }}</span>
      </button>
    </template>
    <div class="servicePanel">
      <div class="serviceHead">
        <span>后台服务</span>
        <span class="serviceCount">运行中 <span class="tabularNums">{{ running.length }}</span> / 共 <span class="tabularNums">{{ items.length }}</span></span>
      </div>
      <ul class="serviceList">
        <li v-for="item in items" :key="item.id" class="serviceItem">
          <div class="serviceRow">
            <span class="serviceDot" :data-status="item.status" aria-hidden="true" />
            <code class="serviceCommand" :title="item.command">{{ firstLine(item.command) }}</code>
          </div>
          <div class="serviceMeta">
            <span :class="{ failed: failed(item) }">{{ statusText(item) }}</span>
            <span class="serviceCwd" :title="item.cwd" dir="ltr">{{ formatShortPath(item.cwd) }}</span>
            <span v-if="item.status === 'running'" class="tabularNums">PID {{ item.pid }}</span>
          </div>
          <div v-if="item.urls.length" class="serviceUrls">
            <button
              v-for="url in item.urls"
              :key="url"
              type="button"
              class="serviceUrl"
              :title="`在浏览器中打开 ${url}`"
              @click="openUrl(url)">
              <icon-external-link :size="12" aria-hidden="true" />
              <span dir="ltr">{{ url }}</span>
            </button>
          </div>
          <div class="serviceActions">
            <button
              type="button"
              class="serviceAction"
              :aria-expanded="viewing === item.id"
              @click="toggleOutput(item.id)">
              <icon-terminal-2 :size="12" aria-hidden="true" />
              {{ viewing === item.id ? "收起输出" : "查看输出" }}
            </button>
            <button
              type="button"
              class="serviceAction danger"
              :disabled="stopping.has(item.id)"
              @click="stopService(item)">
              <icon-player-stop-filled v-if="item.status === 'running'" :size="11" aria-hidden="true" />
              <icon-x v-else :size="12" aria-hidden="true" />
              {{ stopping.has(item.id) ? "停止中…" : item.status === "running" ? "停止" : "移除" }}
            </button>
          </div>
          <pre
            v-if="viewing === item.id"
            ref="outputRef"
            class="serviceOutput"
            tabindex="0"
            aria-label="服务输出"
            @scroll="onOutputScroll">{{ outputText || "(无输出)" }}</pre>
        </li>
      </ul>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
// 会话顶栏的后台服务：codacli 的 bash 以 background 启动、挂在当前会话上的进程。
// 运行中常驻显示，点开可打开本机地址、查看输出、停止；会话删除、归档或退出 Coda 时由宿主停掉。
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { IconExternalLink, IconPlayerPlayFilled, IconPlayerStopFilled, IconTerminal2, IconX } from "@tabler/icons-vue";
import { formatShortPath } from "./format";
import { useHost, type HarnessSessionService } from "./host";

const props = defineProps<{
  directory?: string;
  sessionFile?: string;
  /** 当前会话回合进行中：加快刷新，让刚启动的服务尽快出现。 */
  busy: boolean;
}>();

const { services: bridge, remote, toast, components: { popoverPanel } } = useHost();
const items = ref<HarnessSessionService[]>([]);
const open = ref(false);
const viewing = ref<string>();
const outputText = ref("");
const outputRef = ref<HTMLPreElement[]>();
const stopping = ref(new Set<string>());
const now = ref(Date.now());
let followOutput = true;
let listTimer: ReturnType<typeof setTimeout> | undefined;
let outputTimer: ReturnType<typeof setTimeout> | undefined;
let clockTimer: ReturnType<typeof setInterval> | undefined;
let listController: AbortController | undefined;
let outputController: AbortController | undefined;
let generation = 0;

const running = computed(() => items.value.filter(item => item.status === "running"));
const pillTitle = computed(() => running.value.length
  ? `本会话有 ${running.value.length} 个后台进程在运行`
  : `本会话有 ${items.value.length} 个后台进程已结束`);
const target = computed(() => props.directory && props.sessionFile ? { directory: props.directory, sessionFile: props.sessionFile } : undefined);

function firstLine(command: string) {
  const line = command.split(/\r?\n/).find(part => part.trim())?.trim() ?? command;
  return line.length > 80 ? `${line.slice(0, 80)}…` : line;
}

function elapsed(millis: number) {
  const seconds = Math.max(0, Math.floor(millis / 1000));
  if (seconds < 60) return `${seconds} 秒`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)} 分 ${seconds % 60} 秒`;
  return `${Math.floor(seconds / 3600)} 小时 ${Math.floor((seconds % 3600) / 60)} 分`;
}

function failed(item: HarnessSessionService) {
  return item.status === "exited" && item.exitCode !== 0;
}

function statusText(item: HarnessSessionService) {
  if (item.status === "running") return `运行 ${elapsed(now.value - item.startedAt)}`;
  const code = item.exitCode ?? "未知";
  return item.status === "stopped" ? "已停止" : `已退出 · 退出码 ${code}`;
}

// 列表轮询：有服务或回合进行中时 3 秒一次，否则 15 秒；切换会话立即重取。
function scheduleList() {
  clearTimeout(listTimer);
  if (!target.value || !bridge) return;
  const delay = props.busy || running.value.length ? 3000 : 15000;
  listTimer = setTimeout(() => void refresh(), delay);
}

async function refresh() {
  clearTimeout(listTimer);
  const current = target.value;
  if (!current || !bridge) {
    items.value = [];
    return;
  }
  const token = generation;
  listController?.abort();
  const controller = new AbortController();
  listController = controller;
  try {
    const list = await bridge.list(current.directory, current.sessionFile, controller.signal);
    if (token !== generation) return;
    items.value = list;
    if (viewing.value && !list.some(item => item.id === viewing.value)) viewing.value = undefined;
  } catch {
    // 本机服务暂时不可用时保留上次结果，下一轮再取。
  } finally {
    if (token === generation && listController === controller) scheduleList();
  }
}

function scheduleOutput() {
  clearTimeout(outputTimer);
  if (viewing.value && open.value) outputTimer = setTimeout(() => void loadOutput(), 1500);
}

async function loadOutput() {
  clearTimeout(outputTimer);
  const current = target.value;
  const id = viewing.value;
  if (!current || !id || !bridge) return;
  outputController?.abort();
  const controller = new AbortController();
  outputController = controller;
  try {
    const result = await bridge.output(current.directory, current.sessionFile, id, controller.signal);
    if (viewing.value !== id) return;
    outputText.value = result.truncated ? `[只显示最后一部分输出]\n${result.output}` : result.output;
    if (followOutput) {
      await nextTick();
      const element = outputRef.value?.[0];
      if (element) element.scrollTop = element.scrollHeight;
    }
  } catch (error) {
    if (controller.signal.aborted || viewing.value !== id) return;
    outputText.value = error instanceof Error ? error.message : "读取输出失败";
  } finally {
    if (outputController === controller) scheduleOutput();
  }
}

function onOutputScroll(event: Event) {
  const element = event.target as HTMLElement;
  followOutput = element.scrollHeight - element.scrollTop - element.clientHeight < 24;
}

function toggleOutput(id: string) {
  if (viewing.value === id) {
    viewing.value = undefined;
    return;
  }
  viewing.value = id;
  outputText.value = "";
  followOutput = true;
  void loadOutput();
}

async function stopService(item: HarnessSessionService) {
  const current = target.value;
  if (!current || !bridge || stopping.value.has(item.id)) return;
  stopping.value = new Set(stopping.value).add(item.id);
  try {
    await bridge.stop(current.directory, current.sessionFile, item.id);
    items.value = items.value.filter(entry => entry.id !== item.id);
    if (viewing.value === item.id) viewing.value = undefined;
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "停止后台服务失败");
  } finally {
    const next = new Set(stopping.value);
    next.delete(item.id);
    stopping.value = next;
    void refresh();
  }
}

async function openUrl(url: string) {
  try {
    await remote.openExternal(url);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "无法打开链接");
  }
}

watch(target, () => {
  generation++;
  items.value = [];
  open.value = false;
  viewing.value = undefined;
  void refresh();
}, { immediate: true });

watch(() => props.busy, () => void refresh());

watch([open, viewing], ([isOpen]) => {
  clearInterval(clockTimer);
  if (isOpen) {
    now.value = Date.now();
    clockTimer = setInterval(() => { now.value = Date.now(); }, 1000);
    void refresh();
  }
  if (!isOpen || !viewing.value) clearTimeout(outputTimer);
  else scheduleOutput();
});

watch(items, list => {
  if (!list.length) open.value = false;
});

onBeforeUnmount(() => {
  generation++;
  clearTimeout(listTimer);
  clearTimeout(outputTimer);
  clearInterval(clockTimer);
  listController?.abort();
  outputController?.abort();
});
</script>

<style lang="scss" scoped>
.servicePill {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace4);
  height: 22px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  white-space: nowrap;
  cursor: pointer;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard);

  svg { flex-shrink: 0; }
  &[data-state="running"] svg { color: var(--uiSuccessIcon); }
  &[data-state="ended"] svg { color: var(--uiTextTertiary); }
  &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }

  // 顶栏很窄时只留图标与个数
  @container (max-width: 480px) {
    .servicePillText { display: none; }
  }
}

.servicePanel {
  .serviceHead {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding: 2px var(--uiSpace8) var(--uiSpace8);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;

    .serviceCount {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 400;
    }
  }

  .serviceList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    max-height: min(60vh, 480px);
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
  }

  .serviceItem {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    padding: var(--uiSpace8);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
  }

  .serviceRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;
  }

  .serviceDot {
    flex-shrink: 0;
    width: 7px;
    height: 7px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiTextTertiary);

    &[data-status="running"] { background: var(--uiSuccessIcon); }
  }

  .serviceCommand {
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .serviceMeta {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--uiSpace8);
    padding-left: 15px;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);

    .failed { color: var(--uiDangerText); }

    .serviceCwd {
      min-width: 0;
      max-width: 220px;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  .serviceUrls {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace4);
    padding-left: 15px;
  }

  .serviceUrl,
  .serviceAction {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    height: 22px;
    padding: 0 var(--uiSpace6);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontCaption);
    cursor: pointer;

    &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    &:disabled { opacity: 0.5; cursor: default; }
  }

  .serviceUrl {
    max-width: 100%;
    color: var(--uiBrandText);

    span {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  .serviceActions {
    display: flex;
    gap: var(--uiSpace4);
    padding-left: 9px;

    .danger:hover:not(:disabled) { color: var(--uiDangerText); }
  }

  .serviceOutput {
    max-height: 220px;
    margin: var(--uiSpace4) 0 0;
    padding: var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    overflow-y: auto;
    overscroll-behavior: contain;

    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  }
}
</style>

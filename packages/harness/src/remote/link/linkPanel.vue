<template>
  <modalDialog
    :modelValue="Boolean(store.panelId.value)"
    title="远程联调"
    width="640px"
    @update:modelValue="(value: boolean) => { if (!value) store.panelId.value = ''; }">
    <div v-if="binding" class="linkPanel">
      <p class="pathLine" dir="ltr" :title="`${binding.binding.localDirectory} ↔ ${binding.hostAlias}:${binding.binding.remotePath}`">
        {{ binding.binding.localDirectory }} ↔ {{ binding.hostAlias }}:{{ binding.binding.remotePath }}
      </p>

      <template v-if="link?.active">
        <p class="summary">
          <span class="dot" aria-hidden="true" />联调中 · {{ since }} 开启 · 会话 {{ link.settings.sessionTitle || (link.settings.sessionFile ? link.settings.sessionFile : "未指定") }}
          · 本机命令：{{ commandModeText(link) }}
          <template v-if="link.settings.takeover"> · 可接管终端</template>
          <template v-if="link.allowedCommands"> · 本次联调已放行 {{ link.allowedCommands }} 条命令</template>
        </p>

        <div v-if="link.paused" class="notice warning">
          <span>连续 10 轮远端来信之间没有你的消息，已暂停自动来回；来信在此期间排队。</span>
          <button type="button" class="chip" :disabled="busy === 'resume'" @click="resume">继续联调</button>
        </div>
        <div v-if="stuckHere" class="notice warning">
          <span>有远端来信等着投到联调会话，但它不在当前工程或尚未打开。</span>
          <button type="button" class="chip" @click="openSession">打开联调会话</button>
        </div>

        <section v-if="link.runs.length" class="block">
          <span class="blockTitle">本机命令</span>
          <div v-for="run in link.runs" :key="run.reqId" class="row">
            <span class="state" :data-state="run.state">{{ runStateText[run.state] }}</span>
            <span class="mono grow" :title="run.command">{{ run.command }}</span>
            <span class="meta">{{ run.cwd || "工作区根" }}</span>
            <button type="button" class="iconButton" aria-label="停止这条命令" title="停止" :disabled="busy === run.reqId" @click="stopRun(run.reqId)">
              <icon-player-stop-filled :size="13" aria-hidden="true" />
            </button>
          </div>
        </section>

        <section v-if="queued.length || running.length" class="block">
          <span class="blockTitle">远端来信</span>
          <div v-for="item in [...running, ...queued]" :key="item.messageId" class="row">
            <span class="state" :data-state="item.state === 'running' ? 'running' : 'queued'">{{ item.state === "running" ? "处理中" : `排队 ${item.position ?? ""}` }}</span>
            <span class="grow" :title="item.text">{{ item.source }}{{ item.expectsReply ? "（等回复）" : "" }}：{{ item.text }}</span>
            <button v-if="item.state === 'queued'" type="button" class="iconButton" aria-label="删除这条来信" title="删除" :disabled="busy === item.messageId" @click="removeMessage(item.messageId)">
              <icon-x :size="13" aria-hidden="true" />
            </button>
          </div>
        </section>
      </template>
      <p v-else class="summary">{{ link?.reason ? `联调已停止：${link.reason}` : "联调未开启" }}</p>

      <section class="block">
        <span class="blockTitle">审计（最近 {{ audit.length }} 条，只在内存）</span>
        <div v-if="!audit.length" class="hint">还没有远端请求。</div>
        <div v-else class="auditList">
          <div v-for="(entry, index) in audit" :key="`${entry.at}-${index}`" class="auditRow" :title="`${entry.source} · ${entry.op} ${entry.target}\n${entry.outcome}`">
            <span class="meta time">{{ clock(entry.at) }}</span>
            <span class="op">{{ entry.op }}</span>
            <span class="mono grow">{{ entry.target || "—" }}</span>
            <span class="meta outcome" :class="{ failed: entry.outcome !== '完成' && !entry.outcome.startsWith('退出码 0') }">{{ entry.outcome }}</span>
            <span class="meta bytes">{{ entry.bytes ? formatBytes(entry.bytes) : "" }}</span>
          </div>
        </div>
      </section>
    </div>
    <template #footer>
      <actionButton v-if="link?.active" variant="ghost" size="small" class="dangerText" :loading="busy === 'stop'" @click="stop">停止联调</actionButton>
      <actionButton variant="ghost" size="small" @click="openSettings">{{ link?.active ? "设置" : "开启联调" }}</actionButton>
      <actionButton variant="ink" size="small" @click="store.panelId.value = ''">关闭</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconPlayerStopFilled, IconX } from "@tabler/icons-vue";
import type { HarnessLinkRunState } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorMessage } from "../remoteApi";
import { formatBytes } from "../sync/syncFormat";
import { useSyncStore } from "../sync/syncStore";
import { deleteLinkMessage, disableLink, resumeLink, stopLinkRun } from "./linkApi";
import { commandModeText } from "./linkMode";
import { useLinkStore } from "./linkStore";

// 联调面板（设计 harnessRemoteLinkDesign §3）：运行中的本机命令（可逐条停止）、排队来信（可逐条删除）、审计与一键停止。
const { toast, components: { modalDialog, actionButton } } = useHost();
const store = useLinkStore();
const syncStore = useSyncStore();
const busy = ref("");

const id = computed(() => store.panelId.value);
const binding = computed(() => (id.value ? syncStore.bindings.value[id.value] : undefined));
const link = computed(() => (id.value ? store.links.value[id.value] : undefined));
const audit = computed(() => (id.value ? store.audits.value[id.value] ?? [] : []));
const queued = computed(() => (id.value ? store.queuedOf(id.value) : []));
const running = computed(() => Object.values(store.messages.value).filter(item => item.bindingId === id.value && item.state === "running"));
const stuckHere = computed(() => store.stuckBindings.value.has(id.value));
const since = computed(() => (link.value?.startedAt ? clock(link.value.startedAt) : ""));
const runStateText: Record<HarnessLinkRunState, string> = { approval: "待放行", queued: "排队", running: "运行中" };

watch(id, next => { if (next) void store.loadAudit(next); }, { immediate: true });

function clock(at: number) {
  return new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

async function act(key: string, work: () => Promise<unknown>, failure: string) {
  if (busy.value) return false;
  busy.value = key;
  try {
    await work();
    return true;
  } catch (error) {
    toast.error(errorMessage(error, failure));
    return false;
  } finally {
    busy.value = "";
  }
}

const stopRun = (reqId: string) => act(reqId, () => stopLinkRun(id.value, reqId), "停止命令失败");
const removeMessage = (messageId: string) => act(messageId, () => deleteLinkMessage(id.value, messageId), "删除来信失败");
const resume = () => act("resume", () => resumeLink(id.value), "继续联调失败");

async function stop() {
  if (!(await act("stop", () => disableLink(id.value), "停止联调失败"))) return;
  toast.success("远程联调已停止");
  // 联调若早已停止，宿主不会再推送：以宿主的列表为准
  void store.load();
}

function openSettings() {
  store.dialogId.value = id.value;
}

async function openSession() {
  const settings = link.value?.settings;
  if (!settings?.sessionDirectory || !settings.sessionFile || !store.hooks.openSession) return;
  if (!(await store.hooks.openSession(settings.sessionDirectory, settings.sessionFile))) toast.warning("无法切到联调会话，请在左侧手动打开");
  else store.panelId.value = "";
}
</script>

<style lang="scss" scoped>
@use "../sync/syncStyle" as *;

.linkPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  max-height: 66vh;
  overflow-y: auto;
}

.pathLine {
  margin: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.summary {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace4);
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
}

.dot {
  width: 7px;
  height: 7px;
  margin-right: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiInfoIcon);
}

.notice {
  @include noticeBox("Warning");
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
}

.chip { @include chipButton; }
.block { display: flex; flex-direction: column; gap: var(--uiSpace4); }
.blockTitle { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); }
.hint { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }

.row,
.auditRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-height: 26px;
  font-size: var(--uiFontCaption);
}

.grow {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextPrimary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.mono { font-family: var(--uiFontMono); }
.meta { flex-shrink: 0; color: var(--uiTextTertiary); }
.time { font-variant-numeric: tabular-nums; }
.op { flex-shrink: 0; width: 44px; color: var(--uiTextSecondary); }
.outcome { max-width: 180px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.outcome.failed { color: var(--uiWarningText); }
.bytes { width: 64px; text-align: right; }

.state {
  flex-shrink: 0;
  min-width: 52px;
  color: var(--uiTextSecondary);

  &[data-state="approval"] { color: var(--uiWarningText); }
  &[data-state="running"] { color: var(--uiInfoText, var(--uiTextPrimary)); }
}

.auditList {
  display: flex;
  flex-direction: column;
  max-height: 280px;
  overflow-y: auto;
}

.iconButton {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  &:disabled { color: var(--uiTextDisabled); cursor: default; }
}

.dangerText { color: var(--uiDangerText); }
</style>

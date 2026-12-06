<template>
  <div class="portPanel">
    <div class="panelHead">
      <span class="panelTitle">端口转发</span>
      <span v-if="result && result.method !== 'none'" class="headMeta">远端监听 {{ result.ports.length }} 个</span>
      <button type="button" class="iconButton" aria-label="重新扫描远端端口" title="重新扫描远端端口" :disabled="scanning" @click="scan">
        <icon-refresh :size="14" :class="{ spinning: scanning }" aria-hidden="true" />
      </button>
    </div>

    <!-- 手动添加：端口、主机:端口，也可直接粘贴 http://localhost:5173/ 这类地址 -->
    <div class="addRow">
      <input
        v-model.trim="manualText"
        class="fieldInput"
        spellcheck="false"
        autocomplete="off"
        placeholder="端口，或 主机:端口"
        aria-label="手动添加远端端口"
        @input="manualError = ''"
        @keydown.enter.prevent="addManual" />
      <actionButton variant="secondary" size="small" :disabled="!manualText" :loading="busy === 'manual'" @click="addManual">转发</actionButton>
    </div>
    <p v-if="manualError" class="notice danger" role="alert">{{ manualError }}</p>

    <section v-if="activeRows.length || pendingRows.length" class="group" aria-label="转发中">
      <h4 class="groupTitle">转发中</h4>
      <div v-for="row in activeRows" :key="row.forward.forwardId" class="portRow" :data-port="row.forward.remotePort">
        <div class="rowText">
          <span class="rowLine">
            <span class="portNumber" dir="ltr">:{{ row.forward.remotePort }}</span>
            <span v-if="!isLoopback(row.forward.remoteHost)" class="rowHost" dir="ltr">{{ row.forward.remoteHost }}</span>
            <span v-if="row.port?.process" class="rowProcess">{{ row.port.process }}</span>
          </span>
          <span class="rowMeta" dir="ltr">本机 127.0.0.1:{{ row.forward.localPort }}<template v-if="row.forward.connections"> · {{ row.forward.connections }} 个连接</template></span>
        </div>
        <button type="button" class="rowButton primary" :title="`在本机浏览器打开 ${row.forward.url}`" @click="openUrl(row.forward.url)">打开</button>
        <button
          type="button"
          class="rowIcon"
          :aria-label="`停止转发远端端口 ${row.forward.remotePort}`"
          title="停止转发（并从本工程的记忆中删除）"
          :disabled="busy === row.forward.forwardId"
          @click="stop(row.forward)">
          <icon-x :size="13" aria-hidden="true" />
        </button>
      </div>
      <div v-for="item in pendingRows" :key="`${item.remoteHost}:${item.remotePort}`" class="portRow pending" :data-port="item.remotePort">
        <div class="rowText">
          <span class="rowLine">
            <span class="portNumber" dir="ltr">:{{ item.remotePort }}</span>
            <span v-if="!isLoopback(item.remoteHost)" class="rowHost" dir="ltr">{{ item.remoteHost }}</span>
          </span>
          <span class="rowMeta">已记住，尚未恢复（原本机端口 {{ item.localPort }}）</span>
        </div>
        <button type="button" class="rowButton" :disabled="busy === pendingKey(item)" @click="retry(item)">转发</button>
        <button type="button" class="rowIcon" :aria-label="`忘记远端端口 ${item.remotePort}`" title="忘记（不再自动恢复）" @click="forget(item)">
          <icon-x :size="13" aria-hidden="true" />
        </button>
      </div>
    </section>

    <section class="group" aria-label="远端监听">
      <h4 class="groupTitle">远端监听</h4>
      <p v-if="scanError" class="notice danger" role="alert">{{ scanError }}</p>
      <p v-else-if="result?.method === 'none'" class="notice">该主机无法列出监听端口（没有 ss，也读不到 /proc/net/tcp），仍可在上方手动添加。</p>
      <p v-else-if="!result" class="emptyText">正在扫描…</p>
      <p v-else-if="!ownPorts.length && !otherPorts.length" class="emptyText">没有其他正在监听的端口。</p>
      <div v-for="port in ownPorts" :key="port.port" class="portRow" :data-port="port.port">
        <div class="rowText">
          <span class="rowLine">
            <span class="portNumber" dir="ltr">:{{ port.port }}</span>
            <span v-if="port.process" class="rowProcess">{{ port.process }}</span>
            <span v-if="isProjectPort(port)" class="rowBadge brand">本工程</span>
            <span v-if="!port.loopbackOnly" class="rowBadge" title="绑定了非回环地址，其他机器也可能直接访问">对外</span>
          </span>
          <span class="rowMeta" dir="ltr" :title="port.cwd">{{ placeText(port) }}</span>
        </div>
        <button type="button" class="rowButton" :disabled="busy === portKey(port)" @click="forward(port, false)">转发</button>
        <button
          type="button"
          class="rowIcon"
          :aria-label="`转发远端端口 ${port.port} 并在本机浏览器打开`"
          title="转发并在本机浏览器打开"
          :disabled="busy === portKey(port)"
          @click="forward(port, true)">
          <icon-external-link :size="13" aria-hidden="true" />
        </button>
      </div>
      <template v-if="otherPorts.length">
        <button type="button" class="toggleOthers" :aria-expanded="showOthers" @click="showOthers = !showOthers">
          <icon-chevron-right :size="12" class="toggleChevron" :class="{ open: showOthers }" aria-hidden="true" />
          系统与其他用户的端口（{{ otherPorts.length }}）
        </button>
        <template v-if="showOthers">
          <div v-for="port in otherPorts" :key="port.port" class="portRow" :data-port="port.port">
            <div class="rowText">
              <span class="rowLine">
                <span class="portNumber" dir="ltr">:{{ port.port }}</span>
                <span v-if="port.process" class="rowProcess">{{ port.process }}</span>
                <span v-if="!port.loopbackOnly" class="rowBadge">对外</span>
              </span>
              <span class="rowMeta" dir="ltr">{{ placeText(port) }}</span>
            </div>
            <button type="button" class="rowButton" :disabled="busy === portKey(port)" @click="forward(port, false)">转发</button>
          </div>
        </template>
      </template>
    </section>

    <p class="footNote">
      <template v-if="projectName">在工程「{{ projectName }}」里建立的转发会被记住，重新连接或重启 Coda 后自动恢复（不会自动打开浏览器）。</template>
      <template v-else>尚未打开工程：转发只在本次连接内有效，不会被记住。</template>
    </p>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { IconChevronRight, IconExternalLink, IconRefresh, IconX } from "@tabler/icons-vue";
import type { HarnessRemoteForward, HarnessRemoteListeningPort, HarnessRemoteListeningPortList } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { baseName } from "../files/filesFormat";
import { errorMessage, listListeningPorts } from "../remoteApi";
import { useRemoteSession } from "../remoteSession";
import { normalizePath, pathWithin } from "../sync/syncFormat";
import { useSyncStore } from "../sync/syncStore";
import { forgetForward, rememberedForwards, sameTarget, type RememberedForward } from "./portMemory";

const props = defineProps<{ hostId: string }>();

const { toast, remote, components: { actionButton } } = useHost();
const session = useRemoteSession();
const syncStore = useSyncStore();

const result = ref<HarnessRemoteListeningPortList | null>(null);
const scanning = ref(false);
const scanError = ref("");
const manualText = ref("");
const manualError = ref("");
// 正在进行的操作（同一时刻只允许一个，按钮据此禁用）。
const busy = ref("");
const showOthers = ref(false);

const project = computed(() => syncStore.workspaceDirectory.value);
const projectName = computed(() => (project.value ? baseName(project.value) : ""));
// 当前工程在该主机上的远端工作区（同步绑定的远端目录）：在其中启动的服务标为「本工程」并排在前面。
const projectRemote = computed(() => syncStore.forProject(project.value).find(item => item.binding.hostId === props.hostId)?.binding.remotePath ?? "");
const forwards = computed(() => session.forwards.value[props.hostId] ?? []);

const loopbackHosts = new Set(["127.0.0.1", "::1", "localhost"]);
const isLoopback = (host: string) => loopbackHosts.has(host);

// 转发目标是否就是这个监听端口：两边都是回环地址时只比端口。
function targets(port: HarnessRemoteListeningPort, target: { remoteHost: string; remotePort: number }) {
  return target.remotePort === port.port && (target.remoteHost === port.connectHost || (isLoopback(target.remoteHost) && isLoopback(port.connectHost)));
}

const activeRows = computed(() => forwards.value.map(forward => ({ forward, port: result.value?.ports.find(port => targets(port, forward)) })));
// 记住了、但当前没有对应转发的（恢复失败或还在恢复中）。
const pendingRows = computed(() => rememberedForwards(project.value, props.hostId).filter(item => !forwards.value.some(active => sameTarget(active, item))));

const isProjectPort = (port: HarnessRemoteListeningPort) => Boolean(projectRemote.value && port.cwd && pathWithin(port.cwd, projectRemote.value));
// 已在转发的端口只出现在「转发中」。
const idlePorts = computed(() => (result.value?.ports ?? []).filter(port => !forwards.value.some(forward => targets(port, forward))));
// 看得到进程的非特权端口（自己起的服务）直接列出，本工程的在前；其余（系统服务、别的用户的进程）收进折叠组。
const isOther = (port: HarnessRemoteListeningPort) => !isProjectPort(port) && (port.port < 1024 || (!port.process && !port.cwd));
const ownPorts = computed(() => idlePorts.value.filter(port => !isOther(port)).sort((a, b) => Number(isProjectPort(b)) - Number(isProjectPort(a)) || a.port - b.port));
const otherPorts = computed(() => idlePorts.value.filter(isOther));

function placeText(port: HarnessRemoteListeningPort) {
  if (port.cwd && isProjectPort(port)) {
    const rest = normalizePath(port.cwd).slice(normalizePath(projectRemote.value).length).replace(/^\//, "");
    return rest ? `工程内 ${rest}/` : "工程根目录";
  }
  return port.cwd ?? port.addresses.join("、");
}

const portKey = (port: HarnessRemoteListeningPort) => `port:${port.port}`;
const pendingKey = (item: RememberedForward) => `pending:${item.remoteHost}:${item.remotePort}`;

async function scan() {
  scanning.value = true;
  try {
    result.value = await listListeningPorts(props.hostId);
    scanError.value = "";
  } catch (error) {
    scanError.value = errorMessage(error, "读取远端端口失败");
  } finally {
    scanning.value = false;
  }
}

function openUrl(url: string) {
  return remote.openExternal(url).catch(error => toast.error(errorMessage(error, "打开链接失败")));
}

async function run(key: string, action: () => Promise<unknown>, failure: string) {
  if (busy.value) return false;
  busy.value = key;
  try {
    await action();
    return true;
  } catch (error) {
    toast.error(errorMessage(error, failure));
    return false;
  } finally {
    busy.value = "";
  }
}

// 打开浏览器只发生在这里与「打开」按钮：都是用户点击。
function forward(port: HarnessRemoteListeningPort, open: boolean) {
  void run(portKey(port), async () => {
    const created = await session.forwardPort(props.hostId, { remotePort: port.port, remoteHost: port.connectHost });
    if (open) await openUrl(created.url);
  }, "端口转发失败");
}

function retry(item: RememberedForward) {
  void run(pendingKey(item), () => session.forwardPort(props.hostId, item), "端口转发失败");
}

function stop(item: HarnessRemoteForward) {
  void run(item.forwardId, () => session.stopForward(item), "停止端口转发失败");
}

function forget(item: RememberedForward) {
  forgetForward(project.value, props.hostId, item);
}

/** 解析手动输入：`5173`、`主机:5173`、`[::1]:3000`，也接受带协议与路径的地址（`http://localhost:5173/app`）。 */
function parseManual(text: string): { remotePort: number; remoteHost?: string } | string {
  const value = text.replace(/^[a-z][a-z0-9+.-]*:\/\//i, "").replace(/\/.*$/, "");
  const match = /^(?:(?:\[([0-9a-f:.]+)\]|([a-z0-9._-]+)):)?(\d{1,5})$/i.exec(value);
  const remotePort = Number(match?.[3]);
  if (!match || !Number.isInteger(remotePort) || remotePort < 1 || remotePort > 65535) return "请输入 1–65535 的端口，或「主机:端口」（IPv6 写成 [::1]:3000）";
  const host = match[1] ?? match[2];
  return host && host !== "localhost" ? { remotePort, remoteHost: host } : { remotePort };
}

async function addManual() {
  const parsed = parseManual(manualText.value);
  if (typeof parsed === "string") {
    manualError.value = parsed;
    return;
  }
  manualError.value = "";
  if (await run("manual", () => session.forwardPort(props.hostId, parsed), "端口转发失败")) manualText.value = "";
}

onMounted(scan);
</script>

<style scoped lang="scss">
@use "../sync/syncStyle" as *;

.portPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  max-height: min(520px, 70vh);
  overflow-y: auto;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
}

.panelHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);

  .panelTitle {
    font-size: var(--uiFontLabel);
    font-weight: 600;
  }

  .headMeta {
    flex: 1;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }
}

.iconButton,
.rowIcon {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  margin-left: auto;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;

  &:hover:not(:disabled) {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:disabled {
    color: var(--uiTextDisabled);
    cursor: default;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.rowIcon {
  margin-left: 0;
}

.spinning {
  animation: portSpin 0.9s linear infinite;
}

@keyframes portSpin {
  to {
    transform: rotate(360deg);
  }
}

.addRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);

  .fieldInput {
    @include fieldInput;
    flex: 1;
    min-width: 0;
  }
}

.notice {
  margin: 0;
  @include noticeBox("Warning");

  &.danger {
    @include noticeBox("Danger");
  }
}

.group {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.groupTitle {
  margin: 0 0 var(--uiSpace2);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
}

.emptyText {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.portRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
  padding: var(--uiSpace4) var(--uiSpace6);
  border-radius: var(--uiRadiusSm);

  &:hover {
    background: var(--uiFillSubtle);
  }

  &.pending .portNumber {
    color: var(--uiTextSecondary);
  }
}

.rowText {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
}

.rowLine {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
}

.portNumber {
  font-family: var(--uiFontMono);
  font-weight: 600;
}

.rowHost,
.rowProcess {
  overflow: hidden;
  color: var(--uiTextSecondary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rowBadge {
  flex-shrink: 0;
  padding: 0 var(--uiSpace4);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);

  &.brand {
    background: var(--uiBrandTintStrong);
    color: var(--uiBrandText);
  }
}

.rowMeta {
  overflow: hidden;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rowButton {
  flex-shrink: 0;
  height: 24px;
  padding: 0 var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &.primary {
    color: var(--uiBrandText);
  }

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
  }

  &:disabled {
    color: var(--uiTextDisabled);
    cursor: default;
  }
}

.toggleOthers {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  align-self: flex-start;
  padding: var(--uiSpace2) var(--uiSpace4);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &:hover {
    color: var(--uiTextPrimary);
  }

  .toggleChevron {
    transition: transform 0.15s ease;

    &.open {
      transform: rotate(90deg);
    }
  }
}

.footNote {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}
</style>

<template>
  <modalDialog
    :modelValue="modelValue"
    title="外部 Agent 授权"
    width="580px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) close(); }">
    <div class="grantDialog">
      <template v-if="issued">
        <p class="notice">令牌只显示这一次，关闭后无法再查看；丢失请吊销后重新签发。</p>
        <div class="tokenRow">
          <code class="tokenText" dir="ltr">{{ issued.token }}</code>
          <actionButton size="small" @click="copy(issued.token, '令牌')">复制</actionButton>
        </div>
        <div class="tabRow" role="tablist" aria-label="接入方式">
          <button
            v-for="item in snippets"
            :key="item.key"
            type="button"
            role="tab"
            class="tabButton"
            :class="{ active: snippetKey === item.key }"
            :aria-selected="snippetKey === item.key"
            @click="snippetKey = item.key">
            {{ item.label }}
          </button>
        </div>
        <template v-if="activeSnippet">
          <p class="hint">{{ activeSnippet.hint }}</p>
          <pre class="snippet" dir="ltr">{{ activeSnippet.text }}</pre>
          <actionButton size="small" class="copySnippet" @click="copy(activeSnippet.text, activeSnippet.label)">复制配置</actionButton>
        </template>
      </template>

      <template v-else-if="creating">
        <label class="fieldRow">
          <span class="fieldLabel">名称</span>
          <input v-model="form.name" class="fieldInput" maxlength="60" autocomplete="off" spellcheck="false" placeholder="如 Claude Code（笔记本）" aria-label="授权名称" />
        </label>
        <fieldset class="group">
          <legend>可用工具（主机与会话列表始终可用）</legend>
          <checkBox
            v-for="item in subsetOptions"
            :key="item.value"
            :modelValue="form.subsets.includes(item.value)"
            @update:modelValue="(on: boolean) => toggleSubset(item.value, on)">
            <span class="optionTitle">{{ item.label }}</span>
            <span class="optionHint">{{ item.hint }}</span>
          </checkBox>
        </fieldset>
        <fieldset class="group">
          <legend>主机范围</legend>
          <label class="radioRow"><input v-model="form.allHosts" type="radio" :value="true" name="grantHosts" />全部主机（含之后添加的）</label>
          <label class="radioRow"><input v-model="form.allHosts" type="radio" :value="false" name="grantHosts" />只限选中的主机</label>
          <div v-if="!form.allHosts" class="hostList">
            <checkBox
              v-for="item in session.hosts.value"
              :key="item.hostId"
              :modelValue="form.hosts.includes(item.hostId)"
              @update:modelValue="(on: boolean) => toggleHost(item.hostId, on)">
              {{ item.alias }}
            </checkBox>
          </div>
        </fieldset>
        <label class="fieldRow">
          <span class="fieldLabel">本机工程目录（上传、附加文件与下载只能在这里面）</span>
          <input v-model.trim="form.directory" class="fieldInput" autocomplete="off" spellcheck="false" dir="ltr" placeholder="本机工程的绝对路径" aria-label="本机工程目录" />
        </label>
        <ul class="riskList">
          <li>外部 Agent 自己的本机工具（读写文件、执行命令）不经 Coda 审查；读过远端内容后，它可能被其中夹带的文字诱导。</li>
          <li>镜像同步的信任门只拦 Coda 自己的回合，外部 Agent 直接读写本机文件时不受拦截。</li>
          <li>需要主人授权的远程操作仍在 Coda 弹卡确认；没有打开中的 Harness 页面时，这类调用会被拒绝。</li>
          <li>令牌就等于以上权限，只交给你信任的客户端，可随时在这里吊销。</li>
        </ul>
        <checkBox v-model="form.acceptRisk">我已了解以上剩余风险</checkBox>
        <p v-if="error" class="notice danger" role="alert">{{ error }}</p>
      </template>

      <template v-else>
        <p class="hint">让 Claude Code、Codex 等支持 MCP 的 Agent 经本机 Coda 使用远程 VPS 工具。每个客户端单独签发，可限定工具、主机与本机目录；agy 会话由 Coda 自动授权，不在这里列出。</p>
        <p v-if="loading" class="hint">加载中…</p>
        <p v-else-if="!grants.length" class="empty">还没有签发过授权</p>
        <ul v-else class="grantList">
          <li v-for="item in grants" :key="item.grantId" class="grantItem">
            <div class="grantMain">
              <strong class="grantName">{{ item.name }}</strong>
              <span class="grantMeta">{{ subsetText(item.subsets) }} · {{ hostText(item.hosts) }}</span>
              <span class="grantMeta" :title="item.localRoot" dir="ltr">{{ baseName(item.localRoot) }} · {{ usedText(item) }}</span>
            </div>
            <actionButton
              size="small"
              :variant="confirming === item.grantId ? 'danger' : 'ghost'"
              :loading="revoking === item.grantId"
              @click="revoke(item.grantId)">
              {{ confirming === item.grantId ? "确认吊销" : "吊销" }}
            </actionButton>
          </li>
        </ul>
        <p v-if="error" class="notice danger" role="alert">{{ error }}</p>
      </template>
    </div>
    <template #footer>
      <template v-if="issued">
        <actionButton variant="ink" size="small" @click="finishIssued">完成</actionButton>
      </template>
      <template v-else-if="creating">
        <actionButton variant="ghost" size="small" :disabled="busy" @click="creating = false">返回</actionButton>
        <actionButton variant="ink" size="small" :loading="busy" :disabled="!canIssue" @click="issue">签发</actionButton>
      </template>
      <template v-else>
        <actionButton variant="ghost" size="small" @click="close">关闭</actionButton>
        <actionButton variant="ink" size="small" @click="startCreate">新建授权</actionButton>
      </template>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import type { HarnessToolkitGrant, HarnessToolkitGrantIssued, HarnessToolkitSubset } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorMessage } from "../remoteApi";
import { useRemoteSession } from "../remoteSession";
import { baseName } from "../sync/syncFormat";
import { useSyncStore } from "../sync/syncStore";
import { createToolkitGrant, listToolkitGrants, revokeToolkitGrant } from "./toolkitApi";

// 对外 MCP 授权（设计 harnessRemoteToolkitDesign §5、T-D7、T-D10）：签发、列表与吊销；令牌明文只在签发后显示一次。
const props = defineProps<{ modelValue: boolean }>();
const emit = defineEmits<{ "update:modelValue": [value: boolean] }>();

const { remote, toast, components: { modalDialog, actionButton, checkBox } } = useHost();
const session = useRemoteSession();
const syncStore = useSyncStore();

const subsetOptions: { value: HarnessToolkitSubset; label: string; hint: string }[] = [
  { value: "terminal", label: "终端与命令", hint: "连接主机、开终端、接管、发送与读屏、执行命令" },
  { value: "files", label: "远端文件", hint: "浏览、读取、上传下载、新建与删除" },
  { value: "ports", label: "端口转发", hint: "列出远端监听端口并转发到本机" },
  { value: "git", label: "Git 审阅", hint: "只读查看远端 Git 改动" },
  { value: "sync", label: "镜像同步", hint: "同步状态、交接、暂停继续、冲突处理与工作树工程" },
];
const subsetLabels = Object.fromEntries(subsetOptions.map(item => [item.value, item.label])) as Record<HarnessToolkitSubset, string>;

const grants = ref<HarnessToolkitGrant[]>([]);
const loading = ref(false);
const creating = ref(false);
const busy = ref(false);
const error = ref("");
const issued = ref<HarnessToolkitGrantIssued>();
const confirming = ref("");
const revoking = ref("");
const snippetKey = ref("claude");
const form = reactive({
  name: "",
  subsets: subsetOptions.map(item => item.value),
  allHosts: true,
  hosts: [] as string[],
  directory: "",
  acceptRisk: false,
});

const canIssue = computed(
  () =>
    Boolean(form.name.trim()) &&
    form.subsets.length > 0 &&
    (form.allHosts || form.hosts.length > 0) &&
    Boolean(form.directory) &&
    form.acceptRisk,
);

watch(
  () => props.modelValue,
  open => {
    if (open) void load();
  },
  { immediate: true },
);

async function load() {
  loading.value = true;
  error.value = "";
  try {
    grants.value = await listToolkitGrants();
  } catch (err) {
    error.value = errorMessage(err, "读取授权列表失败");
  } finally {
    loading.value = false;
  }
}

function startCreate() {
  Object.assign(form, {
    name: "",
    subsets: subsetOptions.map(item => item.value),
    allHosts: true,
    hosts: [],
    directory: syncStore.workspaceDirectory.value ?? "",
    acceptRisk: false,
  });
  error.value = "";
  creating.value = true;
}

function toggleSubset(value: HarnessToolkitSubset, on: boolean) {
  form.subsets = on ? [...new Set([...form.subsets, value])] : form.subsets.filter(item => item !== value);
}

function toggleHost(hostId: string, on: boolean) {
  form.hosts = on ? [...new Set([...form.hosts, hostId])] : form.hosts.filter(item => item !== hostId);
}

async function issue() {
  if (!canIssue.value || busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    issued.value = await createToolkitGrant({
      name: form.name.trim(),
      subsets: form.subsets,
      hosts: form.allHosts ? null : form.hosts,
      directory: form.directory,
      acceptRisk: form.acceptRisk,
    });
    snippetKey.value = issued.value.connection.command ? "claude" : "http";
    creating.value = false;
    // 有授权后页面常驻事件流，外部调用需要的授权卡才有地方弹。
    session.start();
    void load();
  } catch (err) {
    error.value = errorMessage(err, "签发失败");
  } finally {
    busy.value = false;
  }
}

async function revoke(grantId: string) {
  if (confirming.value !== grantId) {
    confirming.value = grantId;
    return;
  }
  revoking.value = grantId;
  try {
    await revokeToolkitGrant(grantId);
    grants.value = grants.value.filter(item => item.grantId !== grantId);
    toast.success("已吊销，使用该令牌的连接已断开");
  } catch (err) {
    error.value = errorMessage(err, "吊销失败");
  } finally {
    revoking.value = "";
    confirming.value = "";
  }
}

function finishIssued() {
  issued.value = undefined;
}

function close() {
  issued.value = undefined;
  creating.value = false;
  confirming.value = "";
  emit("update:modelValue", false);
}

const subsetText = (subsets: HarnessToolkitSubset[]) => subsets.map(item => subsetLabels[item] ?? item).join("、");
function hostText(hosts?: string[]) {
  if (!hosts) return "全部主机";
  const names = hosts.map(id => session.hosts.value.find(item => item.hostId === id)?.alias ?? "已删除的主机");
  return names.join("、");
}
function usedText(item: HarnessToolkitGrant) {
  const when = (ms: number) => new Date(ms).toLocaleString();
  return item.lastUsedAt ? `最近使用 ${when(item.lastUsedAt)}` : `签发于 ${when(item.createdAt)}，尚未使用`;
}

// ---- 接入片段：stdio 方式经运行信息文件找当前端口（Coda 重启后不用改配置），HTTP 方式端口随重启变化 ----
// Windows 上片段在 PowerShell 里执行：单引号串里的单引号（含 PowerShell 也认作单引号的弯引号）要写两遍，
// `@`、`,` 等在 PowerShell 有特殊含义，所以不加引号的字符集比 POSIX 窄；其他平台按 POSIX shell 转义。
const quoteShell = (value: string, powershell: boolean) => {
  if (powershell) return /^[\w:.\\/-]+$/.test(value) ? value : `'${value.replace(/['\u2018-\u201B]/g, "$&$&")}'`;
  return /^[\w@%+=:,./-]+$/.test(value) ? value : `'${value.replace(/'/g, "'\\''")}'`;
};
// 可执行文件是盘符或 UNC 路径即 Windows（片段只在本机生成，跟本机平台走）。
const isWindowsPath = (path: string) => /^([A-Za-z]:[\\/]|\\\\)/.test(path);
const quoteToml = (value: string) => JSON.stringify(value);

const snippets = computed(() => {
  const grant = issued.value;
  if (!grant) return [];
  const { command, args, tokenEnv, url } = grant.connection;
  const list: { key: string; label: string; hint: string; text: string }[] = [];
  if (command) {
    const powershell = isWindowsPath(command);
    list.push({
      key: "claude",
      label: "Claude Code",
      hint: powershell ? "在 PowerShell 中执行：" : "在终端执行：",
      text: `claude mcp add coda-remote --env ${tokenEnv}=${grant.token} -- ${[command, ...args].map(item => quoteShell(item, powershell)).join(" ")}`,
    });
    list.push({
      key: "codex",
      label: "Codex",
      hint: "加入 ~/.codex/config.toml：",
      text: [
        "[mcp_servers.coda-remote]",
        `command = ${quoteToml(command)}`,
        `args = [${args.map(quoteToml).join(", ")}]`,
        `env = { ${tokenEnv} = ${quoteToml(grant.token)} }`,
      ].join("\n"),
    });
    list.push({
      key: "stdio",
      label: "通用 stdio",
      hint: "codacli 终端形态与其他支持 MCP 的 Agent：按各自的 MCP 配置格式填入下面的 stdio 条目。",
      text: JSON.stringify({ mcpServers: { "coda-remote": { command, args, env: { [tokenEnv]: grant.token } } } }, null, 2),
    });
  }
  if (url) {
    list.push({
      key: "http",
      label: "HTTP",
      hint: "Streamable HTTP（只限本机）。端口随 Coda 重启变化，重启后需要更新地址；能用 stdio 时优先用 stdio。",
      text: JSON.stringify({ mcpServers: { "coda-remote": { type: "http", url, headers: { Authorization: `Bearer ${grant.token}` } } } }, null, 2),
    });
  }
  return list;
});
const activeSnippet = computed(() => snippets.value.find(item => item.key === snippetKey.value) ?? snippets.value[0]);

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchParams = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : undefined;
const isLinuxWindow = isLinux && searchParams?.get("desktop") === "1" && searchParams.get("remote") !== "1";

async function copy(text: string, label: string) {
  try {
    if (isLinuxWindow && remote?.writeClipboard) await remote.writeClipboard(text);
    else await navigator.clipboard.writeText(text);
    toast.success(`已复制${label}`);
  } catch {
    toast.error("复制失败，请手动选中复制");
  }
}
</script>

<style lang="scss" scoped>
@use "../sync/syncStyle" as *;

.grantDialog {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  font-size: var(--uiFontBodySm);
}

.fieldRow {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.fieldInput {
  @include fieldInput;
}

.group {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  margin: 0;
  padding: 0;
  border: 0;

  legend {
    margin-bottom: var(--uiSpace4);
    padding: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }
}

.optionTitle {
  margin-right: var(--uiSpace6);
}

.optionHint {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.radioRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  cursor: pointer;
}

.hostList {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4) var(--uiSpace12);
  padding-left: var(--uiSpace20);
}

.riskList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding-left: var(--uiSpace16);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.hint,
.empty {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.empty {
  padding: var(--uiSpace12) 0;
  text-align: center;
  color: var(--uiTextTertiary);
}

.grantList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  margin: 0;
  padding: 0;
  list-style: none;
}

.grantItem {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
}

.grantMain {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
}

.grantMeta {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.tokenRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.tokenText {
  flex: 1;
  min-width: 0;
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  overflow-wrap: anywhere;
  user-select: all;
}

.tabRow {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4);
}

.tabButton {
  padding: var(--uiSpace4) var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;

  &:hover {
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }
}

.snippet {
  margin: 0;
  max-height: 220px;
  overflow: auto;
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.copySnippet {
  align-self: flex-start;
}

.notice {
  margin: 0;
  @include noticeBox("Warning");

  &.danger {
    @include noticeBox("Danger");
  }
}
</style>

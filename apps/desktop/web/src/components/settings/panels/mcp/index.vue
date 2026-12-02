<template>
  <div class="mcpPanel" :aria-busy="loading">
    <template v-if="hostCapabilities.pluginManage">
      <div class="settingSubTitle">外部 MCP 服务</div>
      <mcpServers :visible="visible" />
    </template>

    <template v-if="hostCapabilities.mcp">
      <div class="settingSubTitle">对外提供 MCP</div>

      <div class="settingRow" aria-labelledby="mcpEnabledTitle">
        <div class="settingRowText">
          <div id="mcpEnabledTitle" class="settingRowTitle">开启 MCP</div>
          <div class="settingRowDesc">工作台与节点操作需要 Coda Bot 界面保持打开。</div>
        </div>
        <div class="settingRowControl">
          <toggleSwitch :modelValue="mcpSettings.enabled" :loading="saving" aria-label="开启 MCP" @change="value => setEnabled(value)" />
        </div>
      </div>

      <div class="settingRow" aria-labelledby="mcpConnectionTitle">
        <div class="settingRowText">
          <div id="mcpConnectionTitle" class="settingRowTitle">连接状态</div>
          <div v-if="status" class="settingRowDesc">
            {{ status.enabled ? `${status.connections.length} 个界面已连接` : "MCP 服务未开启" }}
          </div>
        </div>
        <div class="settingRowControl">
          <span v-if="status" class="settingTag">{{ status.enabled ? "已开启" : "已关闭" }}</span>
          <actionButton variant="secondary" size="medium" compactTouch :loading="loading" :disabled="saving" @click="refreshStatus">
            <icon-refresh v-if="!loading" :size="16" aria-hidden="true" />
            <span>刷新</span>
          </actionButton>
        </div>
      </div>

      <inlineAlert v-if="statusError" :title="statusError" type="error" showIcon />

      <template v-if="status?.enabled && status.connections.length">
        <div v-for="connection in status.connections" :key="connection.id" class="settingRow">
          <div class="settingRowText">
            <div class="settingRowTitle">{{ getConnectionTitle(connection) }}</div>
            <div class="settingRowDesc" :dir="connection.state.directory ? 'ltr' : undefined">{{ getConnectionDesc(connection) }}</div>
          </div>
          <div class="settingRowControl">
            <span class="settingTag">{{ getConnectionTag(connection) }}</span>
          </div>
        </div>
      </template>

      <div class="settingRow">
        <div class="settingRowText">
          <label for="mcpPort" class="settingRowTitle">首选本地端口</label>
          <div v-if="status?.port" class="settingRowDesc">
            当前本地监听端口：{{ status.port }}<template v-if="status.port !== status.preferredPort && !status.error">（首选端口 {{ status.preferredPort }} 已被占用，已顺延至 {{ status.port }}）</template>
          </div>
        </div>
        <div class="settingRowControl">
          <numberInput id="mcpPort" v-model="portDraft" class="portInput" :min="1" :max="65535" :precision="0" controlsPosition="right" :disabled="saving" />
          <actionButton variant="secondary" size="medium" compactTouch :loading="saving" :disabled="portDraft === undefined || portDraft === (status?.preferredPort ?? mcpSettings.port)" @click="savePort">保存</actionButton>
        </div>
      </div>

      <inlineAlert v-if="status?.error" :title="status.error" type="error" showIcon />

      <div class="settingRow" aria-labelledby="mcpEndpointTitle">
        <div class="settingRowText">
          <div id="mcpEndpointTitle" class="settingRowTitle">MCP 服务地址</div>
          <div class="settingRowDesc">HTTP 配置包含访问凭证，请仅提供给可信的客户端。</div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch :disabled="!mcpSettings.enabled || !status?.endpoint || saving" @click="copyConfig('http')">
            <icon-copy :size="16" aria-hidden="true" />
            <span>复制 HTTP 配置</span>
          </actionButton>
          <actionButton v-if="status?.stdio" variant="secondary" size="medium" compactTouch :disabled="!mcpSettings.enabled || saving" @click="copyConfig('stdio')">
            <icon-terminal-2 :size="16" aria-hidden="true" />
            <span>复制 stdio 配置</span>
          </actionButton>
        </div>
        <textInput :modelValue="status?.endpoint ?? ''" class="endpointInput" dir="ltr" readonly aria-label="MCP 服务地址" />
      </div>

      <div class="settingRow" aria-labelledby="mcpSkillTitle">
        <div class="settingRowText">
          <div id="mcpSkillTitle" class="settingRowTitle">Coda Bot Skill</div>
        </div>
        <div class="settingRowControl">
          <actionButton variant="secondary" size="medium" compactTouch :loading="skillAction === 'view'" :disabled="!!skillAction" @click="handleSkill('view')">
            <icon-file-text v-if="skillAction !== 'view'" :size="16" aria-hidden="true" />
            <span>查看 Skill</span>
          </actionButton>
          <actionButton variant="secondary" size="medium" compactTouch :loading="skillAction === 'copy'" :disabled="!!skillAction" @click="handleSkill('copy')">
            <icon-copy v-if="skillAction !== 'copy'" :size="16" aria-hidden="true" />
            <span>复制</span>
          </actionButton>
          <actionButton variant="secondary" size="medium" compactTouch :loading="skillAction === 'download'" :disabled="!!skillAction" @click="handleSkill('download')">
            <icon-download v-if="skillAction !== 'download'" :size="16" aria-hidden="true" />
            <span>导出 Skill</span>
          </actionButton>
        </div>
      </div>

      <modalDialog v-model="skillVisible" class="workDialog" width="560px" alignCenter>
        <template #header="{ titleId, titleClass }">
          <span class="dialogBadge" data-tone="info"><icon-file-text aria-hidden="true" /></span>
          <span :id="titleId" :class="titleClass">Coda Bot Skill</span>
        </template>
        <div class="skillContent"><messageMarkdown :content="skillContent" /></div>
      </modalDialog>
      <modalDialog v-model="copyVisible" class="workDialog" width="460px" alignCenter @opened="copyInput?.select()">
        <template #header="{ titleId, titleClass }">
          <span class="dialogBadge" data-tone="info"><icon-copy aria-hidden="true" /></span>
          <span :id="titleId" :class="titleClass">复制 {{ copyTitle }}</span>
        </template>
        <p class="copyHint">浏览器无法自动复制，请选中文本后手动复制。{{ copyHasCredential ? "此配置包含访问凭证，请仅提供给可信的客户端。" : "" }}</p>
        <textInput ref="copyInput" :modelValue="copyContent" type="textarea" dir="ltr" :autosize="{ minRows: 8, maxRows: 16 }" readonly :aria-label="copyTitle" />
      </modalDialog>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import axios from "axios";
import { IconCopy, IconDownload, IconFileText, IconRefresh, IconTerminal2 } from "@tabler/icons-vue";
import { saveSettings, settings } from "@/stores/settings";
import { hostCapabilities } from "@/lib/host";
import { setMcpEnabled } from "@/lib/mcpControl";
import saveFile from "@/lib/saveFile";
import { writeClipboardText } from "@/lib/clipboard";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import numberInput from "@/components/ui/numberInput.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { toast } from "@/components/ui/toast";
import messageMarkdown from "@/components/messageMarkdown.vue";
import mcpServers from "../pluginMarket/mcpServers.vue";

const { visible = true } = defineProps<{ visible?: boolean }>();

type McpConnection = {
  id: string;
  state: {
    directory?: string | null;
    panel?: string;
    canvasId?: string | null;
    projectList?: { directory: string; name: string }[];
  };
};

type McpStatus = {
  enabled: boolean;
  connections: McpConnection[];
  endpoint: string | null;
  stdio: { command: string; args: string[] } | null;
  preferredPort: number;
  port: number | null;
  error: string | null;
};

const panelLabels: Record<string, string> = {
  coda: "Coda",
  home: "首页",
  workspace: "工作台",
  canvas: "工作台",
  document: "文档",
};

function getConnectionTitle(connection: McpConnection) {
  const { directory, panel, projectList } = connection.state;
  if (directory) {
    const matched = projectList?.find(item => item.directory === directory)?.name?.trim();
    if (matched) return matched;
    return directory.split(/[\\/]/).filter(Boolean).pop() || directory;
  }
  return (panel && panelLabels[panel]) || "Coda Bot 界面";
}

function getConnectionDesc(connection: McpConnection) {
  return connection.state.directory || "未打开项目";
}

function getConnectionTag(connection: McpConnection) {
  if (!connection.state.directory) return "已连接";
  return connection.state.panel === "document" ? "文档 · 已连接" : "工作台 · 已连接";
}

const headers = { "x-coda-workspace": "1" };
const mcpSettings = computed(() => {
  const raw = settings.value.mcp;
  const value = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
  return {
    enabled: value.enabled === true,
    token: typeof value.token === "string" ? value.token : "",
    port: typeof value.port === "number" && Number.isInteger(value.port) && value.port >= 1 && value.port <= 65535 ? value.port : 10588,
  };
});
const portDraft = ref<number | undefined>(mcpSettings.value.port);
watch(() => mcpSettings.value.port, port => { portDraft.value = port; });
const status = ref<McpStatus>();
const statusError = ref("");
const loading = ref(false);
const saving = ref(false);
const skillContent = ref("");
const skillVisible = ref(false);
const skillAction = ref<"view" | "copy" | "download" | "">("");
const copyVisible = ref(false);
const copyContent = ref("");
const copyTitle = ref("");
const copyHasCredential = ref(false);
type TextInputHandle = { focus: () => void; select: () => void };

const copyInput = ref<TextInputHandle>();

function errorMessage(error: unknown) {
  return axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : error instanceof Error ? error.message : "操作失败";
}

let statusController: AbortController | undefined;

async function refreshStatus() {
  if (!hostCapabilities.mcp) return;
  statusController?.abort();
  const controller = new AbortController();
  statusController = controller;
  loading.value = true;
  statusError.value = "";
  try {
    const { data } = await axios.get<{ code: number; data: McpStatus; message?: string }>("/api/mcp/status", { headers, signal: controller.signal });
    if (controller.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "读取 MCP 状态失败");
    if (portDraft.value === (status.value?.preferredPort ?? mcpSettings.value.port)) portDraft.value = data.data.preferredPort;
    status.value = data.data;
  } catch (error) {
    if (!controller.signal.aborted && !axios.isCancel(error)) statusError.value = errorMessage(error);
  } finally {
    if (statusController === controller) loading.value = false;
  }
}

async function setEnabled(enabled: boolean) {
  saving.value = true;
  try {
    await setMcpEnabled(enabled);
    await refreshStatus();
  } catch (error) {
    toast.error(errorMessage(error));
  } finally {
    saving.value = false;
  }
}

async function savePort() {
  const port = portDraft.value;
  if (port === undefined || !Number.isInteger(port) || port < 1 || port > 65535) {
    toast.error("端口必须是 1 到 65535 的整数");
    return;
  }
  saving.value = true;
  try {
    await saveSettings(current => {
      const raw = current.mcp;
      const mcp = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
      return { mcp: { ...mcp, port } };
    });
    await refreshStatus();
  } catch (error) {
    toast.error(errorMessage(error));
  } finally {
    saving.value = false;
  }
}

async function copyConfig(transport: "http" | "stdio") {
  if (!status.value || !mcpSettings.value.enabled) return;
  const config = transport === "stdio" ? status.value.stdio : {
    url: status.value.endpoint,
    headers: { Authorization: `Bearer ${mcpSettings.value.token}` },
  };
  if (!config) return;
  await copyText(JSON.stringify({ mcpServers: { coda: config } }, null, 2), "MCP 配置", transport === "http");
}

async function copyText(content: string, title: string, hasCredential = false) {
  try {
    await writeClipboardText(content);
    toast.success(`${title}已复制`);
    return;
  } catch {
    // ACT: HTTP 页面或剪贴板权限受限时保留手动复制入口。
  }
  copyContent.value = content;
  copyTitle.value = title;
  copyHasCredential.value = hasCredential;
  copyVisible.value = true;
}

async function handleSkill(action: "view" | "copy" | "download") {
  skillAction.value = action;
  try {
    const readSkill = () => axios.get<Blob>("/api/mcp/skill", { headers, responseType: "blob" }).then(({ data }) => data);
    if (action === "download") {
      await saveFile(readSkill, "SKILL.md");
      return;
    }
    skillContent.value ||= await (await readSkill()).text();
    if (action === "view") skillVisible.value = true;
    else await copyText(skillContent.value, "Skill");
  } catch (error) {
    toast.error(errorMessage(error));
  } finally {
    skillAction.value = "";
  }
}

watch(
  () => visible,
  open => {
    if (!open) {
      statusController?.abort();
      loading.value = false;
      return;
    }
    if (hostCapabilities.mcp) void refreshStatus();
  },
  { immediate: true },
);
onBeforeUnmount(() => statusController?.abort());
</script>

<style lang="scss" scoped>
.mcpPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;

  > .settingSubTitle:first-child {
    margin-top: var(--uiSpace8);
  }

  .portInput {
    width: 132px;
  }

  .endpointInput {
    flex-basis: 100%;
    min-width: 0;
  }
}

.copyHint {
  margin: 0 0 var(--uiSpace12);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}
</style>

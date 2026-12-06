<template>
  <div class="mcpServers" :aria-busy="loading">
    <div class="mcpToolbar">
      <span class="settingTag">{{ localSupported ? "本地或远程 MCP 服务" : "远程 MCP 服务" }}</span>
      <actionButton v-if="canManage" class="addServerButton" variant="secondary" size="medium" :disabled="loading" @click="openEditor()">
        <icon-plus :size="14" aria-hidden="true" />
        添加 MCP
      </actionButton>
    </div>
    <inlineAlert v-if="listError" class="listError" :title="listError" type="error" showIcon>
      <actionButton variant="secondary" size="medium" @click="refreshKey++">重试</actionButton>
    </inlineAlert>
    <div class="serverList" role="list" aria-label="MCP 服务列表" :aria-busy="loading">
      <loadingMask :loading="loading" />
      <div v-for="server in servers" :key="server.id" class="settingRow" role="listitem">
        <div class="settingRowText">
          <span class="settingRowTitle">{{ server.name }}</span>
          <span class="settingRowDesc">{{ formatServerDesc(server) }}</span>
          <span v-if="server.transport === 'stdio' && !localSupported" class="settingRowDesc serverWarning">
            <icon-alert-triangle :size="14" aria-hidden="true" />
            <span>当前平台不支持本地 MCP。</span>
          </span>
          <span v-else-if="server.loadError" class="settingRowDesc serverError">
            <icon-alert-circle :size="14" aria-hidden="true" />
            <span>{{ server.loadError }}</span>
          </span>
        </div>
        <div class="settingRowControl">
          <template v-if="canManage">
            <label class="codaSwitch">
              <span>Coda 可用</span>
              <toggleSwitch
                size="small"
                :modelValue="server.codaEnabled !== false"
                :loading="pendingServers.has(server.id)"
                :disabled="loading || pendingServers.has(server.id) || !server.enabled || (server.transport === 'stdio' && !localSupported)"
                :aria-label="`允许 Coda 使用 ${server.name}`"
                @change="setCodaEnabled(server, $event === true)" />
            </label>
            <toggleSwitch
              :modelValue="server.enabled"
              :loading="pendingServers.has(server.id)"
              :disabled="loading || pendingServers.has(server.id) || (server.transport === 'stdio' && !localSupported)"
              :aria-label="`启用 ${server.name}`"
              @change="setEnabled(server, $event === true)" />
            <actionButton
              iconOnly
              size="medium"
              compactTouch
              :disabled="loading || pendingServers.has(server.id)"
              :aria-label="`编辑 ${server.name}`"
              @click="openEditor(server)">
              <icon-edit :size="16" aria-hidden="true" />
            </actionButton>
            <popConfirm
              :title="`确定删除“${server.name}”吗？`"
              width="240"
              confirmButtonText="删除"
              cancelButtonText="取消"
              confirmButtonType="danger"
              @confirm="removeServer(server)">
              <template #reference>
                <actionButton
                  variant="danger"
                  iconOnly
                  size="medium"
                  compactTouch
                  :loading="pendingServers.has(server.id)"
                  :disabled="loading || pendingServers.has(server.id)"
                  :aria-label="`删除 ${server.name}`">
                  <icon-trash :size="16" aria-hidden="true" />
                </actionButton>
              </template>
            </popConfirm>
          </template>
          <span v-else class="settingTag">{{ server.enabled ? "已启用" : "已禁用" }}</span>
        </div>
      </div>
    </div>
    <p v-if="!loading && !servers.length && !listError" class="listStatus">暂无已配置的 MCP 服务</p>

    <modalDialog
      v-model="editorVisible"
      class="workDialog"
      width="560px"
      alignCenter
      destroyOnClose
      :closeOnClickModal="false"
      :closeOnPressEscape="!saving"
      :showClose="!saving"
      @close="testController?.abort()">
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" :data-tone="form.id ? 'info' : 'brand'">
          <icon-plug-connected aria-hidden="true" />
        </span>
        <span :id="titleId" :class="titleClass">{{ form.id ? "编辑 MCP" : "添加 MCP" }}</span>
      </template>
      <div class="dialogContent">
        <form v-if="!form.id" @submit.prevent>
          <formField class="methodField" label="添加方式">
            <segmentedRadio v-model="creationMode" :options="creationMethods" :disabled="saving" block aria-label="添加 MCP 的方式">
              <template #option="{ option }">
                <span class="methodOption">
                  <component :is="option.icon" :size="16" aria-hidden="true" />
                  {{ option.label }}
                </span>
              </template>
            </segmentedRadio>
          </formField>
        </form>
        <form v-if="creationMode === 'quick'" class="serverForm" @submit.prevent="saveServer">
          <div class="connectionFields">
            <formField label="名称" required>
              <textInput v-model="form.name" :disabled="saving || testing" autocomplete="off" :maxlength="100" />
            </formField>
            <formField label="连接方式">
              <selectBox
                :modelValue="form.transport"
                :disabled="saving || testing"
                aria-label="MCP 连接方式"
                @update:modelValue="value => (form.transport = value as McpServerConfig['transport'])">
                <selectOption v-for="(label, transport) in transportLabels" :key="transport" :value="transport" :label :disabled="transport === 'stdio' && !localSupported" />
              </selectBox>
            </formField>
          </div>
          <template v-if="form.transport === 'stdio'">
            <formField label="启动命令" required>
              <textInput v-model="form.command" class="codeInput" :disabled="saving || testing" autocomplete="off" dir="ltr" />
              <span class="fieldHint">{{ localSupported ? "命令在运行 Coda Bot 的电脑或服务端执行。" : "当前平台不支持本地 MCP，请改用远程连接。" }}</span>
            </formField>
            <formField label="参数（每行一个）">
              <textInput v-model="form.args" class="codeInput" type="textarea" :rows="3" resize="vertical" :disabled="saving || testing" autocomplete="off" dir="ltr" />
              <span class="fieldHint">每行作为一个完整参数，路径含空格时无需加引号。</span>
            </formField>
          </template>
          <formField v-else label="服务地址" required>
            <textInput v-model="form.url" class="codeInput" :disabled="saving || testing" autocomplete="off" dir="ltr" />
          </formField>
          <disclosureSection v-model:open="settingsExpanded" class="moreSettings">
            <template #title>
              <span>更多设置</span>
              <span v-if="settingsSummary" class="settingsSummary">{{ settingsSummary }}</span>
            </template>
            <template v-if="form.transport === 'stdio'">
              <formField label="工作目录（可选）">
                <textInput v-model="form.cwd" class="codeInput" :disabled="saving || testing" autocomplete="off" dir="ltr" />
              </formField>
              <formField label="环境变量（JSON，可选）">
                <textInput v-model="form.env" class="codeInput" type="textarea" :rows="4" :disabled="saving || testing" autocomplete="off" spellcheck="false" dir="ltr" />
              </formField>
            </template>
            <formField v-else label="请求头（JSON，可选）">
              <textInput v-model="form.headers" class="codeInput" type="textarea" :rows="4" :disabled="saving || testing" autocomplete="off" spellcheck="false" dir="ltr" />
            </formField>
          </disclosureSection>
          <div class="enabledRow">
            <div class="enabledSwitches">
              <label class="enabledControl">
                <toggleSwitch v-model="form.enabled" :disabled="saving || testing" aria-label="启用 MCP 服务" />
                <span>启用此 MCP</span>
              </label>
              <label class="enabledControl">
                <toggleSwitch v-model="form.codaEnabled" :disabled="saving || testing || !form.enabled" aria-label="允许 Coda 对话使用此 MCP" />
                <span>允许 Coda 使用</span>
              </label>
            </div>
            <span class="settingTag">保存后在下一轮对话生效</span>
          </div>
        </form>
        <mcpImportForm
          v-else-if="editorVisible"
          :key="creationMode"
          ref="importForm"
          :mode="creationMode"
          :localSupported
          @busy="saving = $event"
          @saved="finishImport" />
        <div v-if="feedbackVisible" class="connectionStatus" :class="{ hasError: !!editorError && !testing }" role="status" aria-live="polite" :aria-busy="testing">
          <template v-if="testing">
            <spinnerIcon class="loadingIcon" :size="16" />
            <span>正在连接并读取工具…</span>
          </template>
          <template v-else-if="editorError">
            <icon-alert-circle class="errorIcon" :size="16" aria-hidden="true" />
            <span class="errorText">{{ editorError }}</span>
          </template>
          <template v-else-if="testResult">
            <icon-circle-check class="successIcon" :size="16" aria-hidden="true" />
            <span>连接成功</span>
            <span class="settingTag">{{ testResult.tools.length }} 个工具</span>
            <popoverPanel v-if="testResult.tools.length" placement="top-start" :width="300" trigger="click" panelLabel="工具列表">
              <template #reference><button type="button" class="viewToolsButton">查看工具</button></template>
              <div class="toolList">
                <div v-for="tool in testResult.tools" :key="tool.name" class="toolItem">
                  <div class="toolName">{{ tool.name }}</div>
                  <p v-if="tool.description" class="toolDescription">{{ tool.description }}</p>
                </div>
              </div>
            </popoverPanel>
          </template>
        </div>
      </div>
      <template #footer>
        <div v-if="creationMode === 'quick'" class="workDialogFooterStart">
          <actionButton variant="secondary" size="medium" compactTouch :loading="testing" :disabled="saving || (form.transport === 'stdio' && !localSupported)" @click="testConnection">{{ testing ? "连接中…" : "测试连接" }}</actionButton>
        </div>
        <actionButton variant="secondary" size="medium" compactTouch :disabled="saving" @click="editorVisible = false">取消</actionButton>
        <actionButton v-if="creationMode === 'quick'" variant="ink" size="medium" compactTouch :loading="saving" :disabled="testing || (form.transport === 'stdio' && !localSupported)" @click="saveServer">保存</actionButton>
        <actionButton v-else variant="ink" size="medium" compactTouch :loading="saving" :disabled="!importForm?.ready" @click="importForm?.importServers()">导入</actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import axios from "axios";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { toast } from "@/components/ui/toast";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconCircleCheck,
  IconEdit,
  IconFileCode,
  IconPackage,
  IconPlugConnected,
  IconPlus,
  IconTrash,
} from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import disclosureSection from "@/components/ui/disclosureSection.vue";
import formField from "@/components/ui/formField.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import loadingMask from "@/components/ui/loadingMask.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import popConfirm from "@/components/ui/popConfirm.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import segmentedRadio from "@/components/ui/segmentedRadio.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import mcpImportForm from "./mcpImportForm.vue";

type McpServerConfig = {
  id?: string;
  name: string;
  transport: "stdio" | "http" | "sse";
  enabled: boolean;
  codaEnabled?: boolean;
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  cwd?: string;
  url?: string;
  headers?: Record<string, string>;
  loadError?: string;
};
type TestResult = { tools: { name: string; description?: string }[]; serverName?: string };
const { visible = true } = defineProps<{ visible?: boolean }>();
const transportLabels = { stdio: "本地（stdio）", http: "远程（Streamable HTTP）", sse: "远程（SSE）" };
const requestHeaders = { "x-coda-workspace": "1" };
const servers = ref<(McpServerConfig & { id: string })[]>([]);
const canManage = ref(false);
const localSupported = ref(false);
const creationMethods = computed(() => [
  { label: "快速创建", value: "quick" as const, icon: IconPlus },
  { label: "从 JSON 导入", value: "json" as const, icon: IconFileCode },
  { label: "导入 DXT 包", value: "dxt" as const, icon: IconPackage, disabled: !localSupported.value },
]);
const loading = ref(false);
const listError = ref("");
const refreshKey = ref(0);
const pendingServers = ref(new Set<string>());
const editorVisible = ref(false);
const creationMode = ref<"quick" | "json" | "dxt">("quick");
const settingsExpanded = ref(false);
const importForm = ref<InstanceType<typeof mcpImportForm>>();
const saving = ref(false);
const testing = ref(false);
const editorError = ref("");
const testResult = ref<TestResult>();
const feedbackVisible = computed(() => creationMode.value === "quick" && (testing.value || !!editorError.value || !!testResult.value));
const form = ref({
  id: undefined as string | undefined, name: "", transport: "stdio" as McpServerConfig["transport"],
  enabled: true, codaEnabled: true, command: "", args: "", cwd: "", env: "", url: "", headers: "",
});
const settingsSummary = computed(() => {
  const local = form.value.transport === "stdio";
  const parts = local && form.value.cwd.trim() ? ["已配置工作目录"] : [];
  const value = local ? form.value.env : form.value.headers;
  const label = local ? "环境变量" : "请求头";
  if (value.trim()) {
    try {
      const config = JSON.parse(value);
      parts.push(config && typeof config === "object" && !Array.isArray(config) ? `${label} ${Object.keys(config).length} 项` : `${label}已填写`);
    } catch { parts.push(`${label}已填写`); }
  }
  return parts.join(" · ");
});
const controller = new AbortController();
let testController: AbortController | undefined;
let originalArgs: string[] = [];
onBeforeUnmount(() => {
  controller.abort();
  testController?.abort();
});
watch(form, () => { testResult.value = undefined; }, { deep: true, flush: "sync" });
watch(creationMode, () => {
  testController?.abort();
  testResult.value = undefined;
  editorError.value = "";
});
watch(
  () => [visible, refreshKey.value],
  async (_value, _previous, onCleanup) => {
    if (!visible) {
      editorVisible.value = false;
      testController?.abort();
      return;
    }
    const listController = new AbortController();
    onCleanup(() => listController.abort());
    loading.value = true;
    listError.value = "";
    canManage.value = false;
    try {
      const { data } = await axios.get<{ code: number; data: { servers: (McpServerConfig & { id: string })[]; canManage: boolean; localSupported: boolean }; message?: string }>(
        "/api/mcp/servers/list", { headers: requestHeaders, signal: listController.signal }
      );
      if (listController.signal.aborted) return;
      if (data.code !== 200) throw new Error(data.message || "读取 MCP 服务失败");
      if (!Array.isArray(data.data?.servers) || data.data.servers.some(server =>
        !server || typeof server.id !== "string" || typeof server.name !== "string"
        || !Object.hasOwn(transportLabels, server.transport) || typeof server.enabled !== "boolean"
      )) throw new Error("MCP 服务列表格式错误");
      servers.value = data.data.servers;
      canManage.value = data.data.canManage === true;
      localSupported.value = data.data.localSupported === true;
    } catch (cause) {
      if (!listController.signal.aborted) listError.value = errorMessage(cause);
    } finally {
      if (!listController.signal.aborted) loading.value = false;
    }
  },
  { immediate: true }
);

function formatServerDesc(server: McpServerConfig) {
  const address = canManage.value ? (server.transport === "stdio" ? server.command : server.url) : undefined;
  const scope = server.codaEnabled === false ? "仅 Work 可用" : "Work 与 Coda 共用";
  return [transportLabels[server.transport], scope, address].filter(Boolean).join(" · ");
}

function errorMessage(cause: unknown) {
  return axios.isAxiosError(cause) ? cause.response?.data?.message || cause.message : cause instanceof Error ? cause.message : "操作失败";
}

function openEditor(server?: McpServerConfig) {
  if (!canManage.value || loading.value || (server?.id && pendingServers.value.has(server.id))) return;
  originalArgs = [...(server?.args ?? [])];
  form.value = {
    id: server?.id, name: server?.name ?? "", transport: server?.transport ?? (localSupported.value ? "stdio" : "http"),
    enabled: server?.enabled ?? true, codaEnabled: server?.codaEnabled !== false, command: server?.command ?? "", args: originalArgs.join("\n"),
    cwd: server?.cwd ?? "", env: server?.env ? JSON.stringify(server.env, null, 2) : "",
    url: server?.url ?? "", headers: server?.headers ? JSON.stringify(server.headers, null, 2) : "",
  };
  editorError.value = "";
  creationMode.value = "quick";
  settingsExpanded.value = false;
  testResult.value = undefined;
  editorVisible.value = true;
}

function finishImport(count: number) {
  editorVisible.value = false;
  refreshKey.value++;
  toast.success(`已导入 ${count} 个 MCP 服务`);
}

function parseRecord(value: string, label: string): Record<string, string> | undefined {
  if (!value.trim()) return undefined;
  let parsed: unknown;
  try { parsed = JSON.parse(value); }
  catch { throw new Error(`${label}必须是有效的 JSON 对象`); }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed) || Object.values(parsed).some(item => typeof item !== "string")) {
    throw new Error(`${label}必须是 JSON 对象，所有值均为字符串`);
  }
  return parsed as Record<string, string>;
}

function serverFromForm(): McpServerConfig {
  const value = form.value;
  const name = value.name.trim();
  if (!name) throw new Error("请填写 MCP 名称");
  const server: McpServerConfig = {
    ...(value.id ? { id: value.id } : {}),
    name,
    transport: value.transport,
    enabled: value.enabled,
    codaEnabled: value.codaEnabled,
  };
  if (value.transport === "stdio") {
    if (!localSupported.value) throw new Error("当前平台不支持本地 MCP，请改用远程连接");
    const command = value.command.trim();
    if (!command) throw new Error("请填写启动命令");
    return {
      ...server, command, args: value.args === originalArgs.join("\n") ? [...originalArgs] : value.args ? value.args.split(/\r?\n/) : [],
      ...(value.cwd.trim() ? { cwd: value.cwd.trim() } : {}), env: parseRecord(value.env, "环境变量"),
    };
  }
  const url = value.url.trim();
  if (!URL.canParse(url) || !["http:", "https:"].includes(new URL(url).protocol)) throw new Error("请输入有效的 HTTP 或 HTTPS 服务地址");
  return { ...server, url, headers: parseRecord(value.headers, "请求头") };
}

async function saveServer() {
  if (!canManage.value || saving.value || testing.value) return;
  editorError.value = "";
  try {
    const server = serverFromForm();
    saving.value = true;
    const { data } = await axios.put("/api/mcp/servers/save", { server }, { headers: requestHeaders, signal: controller.signal });
    if (controller.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "保存 MCP 服务失败");
    editorVisible.value = false;
    refreshKey.value++;
    toast.success("MCP 服务已保存");
  } catch (cause) {
    if (!controller.signal.aborted) editorError.value = errorMessage(cause);
  } finally { saving.value = false; }
}

async function testConnection() {
  if (!canManage.value || saving.value || testing.value) return;
  editorError.value = "";
  testResult.value = undefined;
  const currentController = new AbortController();
  testController = currentController;
  try {
    const server = serverFromForm();
    testing.value = true;
    const { data } = await axios.post<{ code: number; data: TestResult; message?: string }>(
      "/api/mcp/servers/test", { server }, { headers: requestHeaders, signal: currentController.signal }
    );
    if (currentController.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "MCP 连接失败");
    if (!Array.isArray(data.data?.tools)) throw new Error("MCP 工具列表格式错误");
    testResult.value = data.data;
  } catch (cause) {
    if (!currentController.signal.aborted) editorError.value = errorMessage(cause);
  } finally {
    if (testController === currentController) testing.value = false;
  }
}

async function setEnabled(server: McpServerConfig, enabled: boolean) {
  if (!canManage.value || loading.value || !server.id || pendingServers.value.has(server.id)) return;
  pendingServers.value.add(server.id);
  try {
    const { data } = await axios.post("/api/mcp/servers/setEnabled", { id: server.id, enabled }, { headers: requestHeaders, signal: controller.signal });
    if (controller.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "更新 MCP 状态失败");
    server.enabled = enabled;
  } catch (cause) {
    if (!controller.signal.aborted) toast.error(errorMessage(cause));
  } finally { pendingServers.value.delete(server.id); }
}

async function setCodaEnabled(server: McpServerConfig, codaEnabled: boolean) {
  if (!canManage.value || loading.value || !server.id || pendingServers.value.has(server.id)) return;
  pendingServers.value.add(server.id);
  try {
    const { data } = await axios.post("/api/mcp/servers/setEnabled", { id: server.id, codaEnabled }, { headers: requestHeaders, signal: controller.signal });
    if (controller.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "更新 Coda 可用状态失败");
    server.codaEnabled = codaEnabled;
  } catch (cause) {
    if (!controller.signal.aborted) toast.error(errorMessage(cause));
  } finally { pendingServers.value.delete(server.id); }
}

async function removeServer(server: McpServerConfig) {
  if (!canManage.value || loading.value || !server.id || pendingServers.value.has(server.id)) return;
  pendingServers.value.add(server.id);
  try {
    const { data } = await axios.delete("/api/mcp/servers/remove", { data: { id: server.id }, headers: requestHeaders, signal: controller.signal });
    if (controller.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "删除 MCP 服务失败");
    servers.value = servers.value.filter(item => item.id !== server.id);
    toast.success("MCP 服务已删除");
  } catch (cause) {
    if (!controller.signal.aborted) {
      toast.error(errorMessage(cause));
      refreshKey.value++;
    }
  } finally { pendingServers.value.delete(server.id); }
}
</script>

<style scoped lang="scss">
.mcpServers {
  min-width: 0;

  .mcpToolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace8) var(--uiSpace12);
    margin-bottom: var(--uiSpace8);

    .addServerButton {
      margin-left: auto;
    }
  }

  .listError {
    margin-bottom: var(--uiSpace12);
  }

  .serverList {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;

    &[aria-busy="true"] {
      min-height: 72px;
    }

    .serverWarning,
    .serverError {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      min-width: 0;

      > svg {
        flex-shrink: 0;
      }
    }

    .serverWarning {
      color: var(--uiWarningText);

      > svg {
        color: var(--uiWarningIcon);
      }
    }

    .serverError {
      color: var(--uiDangerText);

      > svg {
        color: var(--uiDangerIcon);
      }
    }

    .settingRowControl {
      .codaSwitch {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        margin-right: var(--uiSpace6);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
      }
    }
  }

  .listStatus {
    margin: var(--uiSpace16) 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-align: center;
  }
}

.dialogContent {
  min-width: 0;

  .methodField {
    .methodOption {
      display: flex;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace6);
      padding: var(--uiSpace4) 0;
    }
  }

  .serverForm {
    .connectionFields {
      display: grid;
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
      gap: var(--uiSpace16);
    }

    .selectBox {
      width: 100%;
    }

    .codeInput {
      :deep(input),
      :deep(textarea) {
        font-family: var(--uiFontMono);
        font-size: var(--uiFontBodySm);
        line-height: 1.6;
      }
    }

    .fieldHint {
      display: block;
      margin-top: var(--uiSpace6);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }

    .moreSettings {
      margin-bottom: var(--uiSpace12);

      .settingsSummary {
        margin-left: var(--uiSpace12);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        font-weight: 400;
      }
    }

    .enabledRow {
      display: flex;
      align-items: center;
      justify-content: space-between;
      flex-wrap: wrap;
      gap: var(--uiSpace8) var(--uiSpace12);

      .enabledSwitches {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: var(--uiSpace8) var(--uiSpace16);
      }

      .enabledControl {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
      }
    }

    @media (max-width: 520px) {
      .connectionFields {
        grid-template-columns: minmax(0, 1fr);
        gap: 0;
      }

      .enabledRow {
        align-items: flex-start;
        flex-direction: column;
        gap: var(--uiSpace6);
      }
    }
  }

  .connectionStatus {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace16);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    text-align: left;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    > svg {
      flex-shrink: 0;
    }

    .loadingIcon {
      animation: statusSpin 1s linear infinite;
    }

    .successIcon {
      color: var(--uiSuccessIcon);
    }

    .errorIcon {
      margin-top: 2px;
      color: var(--uiDangerIcon);
    }

    &.hasError {
      align-items: flex-start;
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    .errorText {
      flex: 1;
      min-width: 0;
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }

    .viewToolsButton {
      position: relative;
      display: inline-flex;
      align-items: center;
      padding: var(--uiSpace2) var(--uiSpace6);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiBrandText);
      font: inherit;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);
      cursor: pointer;
      touch-action: manipulation;
      transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), color var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover {
        background: var(--uiBrandTint);
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandContainer);
      }

      @media (max-width: 640px), (pointer: coarse) {
        &::before {
          position: absolute;
          top: 50%;
          left: 50%;
          width: max(100%, 44px);
          height: max(100%, 44px);
          transform: translate(-50%, -50%);
          content: "";
        }
      }
    }

    @media (prefers-reduced-motion: reduce) {
      .loadingIcon {
        animation: none;
      }
    }
  }
}

.toolList {
  .toolItem {
    padding: var(--uiSpace8) var(--uiSpace4);
    overflow-wrap: anywhere;

    & + .toolItem {
      border-top: 1px solid var(--uiBorderSubtle);
    }

    .toolName {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 600;
      line-height: var(--uiLineBodySm);
    }

    .toolDescription {
      margin: var(--uiSpace4) 0 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }
}

@keyframes statusSpin {
  to {
    transform: rotate(360deg);
  }
}
</style>

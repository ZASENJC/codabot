<template>
  <div class="pluginMarket" :aria-busy="loading">
    <div class="marketToolbar">
      <div class="marketActions">
        <div class="marketPrimaryActions">
          <actionButton v-if="(selectedType === 'ext' || selectedType === 'all') && workbenchInstalled" variant="secondary" size="medium" compactTouch @click="associationsVisible = true">
            <icon-settings :size="16" aria-hidden="true" />
            <span>默认打开方式</span>
          </actionButton>
          <template v-if="agentMarketEnabled && selectedType === 'agent'">
            <actionButton variant="secondary" size="medium" compactTouch :disabled="loading || !canManageAgents" @click="agentConnectVisible = true">
              <icon-link :size="16" aria-hidden="true" />
              <span>连接远程 Agent</span>
            </actionButton>
            <actionButton variant="secondary" size="medium" compactTouch :disabled="loading || !canManageAgents" @click="a2aSettingsVisible = true">
              <icon-settings :size="16" aria-hidden="true" />
              <span>A2A 服务</span>
            </actionButton>
          </template>
          <actionButton variant="brand" size="medium" compactTouch :loading="installing" aria-label="安装本地插件" @click="pluginFileInput?.click()">
            <icon-upload v-if="!installing" :size="16" aria-hidden="true" />
            <span>安装插件</span>
          </actionButton>
          <input ref="pluginFileInput" type="file" :accept="acceptedPluginFiles" hidden @change="installFile" />
        </div>
      </div>
      <div class="typeFilters" role="group" aria-label="插件类型" :style="{ '--filterCount': visiblePluginTypeKeys.length + 1 }">
        <button class="filterButton" type="button" :aria-pressed="selectedType === 'all'" @click="selectedType = 'all'">
          <span class="filterLabel">全部</span>
          <span v-if="installedCounts.all !== undefined" class="settingTag filterCount">{{ installedCounts.all }}</span>
        </button>
        <button
          v-for="type in visiblePluginTypeKeys"
          :key="type"
          class="filterButton"
          type="button"
          :disabled="type === 'agent' && !agentMarketEnabled"
          :title="type === 'agent' && !agentMarketEnabled ? '测试阶段，暂未开放' : undefined"
          :aria-pressed="selectedType === type"
          @click="selectedType = type">
          <span class="filterLabel">{{ pluginTypes[type].label }}</span>
          <span v-if="installedCounts[type] !== undefined" class="settingTag filterCount">{{ installedCounts[type] }}</span>
        </button>
      </div>
      <div class="marketSearch" role="search">
        <textInput v-model="searchQuery" placeholder="搜索插件" aria-label="搜索插件" clearable @clear="applySearchNow" />
      </div>
    </div>

    <inlineAlert v-for="message in visibleLoadErrors" :key="message" class="loadError" :title="message" type="error" showIcon />

    <div
      class="pluginList"
      role="list"
      aria-label="插件列表"
      :aria-busy="loading">
      <div
        v-for="plugin in visiblePlugins"
        :key="plugin.key"
        class="settingRow clickable pluginRow"
        role="listitem"
        tabindex="0"
        :aria-label="plugin.displayName"
        aria-haspopup="dialog"
        @click="openPlugin(plugin)"
        @keydown.enter.self.prevent="openPlugin(plugin)"
        @keydown.space.self.prevent="openPlugin(plugin)">
        <div class="settingRowText">
          <div class="settingRowTitle pluginRowTitle">
            <component :is="pluginTypes[plugin.type].icon" :size="16" class="pluginTypeIcon" aria-hidden="true" />
            <span class="pluginTitle">{{ plugin.displayName }}</span>
            <span v-if="hasMissingConfig(plugin)" class="missingConfigDot" title="有必填配置未填写" aria-label="有必填配置未填写" />
          </div>
          <div v-if="plugin.loadError" class="settingRowDesc pluginErrorDesc">
            <icon-alert-triangle :size="14" aria-hidden="true" />
            <span>{{ plugin.loadError }}</span>
          </div>
          <div v-else class="settingRowDesc">
            {{ formatPluginMeta(plugin) }}
          </div>
        </div>
        <div class="settingRowControl" @click.stop @keydown.stop>
          <actionButton
            v-if="!isInstalled(plugin)"
            variant="brand"
            compactTouch
            :loading="pendingPlugins.has(plugin.key)"
            :disabled="!canEditPlugin(plugin) || loading || pendingPlugins.has(plugin.key)"
            :aria-label="`安装 ${plugin.displayName}`"
            @click="installBuiltinPlugin(plugin)">
            安装
          </actionButton>
          <toggleSwitch
            v-else
            :modelValue="plugin.enabled !== false"
            :loading="pendingPlugins.has(plugin.key)"
            :disabled="!canEditPlugin(plugin) || loading || pendingPlugins.has(plugin.key)"
            :aria-label="`启用 ${plugin.displayName}`"
            @change="updatePlugin(plugin, 'setEnabled', $event === true)" />
        </div>
      </div>
    </div>
    <p v-if="loading" class="listStatus" role="status">正在加载插件…</p>
    <p v-else-if="!visiblePlugins.length && !visibleLoadErrors.length" class="listStatus">暂无符合条件的插件</p>

    <extensionAssociationsDialog v-if="associationsMounted" v-model="associationsVisible" />
    <agentEditorDialog v-if="selectedAgent" :key="selectedAgent.key" :agent="selectedAgent" :canManage="canManageAgents" @saved="refreshInstalled" @closed="selectedAgent = undefined" />
    <agentConnectDialog v-if="agentConnectVisible" @saved="refreshInstalled" @closed="agentConnectVisible = false" />
    <a2aSettingsDialog v-if="a2aSettingsVisible" @saved="refreshInstalled" @closed="a2aSettingsVisible = false" />
    <skillEditorDialog
      v-if="selectedSkill"
      :key="selectedSkill.key"
      :skill="selectedSkill"
      @saved="refreshInstalled"
      @closed="selectedSkill = undefined" />
    <modalDialog
      v-if="selectedPlugin"
      v-model="detailsVisible"
      width="520px"
      alignCenter
      destroyOnClose
      :closeOnPressEscape="!configForm?.busy"
      :showClose="!configForm?.busy"
      :beforeClose="closeDetails">
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" :data-tone="selectedPlugin.loadError ? 'danger' : 'info'">
          <component :is="pluginTypes[selectedPlugin.type].icon" aria-hidden="true" />
        </span>
        <span :id="titleId" :class="titleClass">{{ selectedPlugin.displayName }}</span>
        <span class="dialogSubtitle">{{ formatPluginMeta(selectedPlugin) }}</span>
      </template>
      <div class="pluginDetail">
        <div class="pluginDetailMeta">
          <span class="settingTag" :title="selectedPlugin.name">标识：{{ selectedPlugin.name }}</span>
          <span v-if="selectedPlugin.author" class="settingTag">作者：{{ selectedPlugin.author }}</span>
          <span v-if="selectedPlugin.license" class="settingTag">许可：{{ selectedPlugin.license }}</span>
          <a
            v-if="selectedPlugin.repository"
            class="repoLink"
            :href="selectedPlugin.repository"
            target="_blank"
            rel="noopener noreferrer"
            :aria-label="`${selectedPlugin.displayName} 的代码仓库`">
            <icon-external-link :size="14" aria-hidden="true" />
            <span>代码仓库</span>
          </a>
        </div>
        <div v-if="selectedPlugin.loadError" class="detailError" role="alert">
          <icon-alert-triangle :size="16" aria-hidden="true" />
          <span>{{ selectedPlugin.loadError }}</span>
        </div>
        <pluginConfigForm
          v-if="hasConfig(selectedPlugin)"
          ref="configForm"
          :key="selectedPlugin.key"
          class="pluginConfigSection"
          :plugin="selectedPlugin"
          :canManage="canConfigurePlugin(selectedPlugin)" />
        <details v-if="selectedPlugin.readme?.trim()" class="pluginReadme" :open="!hasConfig(selectedPlugin)">
          <summary>使用说明</summary>
          <div class="pluginContent" tabindex="0" aria-label="插件说明">
            <messageMarkdown :content="selectedPlugin.readme" />
          </div>
        </details>
        <p v-else-if="selectedPlugin.description" class="pluginDescription">{{ selectedPlugin.description }}</p>
      </div>
      <template #footer>
        <div class="detailSecondaryActions">
          <actionButton
            v-if="isInstalled(selectedPlugin) && (selectedPlugin.type === 'node' || selectedPlugin.type === 'skill' || selectedPlugin.type === 'tool' || selectedPlugin.type === 'ext' || (selectedPlugin.type === 'agent' && selectedPlugin.kind === 'local'))"
            size="medium"
            compactTouch
            :loading="exportingPlugins.has(selectedPlugin.key)"
            :disabled="loading || pendingPlugins.has(selectedPlugin.key) || (selectedPlugin.type === 'tool' && !canManageTools) || (selectedPlugin.type === 'agent' && !canManageAgents) || (selectedPlugin.type === 'ext' && !selectedPlugin.canManage)"
            :aria-label="`导出分享 ${selectedPlugin.displayName}`"
            @click="exportPlugin(selectedPlugin)">
            <icon-share v-if="!exportingPlugins.has(selectedPlugin.key)" :size="16" aria-hidden="true" />
            <span>导出分享</span>
          </actionButton>
          <actionButton
            v-if="selectedPlugin.type === 'agent' && selectedPlugin.cardUrl"
            size="medium"
            compactTouch
            @click="copyCard(selectedPlugin.cardUrl)">
            <icon-copy :size="16" aria-hidden="true" />
            <span>复制 Card</span>
          </actionButton>
          <popConfirm
            v-if="isInstalled(selectedPlugin) && canUninstallPlugin(selectedPlugin)"
            :title="`确定卸载“${selectedPlugin.displayName}”${selectedPlugin.type === 'skill' ? '及其附属文件' : ''}吗？`"
            width="280"
            confirmButtonText="卸载"
            cancelButtonText="取消"
            confirmButtonType="danger"
            @confirm="updatePlugin(selectedPlugin, 'uninstall')">
            <template #reference>
              <actionButton
                class="dangerTextButton"
                size="medium"
                compactTouch
                :loading="pendingPlugins.has(selectedPlugin.key)"
                :disabled="!canEditPlugin(selectedPlugin) || loading || pendingPlugins.has(selectedPlugin.key) || exportingPlugins.has(selectedPlugin.key)"
                :aria-label="`卸载 ${selectedPlugin.displayName}`">
                <icon-trash v-if="!pendingPlugins.has(selectedPlugin.key)" :size="16" aria-hidden="true" />
                <span>卸载</span>
              </actionButton>
            </template>
          </popConfirm>
        </div>
        <actionButton
          v-if="!isInstalled(selectedPlugin)"
          variant="brand"
          size="medium"
          compactTouch
          :loading="pendingPlugins.has(selectedPlugin.key)"
          :disabled="!canEditPlugin(selectedPlugin) || loading || pendingPlugins.has(selectedPlugin.key)"
          @click="installBuiltinPlugin(selectedPlugin)">
          安装插件
        </actionButton>
        <actionButton
          v-else-if="hasConfig(selectedPlugin)"
          variant="ink"
          size="medium"
          compactTouch
          :loading="configForm?.saving"
          :disabled="!canConfigurePlugin(selectedPlugin) || loading || pendingPlugins.has(selectedPlugin.key) || configForm?.busy || !configForm?.ready"
          @click="configForm?.save()">
          保存配置
        </actionButton>
        <actionButton
          v-if="selectedPlugin.type === 'skill'"
          variant="ink"
          size="medium"
          compactTouch
          :disabled="loading || pendingPlugins.has(selectedPlugin.key)"
          @click="
            selectedSkill = selectedPlugin;
            detailsVisible = false;
          ">
          <icon-edit :size="16" aria-hidden="true" />
          <span>编辑技能</span>
        </actionButton>
        <actionButton
          v-if="selectedPlugin.type === 'agent' && selectedPlugin.kind === 'local'"
          variant="ink"
          size="medium"
          compactTouch
          :disabled="!canManageAgents || loading || pendingPlugins.has(selectedPlugin.key)"
          @click="
            selectedAgent = selectedPlugin;
            detailsVisible = false;
          ">
          <icon-edit :size="16" aria-hidden="true" />
          <span>编辑 Agent</span>
        </actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { translate } from "@coda/i18n/vue";
import axios from "axios";
import { computed, defineAsyncComponent, markRaw, onMounted, onBeforeUnmount, ref, useTemplateRef, watch } from "vue";
import {
  IconAlertTriangle,
  IconBook,
  IconBox,
  IconCopy,
  IconEdit,
  IconExternalLink,
  IconFileText,
  IconLink,
  IconSettings,
  IconShare,
  IconSparkles2,
  IconTool,
  IconTrash,
  IconUpload,
} from "@tabler/icons-vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import saveFile from "@/lib/saveFile";
import { writeClipboardText } from "@/lib/clipboard";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import popConfirm from "@/components/ui/popConfirm.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import type pluginConfigFormComponent from "./pluginConfigForm.vue";
import skillEditorDialog from "./skillEditorDialog.vue";
import agentEditorDialog from "./agentEditorDialog.vue";
import agentConnectDialog from "./agentConnectDialog.vue";
import a2aSettingsDialog from "./a2aSettingsDialog.vue";
import type { Plugin, PluginType } from "./types";
import { appProduct, isStandaloneApp } from "@/lib/appProduct";
import { workbenchInstalled } from "@/lib/workbenchState";
import { installPluginFile } from "../../installPluginFile";
import { hasBuiltinToolConfigComponent } from "@/components/builtinTools/registry";

const { visible = true } = defineProps<{ visible?: boolean }>();
// 默认打开方式属于工作台的文件扩展，首次打开时才加载工作台。
const extensionAssociationsDialog = defineAsyncComponent(() => import("@/lib/workbench").then(({ loadWorkbench }) => loadWorkbench()).then(workbench => workbench.loadExtensionAssociationsDialog()));
const associationsVisible = ref(false);
const associationsMounted = ref(false);
watch(associationsVisible, open => { if (open) associationsMounted.value = true; });
// ACT: Agent 插件仍在测试，暂时关闭入口。
const agentMarketEnabled = false;
const canUseWorkPlugins = appProduct === "bot" || appProduct === "work";
const botOnlyToolPlugins = new Set(["qqOfficial", "qqOnebot", "mailbox", "fishPet"]);
const acceptedPluginFiles = [
  ...(canUseWorkPlugins ? [".umd.js"] : []),
  ".tool.js",
  ...(agentMarketEnabled ? [".agent.zip"] : []),
  ".zip,.md,.tar,.tar.gz,.tgz",
].join(",");
const pluginTypes = {
  node: { label: "节点", path: canUseWorkPlugins ? "nodes" : null, icon: IconBox, tagType: "primary" },
  ext: { label: "文件扩展", path: canUseWorkPlugins ? "ext" : null, icon: IconFileText, tagType: "info" },
  skill: { label: "技能", path: "skills", icon: IconBook, tagType: "success" },
  tool: { label: "工具", path: "tools", icon: IconTool, tagType: "warning" },
  agent: { label: "Agent", path: agentMarketEnabled ? "agents" : null, icon: IconSparkles2, tagType: "danger" },
} as const;
const visiblePluginTypeKeys = (Object.keys(pluginTypes) as PluginType[]).filter(
  (type) => canUseWorkPlugins || (type !== "node" && type !== "ext"),
);
// ACT: 在线插件市场已关闭，列表展示本机已安装插件与内置可选插件；恢复市场需重新接入 tf 列表与安装接口。
const selectedType = ref<PluginType | "all">("all");
const installedPlugins = ref<Plugin[]>([]);
const loading = ref(false);
const loadErrors = ref<Partial<Record<PluginType, string>>>({});
const canManageTools = ref(false);
const canManageAgents = ref(false);
const selectedAgent = ref<Plugin>();
const agentConnectVisible = ref(false);
const a2aSettingsVisible = ref(false);
const pendingPlugins = ref(new Set<string>());
const exportingPlugins = ref(new Set<string>());
const pluginFileInput = ref<HTMLInputElement>();
const installing = ref(false);
const refreshKey = ref(0);
const refreshInstalled = () => {
  refreshKey.value++;
};
onMounted(() => window.addEventListener("coda:plugin-installed", refreshInstalled));
onBeforeUnmount(() => {
  window.removeEventListener("coda:plugin-installed", refreshInstalled);
  clearTimeout(searchTimer);
});
const pluginConfigForm = defineAsyncComponent(() => import("./pluginConfigForm.vue"));
const configForm = useTemplateRef<InstanceType<typeof pluginConfigFormComponent>>("configForm");
const selectedPlugin = ref<Plugin>();
const selectedSkill = ref<Plugin>();
const detailsVisible = ref(false);
const messageMarkdown = defineAsyncComponent(() => import("@/components/messageMarkdown.vue"));
const requestHeaders = { "x-coda-workspace": "1" };

const searchQuery = ref("");
const appliedQuery = ref("");
let searchTimer: ReturnType<typeof setTimeout> | undefined;

watch(searchQuery, (value) => {
  clearTimeout(searchTimer);
  const trimmed = value.trim();
  if (!trimmed) {
    appliedQuery.value = "";
    return;
  }
  searchTimer = setTimeout(() => {
    appliedQuery.value = trimmed;
  }, 150);
});

function applySearchNow() {
  clearTimeout(searchTimer);
  appliedQuery.value = searchQuery.value.trim();
}

const installedCounts = computed(() => {
  const counts: Partial<Record<PluginType | "all", number>> = {};
  if (loading.value) return counts;
  if (!Object.keys(loadErrors.value).length) counts.all = installedPlugins.value.length;
  for (const type of visiblePluginTypeKeys) {
    if (!loadErrors.value[type]) counts[type] = installedPlugins.value.filter((plugin) => plugin.type === type).length;
  }
  return counts;
});
const visibleLoadErrors = computed(() =>
  Object.entries(loadErrors.value)
    .filter(([type]) => selectedType.value === "all" || type === selectedType.value)
    .map(([, message]) => message)
);
const visiblePlugins = computed(() =>
  installedPlugins.value.filter(
    (plugin) =>
      (selectedType.value === "all" || plugin.type === selectedType.value) &&
      [plugin.name, plugin.displayName, plugin.author, plugin.description].some((value) =>
        value?.toLowerCase().includes(appliedQuery.value.toLowerCase())
      )
  )
);

function formatPluginMeta(plugin: Plugin) {
  return [
    pluginTypes[plugin.type].label,
    plugin.builtin ? "内置" : undefined,
    !isInstalled(plugin) ? "未安装" : undefined,
    plugin.version ? `v${plugin.version}` : "版本未知",
  ].filter(Boolean).join(" · ");
}

function isInstalled(plugin: Plugin) {
  return plugin.installed !== false;
}

function canUninstallPlugin(plugin: Plugin) {
  return !(plugin.builtin && !plugin.optional && (plugin.type === "node" || plugin.type === "tool"));
}

function hasConfig(plugin: Plugin) {
  return isInstalled(plugin) &&
    (plugin.type === "tool" || plugin.type === "node" || plugin.type === "ext") &&
    !!(plugin.configRules?.length || (plugin.type === "tool" && (plugin.configComponent || hasBuiltinToolConfigComponent(plugin.name))));
}

function closeDetails(done: () => void) {
  void (configForm.value?.prepareClose() ?? Promise.resolve()).then(done, () => {});
}

function openPlugin(plugin: Plugin) {
  selectedPlugin.value = plugin;
  detailsVisible.value = true;
}

function canConfigurePlugin(plugin: Plugin) {
  if (!isInstalled(plugin)) return false;
  return plugin.type === "node" || plugin.type === "ext" ? plugin.canConfigure === true : plugin.type === "tool" && canManageTools.value;
}

function hasMissingConfig(plugin: Plugin) {
  if (!isInstalled(plugin) || !canConfigurePlugin(plugin)) return false;
  return (plugin.configRules ?? []).some((rule) => {
    const required = rule.required === true || (Array.isArray(rule.validate) && rule.validate.some((validation) =>
      validation && typeof validation === "object" && "required" in validation && validation.required === true));
    if (!required || typeof rule.field !== "string") return false;
    const config = plugin.config ?? {};
    const value = Object.hasOwn(config, rule.field) ? config[rule.field] : rule.value;
    return value == null || (typeof value === "string" && !value.trim()) || (Array.isArray(value) && !value.length);
  });
}

watch(
  () => [visible, refreshKey.value],
  async (_value, _previous, onCleanup) => {
    if (!visible) return;
    const controller = new AbortController();
    onCleanup(() => controller.abort());
    loading.value = true;
    loadErrors.value = {};
    canManageTools.value = false;
    canManageAgents.value = false;
    installedPlugins.value = [];
    const results = await Promise.all(
      visiblePluginTypeKeys.map(async (type) => {
        const category = pluginTypes[type];
        if (!category.path) return [];
        try {
          const { data } = await axios.get(`/api/${category.path}/${type === "ext" ? "list" : "get"}`, {
            signal: controller.signal,
            headers: { ...requestHeaders, "Cache-Control": "no-cache" },
          });
          const items = type === "tool" ? data.data?.tools : type === "agent" ? data.data?.agents : data.data;
          if (data.code !== 200 || !Array.isArray(items) || items.some((item) => !item || typeof item.name !== "string"))
            throw new Error(`${category.label}列表格式错误`);
          if (controller.signal.aborted) return [];
          if (type === "tool") canManageTools.value = data.data.canManage === true;
          if (type === "agent") canManageAgents.value = data.data.canManage === true;
          const filteredItems = isStandaloneApp && type === "tool"
            ? items.filter((item) => !botOnlyToolPlugins.has(item.name))
            : items;
          return filteredItems.map((item) => ({
            ...item,
            type,
            key: `${type}:${item.name}`,
            displayName: item.displayName || item.name,
            configRules: markRaw(item.configRules ?? []),
          } as Plugin));
        } catch (error) {
          if (!controller.signal.aborted) loadErrors.value[type] = errorMessage(error, `加载${category.label}失败，请重新打开列表重试`);
          return [];
        }
      })
    );
    if (controller.signal.aborted) return;
    const list = results.flat();
    installedPlugins.value = list;
    if (selectedPlugin.value) {
      selectedPlugin.value = list.find((item) => item.key === selectedPlugin.value?.key) ?? selectedPlugin.value;
    }
    loading.value = false;
  },
  { immediate: true }
);

function errorMessage(error: unknown, fallback: string) {
  if (axios.isAxiosError(error)) return typeof error.response?.data?.message === "string" ? error.response.data.message : fallback;
  return error instanceof Error ? error.message : fallback;
}

async function copyCard(url: string) {
  try {
    await writeClipboardText(url);
    toast.success("Agent Card 地址已复制");
  } catch {
    await confirmDialog.alert(url, "Agent Card 地址", { confirmButtonText: "关闭", closeOnClickModal: false }).catch(() => {});
  }
}

function canEditPlugin(plugin: Plugin) {
  return (
    plugin.type === "node" ||
    plugin.type === "skill" ||
    (plugin.type === "ext" && plugin.canManage === true) ||
    (plugin.type === "tool" && canManageTools.value) ||
    (plugin.type === "agent" && canManageAgents.value)
  );
}

async function installFile(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file || installing.value) return;
  installing.value = true;
  try {
    const type = /\.agent\.zip$/i.test(file.name)
      ? "agent"
      : /^ext-[a-z][a-zA-Z0-9]*\.umd\.js$/.test(file.name)
      ? "ext"
      : /\.umd\.js$/i.test(file.name)
      ? "node"
      : /\.tool\.js$/i.test(file.name)
      ? "tool"
      : /\.(zip|md|tar|tar\.gz|tgz)$/i.test(file.name)
      ? "skill"
      : undefined;
    if (!type) throw new Error(canUseWorkPlugins
      ? "请选择文件扩展 ext-*.umd.js、Agent .agent.zip、节点 .umd.js、工具 .tool.js 或技能 .zip、.md、.tar、.tar.gz、.tgz 文件"
      : "请选择工具 .tool.js 或技能 .zip、.md、.tar、.tar.gz、.tgz 文件");
    if (!canUseWorkPlugins && (type === "node" || type === "ext")) throw new Error(`当前应用不支持安装${pluginTypes[type].label}插件`);
    if (type === "agent" && !agentMarketEnabled) throw new Error("Agent 功能处于测试阶段，暂未开放安装");
    await installPluginFile(type, file);
    toast.success(`${pluginTypes[type].label}已安装`);
  } catch (error) {
    toast.error(errorMessage(error, "安装插件失败，请重试"));
  } finally {
    installing.value = false;
  }
}

async function exportPlugin(plugin: Plugin) {
  if (
    !isInstalled(plugin) ||
    (plugin.type === "agent" && (plugin.kind !== "local" || !canManageAgents.value)) ||
    exportingPlugins.value.has(plugin.key) ||
    pendingPlugins.value.has(plugin.key) ||
    loading.value ||
    (plugin.type === "tool" && !canManageTools.value) ||
    (plugin.type === "ext" && !plugin.canManage)
  )
    return;
  exportingPlugins.value.add(plugin.key);
  try {
    const fileName = `${plugin.name}.${plugin.type === "node" || plugin.type === "ext" ? "umd.js" : plugin.type === "tool" ? "tool.js" : plugin.type === "agent" ? "agent.zip" : "zip"}`;
    await saveFile(
      () =>
        axios
          .get<Blob>("/api/plugins/export", { params: { type: plugin.type, name: plugin.name }, responseType: "blob", headers: requestHeaders })
          .then(({ data }) => data),
      fileName
    );
  } catch (error) {
    let message = errorMessage(error, "导出插件失败，请重试");
    if (axios.isAxiosError(error) && error.response?.data instanceof Blob) {
      const data = await error.response.data
        .text()
        .then(JSON.parse)
        .catch(() => null);
      if (typeof data?.message === "string") message = data.message;
    }
    toast.error(message);
  } finally {
    exportingPlugins.value.delete(plugin.key);
  }
}

async function installBuiltinPlugin(plugin: Plugin) {
  if (isInstalled(plugin) || plugin.type !== "tool" || !canEditPlugin(plugin) || loading.value || pendingPlugins.value.has(plugin.key)) return;
  pendingPlugins.value.add(plugin.key);
  try {
    const { data } = await axios.post("/api/tools/install", { name: plugin.name }, { headers: requestHeaders });
    if (data.code !== 200) throw new Error(data.message || "安装插件失败");
    toast.success(`${plugin.displayName}已安装`);
    window.dispatchEvent(new CustomEvent("coda:plugin-installed", { detail: { type: plugin.type, name: plugin.name } }));
  } catch (error) {
    toast.error(errorMessage(error, "安装插件失败，请重试"));
  } finally {
    pendingPlugins.value.delete(plugin.key);
  }
}

async function updatePlugin(plugin: Plugin, action: "setEnabled" | "uninstall", enabled?: boolean) {
  if (
    !isInstalled(plugin) ||
    !canEditPlugin(plugin) ||
    loading.value ||
    pendingPlugins.value.has(plugin.key) ||
    exportingPlugins.value.has(plugin.key) ||
    (action === "uninstall" && !canUninstallPlugin(plugin))
  )
    return;
  pendingPlugins.value.add(plugin.key);
  const actionLabel = action === "uninstall" ? translate("卸载插件") : translate("更新插件状态");
  try {
    const url = `/api/${pluginTypes[plugin.type].path}/${action}`;
    const { data } =
      action === "uninstall"
        ? await axios.delete(url, { data: { name: plugin.name }, headers: requestHeaders })
        : await axios.put(url, { name: plugin.name, enabled }, { headers: requestHeaders });
    if (data.code !== 200) throw new Error(data.message || `${actionLabel}失败`);
    if (action === "uninstall") {
      installedPlugins.value = installedPlugins.value.filter((item) => item.key !== plugin.key);
      if (selectedSkill.value?.key === plugin.key) selectedSkill.value = undefined;
      if (selectedAgent.value?.key === plugin.key) selectedAgent.value = undefined;
      if (selectedPlugin.value?.key === plugin.key) {
        detailsVisible.value = false;
        selectedPlugin.value = undefined;
      }
      if (plugin.optional) refreshInstalled();
      toast.success("插件已卸载");
    } else plugin.enabled = enabled;
    if (plugin.type === "node")
      window.dispatchEvent(new CustomEvent("coda:plugin-installed", { detail: { type: plugin.type, name: plugin.name } }));
    if (plugin.type === "ext") window.dispatchEvent(new CustomEvent("coda:ext-updated", { detail: { name: plugin.name } }));
  } catch (error) {
    toast.error(errorMessage(error, `${actionLabel}失败，请重试`));
  } finally {
    pendingPlugins.value.delete(plugin.key);
  }
}
</script>

<style lang="scss" scoped>
.pluginMarket {
  min-width: 0;

  .marketToolbar {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    margin-bottom: var(--uiSpace12);

    .marketActions {
      display: flex;
      align-items: center;
      justify-content: space-between;
      flex-wrap: wrap;
      gap: var(--uiSpace8);

      .marketPrimaryActions {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: var(--uiSpace8);
        margin-left: auto;
      }
    }

    .typeFilters {
      display: grid;
      grid-template-columns: repeat(var(--filterCount, 6), minmax(0, 1fr));
      gap: var(--uiSpace2);
      padding: var(--uiSpace2);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);

      .filterButton {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        gap: var(--uiSpace4);
        min-width: 0;
        min-height: 28px;
        padding: var(--uiSpace2) var(--uiSpace6);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        font: inherit;
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        .filterLabel {
          min-width: 0;
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .filterCount {
          font-variant-numeric: tabular-nums;
        }

        &:hover:not(:disabled):not([aria-pressed="true"]) {
          color: var(--uiTextPrimary);
        }

        &:disabled {
          color: var(--uiTextDisabled);
          opacity: 0.4;
          cursor: not-allowed;
        }

        &[aria-pressed="true"] {
          background: var(--uiBgElevated);
          color: var(--uiTextPrimary);
          font-weight: 500;
          box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
        }

        &:focus-visible {
          outline: 0;
          background: var(--uiBrandTintStrong);
          color: var(--uiTextPrimary);
        }
      }

      @media (max-width: 480px) {
        grid-template-columns: repeat(3, minmax(0, 1fr));
        border-radius: var(--uiRadiusMd);

        .filterButton {
          border-radius: var(--uiRadiusSm);
        }
      }
    }

    .marketSearch {
      min-width: 0;
    }
  }

  .loadError {
    margin-bottom: var(--uiSpace12);
  }

  .pluginList {
    display: flex;
    flex-direction: column;
    min-width: 0;

    .pluginRow {
      .pluginRowTitle {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;

        .pluginTypeIcon {
          flex-shrink: 0;
          color: var(--uiTextSecondary);
        }

        .pluginTitle {
          min-width: 0;
          overflow-wrap: anywhere;
        }

        .missingConfigDot {
          width: 6px;
          height: 6px;
          flex-shrink: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrand);
        }
      }

      .pluginErrorDesc {
        display: flex;
        align-items: center;
        gap: var(--uiSpace4);
        min-width: 0;
        color: var(--uiDangerText);

        > svg {
          flex-shrink: 0;
          color: var(--uiDangerIcon);
        }

        > span {
          min-width: 0;
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }
    }
  }

  .listStatus {
    margin: var(--uiSpace24) 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-align: center;
  }
}

.pluginDetail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;

  .pluginDetailMeta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8) var(--uiSpace12);
    min-width: 0;

    .settingTag {
      white-space: normal;
      overflow-wrap: anywhere;
    }

    .repoLink {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      padding-inline: var(--uiSpace2);
      border-radius: var(--uiRadiusSm);
      color: var(--uiBrandText);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      text-decoration: none;

      &:hover {
        text-decoration: underline;
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTintStrong);
        text-decoration: underline;
      }
    }
  }

  .detailError {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    overflow-wrap: anywhere;

    > svg {
      flex-shrink: 0;
      margin-top: 1px;
      color: var(--uiDangerIcon);
    }
  }

  .pluginConfigSection {
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillDefault);
  }

  .pluginReadme {
    > summary {
      border-radius: var(--uiRadiusSm);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      cursor: pointer;

      &:hover {
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: 0;
        background: var(--uiBrandTintStrong);
        color: var(--uiTextPrimary);
      }
    }

    &[open] > summary {
      margin-bottom: var(--uiSpace8);
    }
  }

  .pluginContent {
    overflow-wrap: anywhere;
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);
  }

  .pluginDescription {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);
    overflow-wrap: anywhere;
  }
}

.detailSecondaryActions {
  display: flex;
  justify-content: center;
  flex-wrap: wrap;
  gap: var(--uiSpace4);

  &:empty {
    display: none;
  }

  .dangerTextButton.actionButton {
    color: var(--uiDangerText);

    &:hover:not(:disabled),
    &:focus-visible {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    &:active:not(:disabled) {
      background: var(--uiDangerTintHover);
      color: var(--uiDangerText);
    }
  }
}
</style>

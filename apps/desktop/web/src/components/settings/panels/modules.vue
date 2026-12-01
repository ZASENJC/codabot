<template>
  <div class="modules" :aria-busy="loading">
    <div v-for="item in registeredModules" :key="item.id" class="settingRow">
      <div class="settingRowText">
        <span :id="`moduleTitle-${item.id}`" class="settingRowTitle">{{ item.displayName }}</span>
        <span class="settingRowDesc">{{ moduleDescription(item.id) }}</span>
        <span v-if="item.id === 'work' && workbenchState?.error && !workbenchState.downloading" class="settingRowDesc workbenchError" role="alert">{{ workbenchState.error }}</span>
      </div>
      <div class="settingRowControl">
        <template v-if="item.id === 'work'">
          <template v-if="workbenchInstalled">
            <span v-if="workbenchDownloadable" class="settingTag">v{{ workbenchState?.version }}</span>
            <toggleSwitch
              :modelValue="workbenchEnabled"
              :loading="switchingWorkbench"
              :disabled="workbenchBusy"
              :aria-labelledby="`moduleTitle-${item.id}`"
              @change="value => toggleWorkbench(value)" />
            <actionButton
              v-if="workbenchDownloadable"
              variant="danger"
              size="medium"
              iconOnly
              compactTouch
              :loading="removingWorkbench"
              :disabled="workbenchBusy"
              :aria-label="`删除 ${item.displayName}`"
              @click="removeInstalledWorkbench">
              <icon-trash :size="16" aria-hidden="true" />
            </actionButton>
          </template>
          <actionButton
            v-else
            variant="primary"
            size="medium"
            compactTouch
            :loading="workbenchState?.downloading"
            :disabled="workbenchBusy"
            @click="startWorkbenchDownload">
            {{ workbenchState?.downloading ? "正在下载" : workbenchState?.error ? "重新下载" : "下载" }}
          </actionButton>
        </template>
        <template v-else-if="item.id === 'harness'">
          <toggleSwitch
            v-if="workbenchInstalled"
            :modelValue="harnessEnabled"
            :loading="switchingHarness"
            :disabled="switchingHarness"
            :aria-labelledby="`moduleTitle-${item.id}`"
            @change="value => toggleHarness(value)" />
          <span v-else class="settingTag">需先下载工作台包</span>
        </template>
      </div>
    </div>
    <div class="settingSubTitle">本机独立模块</div>
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowDesc">本机安装的独立模块</span>
      </div>
      <div class="settingRowControl">
        <actionButton variant="secondary" size="medium" compactTouch :loading="loading" :disabled="loading" @click="loadModules">
          <icon-refresh v-if="!loading" :size="16" aria-hidden="true" />
          <span>刷新</span>
        </actionButton>
      </div>
    </div>
    <div v-if="moduleList.length" class="moduleItems" role="list" aria-label="模块列表">
      <div v-for="item in moduleList" :key="item.id" class="settingRow" role="listitem">
        <div class="settingRowText">
          <span class="settingRowTitle">{{ item.label }}</span>
          <span class="settingRowDesc">{{ item.id }}</span>
        </div>
        <div class="settingRowControl">
          <span class="settingTag">{{ item.enabled ? "已启用" : "已停用" }}</span>
          <actionButton
            v-if="item.enabled && workbenchAvailable"
            variant="secondary"
            size="medium"
            compactTouch
            :disabled="pendingModules.has(item.id)"
            :aria-label="`打开 ${item.label}`"
            @click="openModule(item.id)">
            打开
          </actionButton>
          <actionButton
            v-if="item.enabled"
            variant="secondary"
            size="medium"
            compactTouch
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`停用 ${item.label}`"
            @click="runModuleAction(item, 'disable')">
            停用
          </actionButton>
          <actionButton
            v-else
            variant="secondary"
            size="medium"
            compactTouch
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`启用 ${item.label}`"
            @click="runModuleAction(item, 'enable')">
            启用
          </actionButton>
          <actionButton
            variant="danger"
            size="medium"
            iconOnly
            compactTouch
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`卸载 ${item.label}`"
            @click="runModuleAction(item, 'uninstall')">
            <icon-trash :size="16" aria-hidden="true" />
          </actionButton>
        </div>
      </div>
    </div>
    <p v-else class="moduleHint" role="status">{{ loading ? "正在读取模块列表…" : "暂无已安装模块" }}</p>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { IconRefresh, IconTrash } from "@tabler/icons-vue";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { productModuleList, type ProductModuleId } from "@coda/contracts/productModules";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { harnessEnabled, workbenchAvailable, workbenchEnabled } from "@/lib/appMode";
import { hostCapabilities, isWeb } from "@/lib/host";
import { removeWorkbench, setHarnessEnabled, setWorkbenchEnabled } from "@/lib/modeRoute";
import { isMobile } from "@/lib/platform";
import { downloadWorkbench, refreshWorkbenchState, workbenchDownloadable, workbenchInstalled, workbenchState } from "@/lib/workbenchState";

type HostModule = { id: string; label: string; enabled: boolean };

const props = defineProps<{ visible: boolean }>();
const router = useRouter();
const headers = { "x-coda-workspace": "1" };
const lifetime = new AbortController();
const moduleList = ref<HostModule[]>([]);
const loading = ref(false);
const pendingModules = ref(new Set<string>());
let requestId = 0;

// 按注册表列出已有模块包的产品模块；Science 在有模块包后才出现。
const registeredModules = computed(() => productModuleList.filter(item => {
  if (item.id === "work") return true;
  if (item.id === "harness") return !isMobile && !isWeb && (hostCapabilities.agent || hostCapabilities.modules);
  return false;
}));

function moduleDescription(id: ProductModuleId) {
  if (id === "work") {
    return workbenchInstalled.value
      ? "Work 首页、画布、文件面板与素材库。关闭后界面隐藏 Work 入口，Coda 仍可在后台操作工作台；删除后 Coda 也不再操作。工程与会话保留。"
      : "Work 首页、画布、文件面板与素材库，下载后使用；未下载时界面不展示 Work。";
  }
  if (id === "harness") {
    return workbenchInstalled.value
      ? "面向开发者的编程 Agent（/module/*）。M2 独立拆包前前端随工作台包提供；关闭后界面隐藏 Harness 入口，会话与工程保留。"
      : "面向开发者的编程 Agent（/module/*）。M2 独立拆包前前端随工作台包提供，请先下载上方 Coda for Work 模块包。";
  }
  return "";
}

async function loadModules() {
  const current = ++requestId;
  loading.value = true;
  try {
    const { data } = await axios.get<{ code: number; data: HostModule[]; message: string }>("/api/modules/list", {
      headers,
      signal: lifetime.signal,
    });
    if (current !== requestId || lifetime.signal.aborted) return;
    if (data.code !== 200) throw new Error(data.message || "读取模块列表失败");
    moduleList.value = data.data;
  } catch (err) {
    if (current === requestId && !lifetime.signal.aborted) {
      toast.error(axios.isAxiosError<{ message?: string }>(err)
        ? err.response?.data?.message || "读取模块列表失败"
        : err instanceof Error ? err.message : "读取模块列表失败");
    }
  } finally {
    if (current === requestId && !lifetime.signal.aborted) loading.value = false;
  }
}

async function openModule(id: string) {
  await router.push(`/module/${encodeURIComponent(id)}`);
}

async function runModuleAction(item: HostModule, action: "enable" | "disable" | "uninstall") {
  if (pendingModules.value.has(item.id)) return;
  if (action === "uninstall") {
    const confirmed = await confirmDialog.confirm(`卸载“${item.label}”？模块数据和用户文件将保留。`, "卸载模块", {
      confirmButtonText: "卸载", cancelButtonText: "取消", type: "warning",
    }).then(() => true, () => false);
    if (!confirmed || lifetime.signal.aborted) return;
  }
  pendingModules.value.add(item.id);
  try {
    const { data } = await axios.post<{ code: number; message: string }>(
      "/api/modules/run",
      { name: item.id, action, input: {} },
      { headers, signal: lifetime.signal },
    );
    if (data.code !== 200) throw new Error(data.message || "模块操作失败");
    if (action === "uninstall") moduleList.value = moduleList.value.filter(entry => entry.id !== item.id);
    else item.enabled = action === "enable";
    window.dispatchEvent(new CustomEvent("coda:modules-updated", { detail: { name: item.id, action } }));
  } catch (err) {
    if (!lifetime.signal.aborted) {
      toast.error(axios.isAxiosError<{ message?: string }>(err)
        ? err.response?.data?.message || "模块操作失败，请重试"
        : err instanceof Error ? err.message : "模块操作失败，请重试");
    }
  } finally {
    pendingModules.value.delete(item.id);
  }
}

const switchingWorkbench = ref(false);
const removingWorkbench = ref(false);
const switchingHarness = ref(false);
const workbenchBusy = computed(() => switchingWorkbench.value || removingWorkbench.value || Boolean(workbenchState.value?.downloading));

// 下载在服务端后台进行，页面轮询状态；结束时成功给出提示，失败原因显示在这一行。
async function startWorkbenchDownload() {
  try {
    await downloadWorkbench();
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "下载工作台失败，请重试");
  }
}
watch(() => workbenchState.value?.downloading, (downloading, previous) => {
  if (previous && !downloading && workbenchInstalled.value) toast.success("Coda for Work 已下载");
});

async function removeInstalledWorkbench() {
  if (workbenchBusy.value) return;
  const confirmed = await confirmDialog.confirm(
    "删除后 Work 首页、工作台、素材库界面及内置 Harness 页面都会移除，界面只保留 Coda，Coda 也不再操作工作台。工程文件与会话保留，可随时在这里重新下载。",
    "删除 Coda for Work",
    { confirmButtonText: "删除", cancelButtonText: "取消", type: "warning" },
  ).then(() => true, () => false);
  if (!confirmed) return;
  removingWorkbench.value = true;
  try {
    await removeWorkbench();
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "删除工作台失败，请重试");
  } finally {
    removingWorkbench.value = false;
  }
}

// 关闭前确认：会离开 Work 回到 Coda。前台工作台另有离开确认（含运行中的任务）；后台工作台只保存、释放占用后关闭，不再逐项确认任务。
async function toggleWorkbench(enabled: boolean) {
  if (switchingWorkbench.value) return;
  if (!enabled) {
    const confirmed = await confirmDialog.confirm(
      "关闭后 Work 首页与工作台都会隐藏，界面只保留 Coda；Coda 仍可在后台操作工作台。工程文件与会话保留，可随时在这里重新开启。",
      "关闭 Coda for Work",
      { confirmButtonText: "关闭", cancelButtonText: "取消", type: "warning" },
    ).then(() => true, () => false);
    if (!confirmed) return;
  }
  switchingWorkbench.value = true;
  try {
    await setWorkbenchEnabled(enabled);
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "保存 Work 开关失败，请重试");
  } finally {
    switchingWorkbench.value = false;
  }
}

async function toggleHarness(enabled: boolean) {
  if (switchingHarness.value) return;
  switchingHarness.value = true;
  try {
    await setHarnessEnabled(enabled);
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "保存 Harness 开关失败，请重试");
  } finally {
    switchingHarness.value = false;
  }
}

function refreshModules() {
  if (props.visible) void loadModules();
}

watch(() => props.visible, visible => {
  if (!visible) return;
  void loadModules();
  void refreshWorkbenchState().catch(() => {});
}, { immediate: true });
onMounted(() => {
  window.addEventListener("coda:modules-updated", refreshModules);
  window.addEventListener("coda:plugin-installed", refreshModules);
});
onBeforeUnmount(() => {
  lifetime.abort();
  window.removeEventListener("coda:modules-updated", refreshModules);
  window.removeEventListener("coda:plugin-installed", refreshModules);
});
</script>

<style lang="scss" scoped>
.modules {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;

  .moduleItems {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .workbenchError {
    color: var(--uiDangerText);
  }

  .moduleHint {
    margin: var(--uiSpace12) 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-align: center;
  }
}
</style>

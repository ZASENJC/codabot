<template>
  <div class="modules" :aria-busy="loading">
    <div class="settingRow">
      <div class="settingRowText">
        <span id="workbenchSwitchTitle" class="settingRowTitle">工作台</span>
        <span class="settingRowDesc">Work 首页、画布与文件面板、内置 Agent 与 DSH。关闭后只保留 Coda，Coda 也不再操作工作台；工程与会话保留。</span>
      </div>
      <div class="settingRowControl">
        <el-switch
          :modelValue="workbenchEnabled"
          :loading="switchingWorkbench"
          :disabled="switchingWorkbench"
          aria-labelledby="workbenchSwitchTitle"
          @change="value => toggleWorkbench(value === true)" />
      </div>
    </div>
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowDesc">本机安装的独立模块</span>
      </div>
      <div class="settingRowControl">
        <el-button :icon="IconRefresh" :loading="loading" :disabled="loading" @click="loadModules">刷新</el-button>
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
          <el-button
            v-if="item.enabled && workbenchEnabled"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`打开 ${item.label}`"
            @click="openModule(item.id)">
            打开
          </el-button>
          <el-button
            v-if="item.enabled"
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`停用 ${item.label}`"
            @click="runModuleAction(item, 'disable')">
            停用
          </el-button>
          <el-button
            v-else
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`启用 ${item.label}`"
            @click="runModuleAction(item, 'enable')">
            启用
          </el-button>
          <el-button
            type="danger"
            circle
            :icon="IconTrash"
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`卸载 ${item.label}`"
            @click="runModuleAction(item, 'uninstall')" />
        </div>
      </div>
    </div>
    <p v-else class="moduleHint" role="status">{{ loading ? "正在读取模块列表…" : "暂无已安装模块" }}</p>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { ElMessage, ElMessageBox } from "element-plus";
import { IconRefresh, IconTrash } from "@tabler/icons-vue";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { workbenchEnabled } from "@/lib/appMode";
import { setWorkbenchEnabled } from "@/lib/modeRoute";

type HostModule = { id: string; label: string; enabled: boolean };

const props = defineProps<{ visible: boolean }>();
const router = useRouter();
const headers = { "x-coda-workspace": "1" };
const lifetime = new AbortController();
const moduleList = ref<HostModule[]>([]);
const loading = ref(false);
const pendingModules = ref(new Set<string>());
let requestId = 0;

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
      ElMessage.error(axios.isAxiosError<{ message?: string }>(err)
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
    const confirmed = await ElMessageBox.confirm(`卸载“${item.label}”？模块数据和用户文件将保留。`, "卸载模块", {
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
      ElMessage.error(axios.isAxiosError<{ message?: string }>(err)
        ? err.response?.data?.message || "模块操作失败，请重试"
        : err instanceof Error ? err.message : "模块操作失败，请重试");
    }
  } finally {
    pendingModules.value.delete(item.id);
  }
}

const switchingWorkbench = ref(false);

// 关闭前确认：会离开 Work 回到 Coda。前台工作台另有离开确认（含运行中的任务）；后台工作台只保存、释放占用后关闭，不再逐项确认任务。
async function toggleWorkbench(enabled: boolean) {
  if (switchingWorkbench.value) return;
  if (!enabled) {
    const confirmed = await ElMessageBox.confirm(
      "关闭后 Work 首页、工作台、内置 Agent 与 DSH 都会隐藏，界面只保留 Coda，Coda 也不再操作工作台。工程文件与会话保留，可随时在这里重新开启。",
      "关闭工作台",
      { confirmButtonText: "关闭", cancelButtonText: "取消", type: "warning" },
    ).then(() => true, () => false);
    if (!confirmed) return;
  }
  switchingWorkbench.value = true;
  try {
    await setWorkbenchEnabled(enabled);
  } catch (err) {
    ElMessage.error(err instanceof Error ? err.message : "保存工作台开关失败，请重试");
  } finally {
    switchingWorkbench.value = false;
  }
}

function refreshModules() {
  if (props.visible) void loadModules();
}

watch(() => props.visible, visible => { if (visible) void loadModules(); }, { immediate: true });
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

    .settingRowControl .el-button {
      margin: 0;
    }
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

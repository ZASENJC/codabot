<template>
  <div class="modules" :aria-busy="loading">
    <div v-if="moduleList.length" class="moduleItems" role="list" aria-label="模块列表">
      <div v-for="item in moduleList" :key="item.id" class="moduleItem" role="listitem">
        <div class="moduleInfo">
          <div class="moduleTitleRow">
            <span class="moduleLabel">{{ item.label }}</span>
            <el-tag :type="item.enabled ? 'success' : 'info'" size="small" effect="plain">
              {{ item.enabled ? "已启用" : "已停用" }}
            </el-tag>
          </div>
          <span class="moduleId">{{ item.id }}</span>
        </div>
        <div class="moduleActions">
          <el-button
            v-if="item.enabled"
            size="small"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`打开 ${item.label}`"
            @click="openModule(item.id)">
            打开
          </el-button>
          <el-button
            v-if="item.enabled"
            size="small"
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`停用 ${item.label}`"
            @click="runModuleAction(item, 'disable')">
            停用
          </el-button>
          <el-button
            v-else
            size="small"
            type="primary"
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`启用 ${item.label}`"
            @click="runModuleAction(item, 'enable')">
            启用
          </el-button>
          <el-button
            size="small"
            type="danger"
            plain
            :loading="pendingModules.has(item.id)"
            :disabled="pendingModules.has(item.id)"
            :aria-label="`卸载 ${item.label}`"
            @click="runModuleAction(item, 'uninstall')">
            卸载
          </el-button>
        </div>
      </div>
    </div>
    <p v-else class="moduleHint" role="status">{{ loading ? "正在读取模块列表…" : "暂无已安装模块" }}</p>
    <div class="moduleFooter">
      <el-button :disabled="loading" @click="loadModules">刷新</el-button>
    </div>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { ElMessage, ElMessageBox } from "element-plus";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRouter } from "vue-router";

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
  gap: 16px;
  padding: 0 4px 8px;

  .moduleItems {
    display: flex;
    flex-direction: column;
    gap: 10px;

    .moduleItem {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      padding: 12px 14px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .moduleInfo {
        display: flex;
        flex-direction: column;
        gap: 4px;
        min-width: 0;

        .moduleTitleRow {
          display: flex;
          align-items: center;
          gap: 8px;
          min-width: 0;

          .moduleLabel {
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
            color: var(--uiTextPrimary);
            font-size: 14px;
            font-weight: 600;
          }
        }

        .moduleId {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          color: var(--uiTextSecondary);
          font-size: 12px;
        }
      }

      .moduleActions {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        flex-shrink: 0;
        gap: 8px;

        .el-button { margin: 0; }
      }

      @media (max-width: 700px) {
        flex-direction: column;
        align-items: stretch;
      }
    }
  }

  .moduleHint {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: 13px;
  }

  .moduleFooter { display: flex; justify-content: flex-end; }
}
</style>

<template>
  <div class="kernelsPanel" :aria-busy="loading">
    <div class="settingSubTitle kernelsHead">
      <span>本机内核</span>
      <actionButton size="small" compactTouch :loading="checking" :disabled="loading" @click="load('force')">检查更新</actionButton>
    </div>
    <inlineAlert v-if="error" :title="error" type="error" showIcon />

    <div class="settingRow">
      <div class="settingRowText">
        <span id="defaultKernelTitle" class="settingRowTitle">默认内核</span>
        <span class="settingRowDesc">打开工程和新建对话时使用</span>
      </div>
      <div class="settingRowControl">
        <selectBox
          class="defaultKernelSelect"
          :modelValue="kernelPrefs.default"
          aria-labelledby="defaultKernelTitle"
          @change="value => setDefaultKernel(value as HarnessKernelFamily | '')">
          <selectOption label="沿用当前内核" value="" />
          <selectOption v-for="item in shownFamilies" :key="item.id" :label="item.label" :value="item.id" />
        </selectBox>
      </div>
    </div>

    <div v-for="item in builtinKernels" :key="item.id" class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">{{ item.label }}</span>
        <span class="settingRowDesc">{{ item.desc }}{{ hiddenNote(item.id) }}</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch v-bind="shownSwitch(item.id, item.label)" @change="value => setKernelShown(item.id, value)" />
      </div>
    </div>

    <div v-for="item in kernels" :key="item.kernel" class="settingRow" :data-kernel="item.kernel">
      <div class="settingRowText">
        <span class="settingRowTitle">{{ item.label }}<span v-if="item.version" class="kernelVersion">{{ item.version }}</span></span>
        <span class="settingRowDesc" :class="{ kernelError: isFailed(item) }" aria-live="polite">{{ describe(item) }}{{ isRunning(item) || isFailed(item) ? "" : hiddenNote(item.kernel) }}</span>
        <progressBar
          v-if="isRunning(item)"
          class="kernelProgress"
          :percentage="percent(item.job)"
          :indeterminate="!item.job?.total"
          :showText="false"
          :strokeWidth="4" />
      </div>
      <div class="settingRowControl">
        <actionButton
          v-if="isRunning(item)"
          variant="secondary"
          size="medium"
          compactTouch
          :disabled="!item.job?.cancellable"
          @click="post('cancel', { kernel: item.kernel })">取消</actionButton>
        <actionButton
          v-else-if="mainAction(item)"
          :variant="item.path ? 'secondary' : 'brand'"
          size="medium"
          compactTouch
          @click="openInstall(item)">{{ mainAction(item) }}</actionButton>
        <dropdownMenu trigger="click" placement="bottom-end" @command="command => runCommand(item, command)">
          <actionButton size="medium" iconOnly compactTouch :aria-label="`${item.label} 更多操作`">
            <icon-dots :size="16" aria-hidden="true" />
          </actionButton>
          <template #dropdown>
            <dropdownItem command="restart" :disabled="isRunning(item) || !item.path">重启内核</dropdownItem>
            <dropdownItem command="log" :disabled="!item.job?.log.length">查看日志</dropdownItem>
            <template v-if="item.dsh">
              <dropdownItem
                v-if="item.dsh.active && item.dsh.existing"
                command="useExisting"
                divided
                :disabled="isRunning(item)">改用原有的 {{ item.dsh.existing.version }}</dropdownItem>
              <dropdownItem
                v-for="version in item.dsh.managed.filter(entry => entry !== item.dsh?.active)"
                :key="`use-${version}`"
                :command="`use:${version}`"
                :disabled="isRunning(item)">改用 Coda 安装的 {{ version }}</dropdownItem>
              <dropdownItem
                v-for="version in item.dsh.managed.filter(entry => entry !== item.dsh?.active)"
                :key="`remove-${version}`"
                :command="`remove:${version}`"
                danger
                :disabled="isRunning(item)">删除 Coda 安装的 {{ version }}</dropdownItem>
            </template>
          </template>
        </dropdownMenu>
        <toggleSwitch v-bind="shownSwitch(item.kernel, item.label)" @change="value => setKernelShown(item.kernel, value)" />
      </div>
    </div>

    <template v-if="dshReady && shownPlugins.length">
      <div class="settingSubTitle">DeepSeek Harness 插件</div>
      <div v-for="plugin in shownPlugins" :key="`${plugin.profile}/${plugin.name}`" class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">{{ plugin.name }}<span v-if="plugin.version" class="kernelVersion">{{ plugin.version }}</span></span>
          <span class="settingRowDesc">{{ describePlugin(plugin) }}</span>
        </div>
        <div class="settingRowControl">
          <template v-if="plugin.profile === codaProfile">
            <actionButton v-if="plugin.registry" variant="secondary" size="medium" compactTouch :disabled="dshBusy" @click="changePlugin(plugin, 'update')">更新</actionButton>
            <actionButton size="medium" iconOnly compactTouch :disabled="dshBusy" :aria-label="`移除 ${plugin.name}`" @click="changePlugin(plugin, 'remove')">
              <icon-trash :size="16" aria-hidden="true" />
            </actionButton>
          </template>
          <actionButton v-else variant="secondary" size="medium" compactTouch :disabled="dshBusy" @click="changePlugin(plugin, 'import')">导入</actionButton>
        </div>
      </div>
    </template>

    <modalDialog v-model="installVisible" :title="installTitle" width="460px">
      <div class="installBody">
        <template v-if="choices.length > 1">
          <segmentedRadio v-model="target" :options="choices" block />
        </template>
        <dl class="installFacts">
          <div v-for="fact in facts" :key="fact[0]"><dt>{{ fact[0] }}</dt><dd>{{ fact[1] }}</dd></div>
        </dl>
        <checkBox v-if="target === 'managed'" v-model="mirror">使用国内镜像下载</checkBox>
      </div>
      <template #footer>
        <actionButton variant="secondary" size="medium" compactTouch @click="installVisible = false">取消</actionButton>
        <actionButton variant="ink" size="medium" compactTouch @click="confirmInstall">{{ installing?.path && target !== "managed" ? "更新" : "安装" }}</actionButton>
      </template>
    </modalDialog>

    <modalDialog v-model="logVisible" :title="`${logItem?.label ?? ''} 日志`" width="640px">
      <pre class="kernelLog">{{ logItem?.job?.log.join("\n") }}</pre>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from "vue";
import { IconDots, IconTrash } from "@tabler/icons-vue";
import {
  harnessKernelsApi,
  type HarnessKernelFamily,
  type KernelInfo,
  type KernelInstallTarget,
  type KernelJob,
  type KernelPlugin,
  type KernelPluginRequest,
  type KernelSource,
} from "@coda/contracts/harnessKernels";
import actionButton from "@/components/ui/actionButton.vue";
import checkBox from "@/components/ui/checkBox.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import progressBar from "@/components/ui/progressBar.vue";
import segmentedRadio from "@/components/ui/segmentedRadio.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { kernelFamilies, kernelPrefs, setDefaultKernel, setKernelShown } from "@/lib/kernelPrefs";

// Harness 本机内核管理（设计 harnessKernelManagerDesign）：安装、更新都要主人点击确认，页面只传内核与动作。
const props = defineProps<{ visible?: boolean }>();

const codaProfile = "acp";
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const kernels = ref<KernelInfo[]>([]);
const plugins = ref<KernelPlugin[]>([]);
const loading = ref(false);
const checking = ref(false);
const error = ref("");
const lifetime = new AbortController();
// 晚到的旧响应不能盖掉新状态。
let loadSeq = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

// 不需要在本机安装的两个内核，只有显示开关。
const builtinKernels: readonly { id: HarnessKernelFamily; label: string; desc: string }[] = [
  { id: "coda", label: "Coda", desc: "Coda 自带" },
  { id: "claudeCode", label: "Claude Code", desc: "在远程主机上使用" },
];
const isShown = (id: HarnessKernelFamily) => !kernelPrefs.value.hidden.includes(id);
const shownFamilies = computed(() => kernelFamilies.filter(item => isShown(item.id)));
const hiddenNote = (id: HarnessKernelFamily) => (isShown(id) ? "" : "，已在切换条隐藏");

function shownSwitch(id: HarnessKernelFamily, label: string) {
  const shown = isShown(id);
  const last = shown && shownFamilies.value.length === 1;
  return {
    modelValue: shown,
    disabled: last,
    title: last ? "至少保留一个内核" : "在 Harness 切换条显示",
    "aria-label": `在切换条显示 ${label}`,
  };
}

const isRunning = (item: KernelInfo) => item.job?.phase === "running";
const isFailed = (item: KernelInfo) => item.job?.phase === "failed";
const dsh = computed(() => kernels.value.find(item => item.kernel === "dsh"));
const dshReady = computed(() => Boolean(dsh.value?.available));
const dshBusy = computed(() => Boolean(dsh.value && isRunning(dsh.value)));
// 其他 profile 里 Coda 还没有的插件才列为可导入；纯依赖不是插件，不列。
const shownPlugins = computed(() =>
  plugins.value.filter(item => item.kind !== "dependency" && (item.profile === codaProfile || !item.inCoda)),
);

async function request<T>(path: string, body?: unknown): Promise<T> {
  const response = await fetch(`${harnessKernelsApi}${path}`, {
    method: body === undefined ? "GET" : "POST",
    headers: body === undefined ? headers : { ...headers, "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: lifetime.signal,
  });
  const result = await response.json().catch(() => null) as { data?: T; message?: unknown } | null;
  if (!response.ok || !result?.data) {
    if (response.status === 404 && path === "") throw new Error("请先在「设置 → 模块」启用 Harness");
    throw new Error(typeof result?.message === "string" && result.message ? result.message : `请求失败（${response.status}）`);
  }
  return result.data;
}

async function load(check?: "1" | "force") {
  const seq = ++loadSeq;
  if (check) checking.value = true;
  try {
    const next = (await request<{ kernels: KernelInfo[] }>(check ? `?check=${check}` : "")).kernels;
    if (seq !== loadSeq) {
      // 检查更新的结果已存在后端，重新取一次状态即可。
      if (check) {
        await load();
        await loadPlugins();
      }
      return;
    }
    const wasRunning = kernels.value.filter(isRunning).map(item => item.kernel);
    kernels.value = next;
    error.value = "";
    const settled = kernels.value.some(item => wasRunning.includes(item.kernel) && !isRunning(item));
    if (check || settled) await loadPlugins();
  } catch (cause) {
    if (!lifetime.signal.aborted && seq === loadSeq) error.value = (cause as Error).message;
  } finally {
    if (check) checking.value = false;
  }
  schedule();
}

async function loadPlugins() {
  plugins.value = dshReady.value ? (await request<{ plugins: KernelPlugin[] }>("/plugins")).plugins : [];
}

// 只在有任务时轮询。
function schedule() {
  clearTimeout(timer);
  if (props.visible !== false && !lifetime.signal.aborted && kernels.value.some(isRunning)) {
    timer = setTimeout(() => void load(), 1000);
  }
}

async function post(path: string, body: unknown): Promise<boolean> {
  try {
    await request(`/${path}`, body);
    await load();
    return true;
  } catch (cause) {
    if (!lifetime.signal.aborted) toast.error((cause as Error).message);
    return false;
  }
}

function sourceLabel(source: KernelSource | null): string {
  switch (source?.kind) {
    case "official": return "官方安装";
    case "npm": return "npm 安装";
    case "brew": return "Homebrew 安装";
    case "managed": return "Coda 安装";
    default: return "安装方式未知";
  }
}

const formatMb = (bytes: number) => `${(bytes / 1024 / 1024).toFixed(0)} MB`;
const percent = (job: KernelJob | null) => (job?.total ? (job.received / job.total) * 100 : 0);

function describe(item: KernelInfo): string {
  const job = item.job;
  if (job?.phase === "running") {
    return job.total ? `${job.step}（${formatMb(job.received)} / ${formatMb(job.total)}）` : `${job.step}…`;
  }
  if (job?.phase === "failed") return job.error ?? "操作失败";
  if (job?.phase === "completed" && job.note) return job.note;
  if (!item.path) return "未安装";
  const source = sourceLabel(item.source);
  if (item.errorCode === "DSH_VERSION_UNSUPPORTED") return `${source}，Coda 暂不支持这个版本`;
  if (item.error) return item.error;
  if (!item.updateAvailable) return source;
  return item.source?.kind === "unknown"
    ? `${source}，有新版 ${item.latest}，请用原来的方式更新`
    : `${source}，可更新到 ${item.latest}`;
}

function mainAction(item: KernelInfo): string {
  if (!item.path) return "安装";
  // dsh 总能改用 Coda 新装的一份，来源不明也可以处理。
  if (item.updateAvailable && (item.kernel === "dsh" || item.source?.kind !== "unknown")) return "更新";
  return "";
}

const installVisible = ref(false);
const installing = ref<KernelInfo>();
const target = ref<KernelInstallTarget>("official");
const mirror = ref(false);

const choices = computed(() => {
  const item = installing.value;
  if (!item) return [];
  if (item.kernel !== "dsh") return [{ value: item.path ? "update" : "official", label: "" }] as { value: KernelInstallTarget; label: string }[];
  const list: { value: KernelInstallTarget; label: string }[] = [{ value: "managed", label: "Coda 新装一份" }];
  const existing = item.dsh?.existing;
  if (existing?.source.kind === "npm" && existing.version !== item.latest) list.push({ value: "existing", label: "更新原有的" });
  return list;
});
const installTitle = computed(() => (installing.value?.path ? `更新 ${installing.value.label}` : `安装 ${installing.value?.label ?? ""}`));

const facts = computed<[string, string][]>(() => {
  const item = installing.value;
  if (!item) return [];
  const version = item.latest ?? "最新版";
  switch (target.value) {
    case "managed":
      return [
        ["版本", version],
        ["来源", "npm 上的官方包，以及 Node.js 官方程序"],
        ["位置", "Coda 的数据目录，不改动你原有的 dsh"],
        ["占用", "约 1.1 GB"],
      ];
    case "existing":
      return [["版本", `${item.dsh?.existing?.version ?? "未知"} → ${version}`], ["方式", "npm，替换原来的程序"], ["位置", item.dsh?.existing?.path ?? ""]];
    case "update":
      return [["版本", `${item.version ?? "未知"} → ${version}`], ["方式", `按原来的方式（${sourceLabel(item.source)}）`], ["位置", item.path ?? ""]];
    default:
      return [
        ["版本", version],
        ["来源", item.kernel === "codex" ? "OpenAI 官方安装程序" : "Google 官方安装程序"],
        ["位置", "当前用户目录，不需要管理员权限"],
        ["注意", item.configuredPath ? "原来指定的路径已失效，会改回自动查找" : "官方安装程序会把命令加入 PATH"],
      ];
  }
});

function openInstall(item: KernelInfo) {
  installing.value = item;
  target.value = choices.value[0]?.value ?? "official";
  installVisible.value = true;
}

async function confirmInstall() {
  const item = installing.value;
  if (!item) return;
  installVisible.value = false;
  await post("install", { kernel: item.kernel, target: target.value, mirror: target.value === "managed" && mirror.value });
}

const logVisible = ref(false);
const logKernel = ref("");
const logItem = computed(() => kernels.value.find(item => item.kernel === logKernel.value));

async function runCommand(item: KernelInfo, command: string) {
  const [action, version] = command.split(":");
  if (action === "log") {
    logKernel.value = item.kernel;
    logVisible.value = true;
  } else if (action === "restart") {
    if (await post("restart", { kernel: item.kernel })) toast.success("已重启，下次对话生效");
  } else if (action === "useExisting") {
    await post("select", {});
  } else if (action === "use") {
    await post("select", { version });
  } else if (action === "remove" && await confirmed(`删除 Coda 安装的 DeepSeek Harness ${version}？历史会话不受影响。`, "删除版本", "删除")) {
    await post("remove", { version });
  }
}

async function confirmed(message: string, title: string, confirmButtonText: string): Promise<boolean> {
  return confirmDialog.confirm(message, title, { confirmButtonText, cancelButtonText: "取消" }).then(() => true, () => false);
}

function describePlugin(plugin: KernelPlugin): string {
  const from = plugin.profile === codaProfile ? "已在 Coda 中" : `来自 ${plugin.profile}`;
  const effect = plugin.kind === "webOnly" ? "主要用于网页界面，在 Coda 里可能没有效果" : plugin.description;
  return [from, effect].filter(Boolean).join("，");
}

async function changePlugin(plugin: KernelPlugin, action: KernelPluginRequest["action"]) {
  const profile = action === "import" ? plugin.profile : undefined;
  const text = {
    import: [`插件的代码会在你的电脑上运行。确认导入 ${plugin.name}？来源：${plugin.origin}`, "导入插件", "导入"],
    update: [`把 ${plugin.name} 更新到最新版？`, "更新插件", "更新"],
    remove: [`从 Coda 中移除 ${plugin.name}？其他地方装的不受影响。`, "移除插件", "移除"],
  }[action] as [string, string, string];
  if (!await confirmed(...text)) return;
  await post("plugins", { action, name: plugin.name, profile } satisfies KernelPluginRequest);
}

// 插件的安装脚本被拦下时单独问一次；只放行这次报告的包。
const askedJobs = new Set<string>();
watch(() => dsh.value?.job, async (job, before) => {
  if (job?.code !== "PLUGIN_BUILD_BLOCKED" || before?.phase !== "running" || !job.plugin || !job.blockedBuilds.length) return;
  const key = `${job.plugin}:${job.blockedBuilds.join(",")}`;
  if (askedJobs.has(key)) return;
  askedJobs.add(key);
  const name = job.plugin;
  const allowBuilds = [...job.blockedBuilds];
  const action = job.action === "pluginUpdate" ? "update" : "import";
  const allowed = await confirmed(`${name} 安装时要运行这些包的脚本：${allowBuilds.join("、")}。脚本会在你的电脑上执行，允许后这些包以后更新也不再询问。只在信任来源时允许。`, "允许安装脚本", "允许并安装");
  askedJobs.delete(key);
  if (allowed) await post("plugins", { action, name, allowBuilds } satisfies KernelPluginRequest);
});

watch(() => props.visible, async visible => {
  clearTimeout(timer);
  if (visible === false) return;
  loading.value = !kernels.value.length;
  await load();
  loading.value = false;
  if (!error.value) await load("1");
}, { immediate: true });
onUnmounted(() => {
  clearTimeout(timer);
  lifetime.abort();
});
</script>

<style scoped lang="scss">
.kernelsPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .kernelsHead {
    justify-content: space-between;
  }

  .defaultKernelSelect {
    width: 180px;
    max-width: 100%;
  }

  .kernelVersion {
    margin-left: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-variant-numeric: tabular-nums;
  }

  .kernelError {
    color: var(--uiDangerText);
  }

  .kernelProgress {
    max-width: 320px;
    margin-top: var(--uiSpace4);
  }
}

.installBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.installFacts {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin: 0;

  > div {
    display: flex;
    gap: var(--uiSpace12);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  dt {
    flex: 0 0 48px;
    color: var(--uiTextSecondary);
  }

  dd {
    min-width: 0;
    margin: 0;
    color: var(--uiTextPrimary);
    overflow-wrap: anywhere;
  }
}

.kernelLog {
  max-height: 50vh;
  margin: 0;
  overflow: auto;
  font-family: var(--uiFontMono);
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>

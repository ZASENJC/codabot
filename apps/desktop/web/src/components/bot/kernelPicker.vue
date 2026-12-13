<template>
  <popoverPanel v-model:visible="open" trigger="click" placement="top-end" width="min(314px, calc(100vw - 24px))" :disabled="locked" panelLabel="对话内核" @afterEnter="focusCurrent">
    <template #reference>
      <actionButton
        class="kernelButton"
        :class="{ selected: model !== 'codacli' }"
        size="small"
        :disabled="locked"
        :loading="saving"
        :title="triggerLabel"
        :aria-label="'切换对话内核，当前为' + triggerLabel"
        @keydown.down.prevent="open = true"
        @keydown.up.prevent="open = true">
        <component :is="icons[model]" v-if="!saving" :size="16" aria-hidden="true" />
        <span>{{ model === "codexCoda" ? "Codex · Coda" : kernelLabels[model] }}</span>
        <icon-chevron-down class="caret" :size="12" aria-hidden="true" />
      </actionButton>
    </template>
    <div ref="panel" class="kernelMenu" @keydown="navigate">
      <div class="heading">
        <actionButton v-if="page !== 'kernels'" iconOnly aria-label="返回内核列表" @click="show('kernels')">
          <icon-chevron-left :size="17" aria-hidden="true" />
        </actionButton>
        <span>{{ heading }}</span>
      </div>
      <div v-if="page === 'kernels'" role="group" aria-label="可用内核">
        <button
          v-for="id in kernelIds"
          :key="id"
          type="button"
          class="kernelRow"
          :aria-pressed="id === model"
          :disabled="locked || unavailable(id)"
          @click="choose(id)">
          <span class="mark"><component :is="icons[id]" :size="19" aria-hidden="true" /></span>
          <span class="choiceText">
            <strong>{{ kernelLabels[id] }}</strong>
            <span>{{ describe(id) }}</span>
          </span>
          <icon-check v-if="id === model" :size="17" class="check" aria-hidden="true" />
        </button>
        <div class="settings">
          <button v-if="native" type="button" class="kernelRow" :disabled="locked" @click="show('models')">
            <icon-cpu :size="16" aria-hidden="true" />
            <span>原生模型</span>
            <span class="summary">{{ modelName }}</span>
            <icon-chevron-right :size="15" aria-hidden="true" />
          </button>
          <button v-if="native && efforts.length" type="button" class="kernelRow" :disabled="locked" @click="show('efforts')">
            <icon-adjustments-horizontal :size="16" aria-hidden="true" />
            <span>推理强度</span>
            <span class="summary">{{ effortName }}</span>
            <icon-chevron-right :size="15" aria-hidden="true" />
          </button>
          <button type="button" class="kernelRow" :disabled="locked" @click="show('privacy')">
            <icon-shield-lock :size="16" aria-hidden="true" />
            <span>外部内核授权</span>
            <span class="summary" role="status">{{ accessLabel }}</span>
            <icon-chevron-right :size="15" aria-hidden="true" />
          </button>
        </div>
      </div>
      <div v-else-if="page === 'privacy'" role="group" aria-label="此角色的分享授权">
        <p v-if="loading" class="note" role="status">正在核对此角色的授权…</p>
        <button v-else-if="failed" type="button" class="kernelRow" @click="refreshAccess">
          <icon-refresh :size="16" aria-hidden="true" />重新读取授权
        </button>
        <button
          v-for="item in access"
          :key="item.kernel"
          type="button"
          class="kernelRow"
          :disabled="locked || !remembered(item)"
          @click="forget(item)">
          <span class="mark"><component :is="icons[item.kernel]" :size="19" aria-hidden="true" /></span>
          <span class="choiceText">
            <strong>{{ kernelLabels[item.kernel] }}</strong>
            <span>{{ accessDetail(item) }}</span>
          </span>
          <span v-if="remembered(item)" class="forget">撤回</span>
        </button>
      </div>
      <div v-else class="options" role="group" :aria-label="heading">
        <button v-for="option in options" :key="option.key" type="button" class="kernelRow" :aria-pressed="activeKey === option.key" :disabled="locked" @click="selectOption(option.key)">
          <span class="choiceText">{{ option.name }}</span>
          <icon-photo v-if="option.image" class="mediaIcon" :size="15" role="img" aria-label="支持图片" />
          <icon-wave-sine v-if="option.audio" class="mediaIcon" :size="16" role="img" aria-label="支持音频" />
          <icon-check v-if="activeKey === option.key" class="check" :size="17" aria-hidden="true" />
        </button>
      </div>
      <p class="note">{{ note }}</p>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import {
  IconAdjustmentsHorizontal, IconCheck, IconChevronDown, IconChevronLeft, IconChevronRight,
  IconCpu, IconLayersLinked, IconPhoto, IconPlanet, IconRefresh, IconShieldLock, IconSparkles, IconTerminal2, IconWaveSine,
} from "@tabler/icons-vue";
import type { BotKernel } from "@coda/contracts/agent/types";
import type { ClientKernelChoice } from "@coda/contracts/clientPolicy";
import actionButton from "@/components/ui/actionButton.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import { saveSettings } from "@/stores/settings";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { errorMessage } from "./botState";
import { kernelLabels, readKernelAccess, type KernelAccess, type NativeSelection } from "./kernelMenu";

const icons = { codacli: IconSparkles, codex: IconTerminal2, codexCoda: IconLayersLinked, agy: IconPlanet };
const descriptions = {
  codacli: "内置 codacli · 使用所选模型",
  codex: "通过本机 Codex 账号运行",
  codexCoda: "用 Codex 调用输入栏所选模型",
  agy: "通过本机 agy 官方账号运行",
};
const kernelIds = Object.keys(kernelLabels) as BotKernel[];
const props = defineProps<{ file: string; model: BotKernel; disabled: boolean }>();
const saving = defineModel<boolean>("saving", { required: true });
const selection = defineModel<NativeSelection>("selection", { required: true });
const locked = computed(() => props.disabled || saving.value);
const open = ref(false);
const panel = ref<HTMLDivElement>();
type Page = "kernels" | "models" | "efforts" | "privacy";
const page = ref<Page>("kernels");
const access = ref<KernelAccess[]>([]);
const loading = ref(false);
const failed = ref(false);
let request: AbortController | undefined;
let disposed = false;

function unavailable(id: BotKernel) {
  return id !== "codacli" && !access.value.some(item => item.kernel === id && item.detected);
}
function describe(id: BotKernel) {
  if (!unavailable(id)) return descriptions[id];
  if (loading.value) return "正在检测本机程序…";
  if (failed.value) return "检测失败，请在下方授权菜单重试";
  return id === "agy" ? "未检测到 agy CLI" : "未检测到 Codex CLI";
}
function remembered(item: KernelAccess) {
  return item.remembered || item.devices > 0;
}
function accessDetail(item: KernelAccess) {
  const places = [];
  if (item.remembered) places.push("本机");
  if (item.devices) places.push(item.devices + " 台接力设备");
  return places.join(" · ") || "未记住授权";
}
const accessLabel = computed(() => {
  if (loading.value) return "读取中…";
  if (failed.value) return "未能读取";
  const count = access.value.filter(remembered).length;
  return count ? "已记住 " + count + " 项" : "未记住";
});
async function refreshAccess() {
  request?.abort();
  const current = new AbortController();
  request = current;
  const file = props.file;
  loading.value = true;
  failed.value = false;
  access.value = [];
  try {
    const result = await readKernelAccess(file, undefined, AbortSignal.any([current.signal, AbortSignal.timeout(10000)]));
    if (!current.signal.aborted && props.file === file) access.value = result;
  } catch {
    if (!current.signal.aborted) failed.value = true;
  } finally {
    if (request === current) loading.value = false;
  }
}
async function forget(item: KernelAccess) {
  if (!remembered(item) || locked.value) return;
  const file = props.file;
  open.value = false;
  const title = "撤回此角色的 " + kernelLabels[item.kernel] + " 授权？";
  const confirmed = await confirmDialog.confirm(
    "将撤回此角色已记住的分享决定，涉及" + accessDetail(item) + "，下次发送时会重新确认。保留聊天记录、CLI 历史和设备绑定。",
    title, { confirmButtonText: "撤回授权", cancelButtonText: "取消", type: "warning" },
  ).then(() => true, () => false);
  if (!confirmed || disposed || props.file !== file || locked.value) return;
  saving.value = true;
  try {
    await readKernelAccess(file, item);
    if (!disposed && props.file === file) toast.success("已撤回分享授权，下次发送时重新确认");
  } catch (error) {
    if (!disposed && props.file === file) toast.error(error instanceof Error ? error.message : "无法撤回授权，请重新打开内核菜单");
  } finally {
    saving.value = false;
  }
}
onBeforeUnmount(() => {
  disposed = true;
  request?.abort();
});
const native = computed(() => props.model === "codex" || props.model === "agy");
const models = computed<ClientKernelChoice[]>(() => [
  { key: "", name: "沿用内核当前模型" },
  { key: "ask", name: "发送前选择" },
  ...(selection.value.catalog?.models ?? []),
]);
const efforts = computed(() => selection.value.model && selection.value.model === selection.value.catalog?.model
  ? selection.value.catalog?.efforts ?? [] : []);
const modelName = computed(() => models.value.find(item => item.key === (selection.value.model ?? ""))?.name ?? "沿用内核当前模型");
const effortName = computed(() => efforts.value.find(item => item.key === selection.value.effort)?.name ?? "默认");
const options = computed(() => page.value === "models" ? models.value : efforts.value);
const activeKey = computed(() => (page.value === "models" ? selection.value.model : selection.value.effort) ?? "");
const heading = computed(() => ({ kernels: "对话内核", models: "原生模型", efforts: "推理强度", privacy: "外部内核授权" })[page.value]);
const triggerLabel = computed(() => kernelLabels[props.model] + (native.value ? " · " + modelName.value : ""));
const note = computed(() => {
  if (page.value === "privacy") return "授权允许向所选服务分享必要的单聊、记忆、附件和工具结果。这里可以撤回已记住的决定。";
  if (page.value === "models") return "图标标出图片和音频支持。「发送前选择」会从本机内核读取最新列表。";
  if (page.value === "efforts") return "按当前模型提供的档位选择。更换模型后会更新列表。";
  return "这个角色会记住选择。切换保留聊天记录，发送时再交接必要内容。";
});

function focusCurrent() {
  const buttons = panel.value?.querySelectorAll<HTMLButtonElement>(".kernelRow:not(:disabled)");
  if (buttons?.length) (Array.from(buttons).find(el => el.getAttribute("aria-pressed") === "true") ?? buttons[0])?.focus();
}
function show(next: Page) {
  page.value = next;
  void nextTick(focusCurrent);
}
function navigate(event: KeyboardEvent) {
  if (event.altKey || event.metaKey || event.ctrlKey) return;
  if (event.key === "ArrowLeft" && page.value !== "kernels") {
    event.preventDefault();
    show("kernels");
    return;
  }
  const list = Array.from(panel.value?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? []);
  const index = list.indexOf(event.target as HTMLButtonElement);
  if (index < 0) return;
  const target = ({ ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: list.length - 1 } as Record<string, number>)[event.key];
  if (target === undefined) return;
  event.preventDefault();
  list[(target + list.length) % list.length]?.focus();
}
watch([() => props.file, () => props.model, locked], () => { open.value = false; });
watch(open, visible => {
  if (visible) void refreshAccess();
  else {
    request?.abort();
    page.value = "kernels";
  }
});

function selectOption(key: string) {
  if (locked.value || !native.value) return;
  if (page.value === "models") {
    const catalog = selection.value.catalog;
    selection.value = { catalog, model: key || undefined, effort: key === catalog?.model ? catalog.effort ?? undefined : undefined };
  } else {
    selection.value = { ...selection.value, effort: key };
  }
  show("kernels");
}

async function choose(id: BotKernel) {
  open.value = false;
  if (locked.value || props.model === id || unavailable(id)) return;
  const file = props.file;
  saving.value = true;
  try {
    await saveSettings(current => {
      const next = { ...(current.botLocalKernels as Record<string, string> | undefined) };
      if (id === "codacli") delete next[file];
      else next[file] = id;
      return { botLocalKernels: next };
    });
  } catch (error) {
    toast.error(errorMessage(error, "无法保存内核选择，请稍后再试"));
  } finally {
    saving.value = false;
  }
}
</script>

<style scoped lang="scss">
.kernelButton {
  gap: var(--uiSpace4);
  padding: 0 var(--uiSpace8);
  font-size: var(--uiFontBodySm);
  white-space: nowrap;
  &.selected { color: var(--uiAccent); background: var(--uiFillStrong); }
  .caret { opacity: .75; }
  @container botComposer (max-width: 620px) {
    width: 32px;
    padding: 0;
    span, .caret { display: none; }
  }
  @media (max-width: 760px) {
    width: 36px;
    padding: 0;
    span, .caret { display: none; }
  }
}
.kernelMenu {
  display: flex;
  flex-direction: column;
  max-height: min(512px, calc(100dvh - 32px));
  overflow-y: auto;
  overscroll-behavior: contain;
  .heading {
    display: flex;
    align-items: center;
    gap: var(--uiSpace4);
    min-height: 28px;
    padding: 0 var(--uiSpace12) var(--uiSpace4);
    font-size: var(--uiFontLabel);
    color: var(--uiTextSecondary);
    font-weight: 550;
    &:has(button) { padding-left: 0; }
  }
  .kernelRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace10);
    padding: var(--uiSpace8) var(--uiSpace12);
    min-height: var(--uiControlMd);
    width: 100%;
    margin: 0;
    border: none;
    background: transparent;
    border-radius: var(--uiRadiusControl);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontControl);
    line-height: var(--uiLineControl);
    text-align: left;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
    & + .kernelRow { margin-top: var(--uiSpace2); }
    &[aria-pressed="true"] { background: var(--uiFillSubtle); }
    &:hover:not(:disabled) { background: var(--uiFillDefault); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    &:active:not(:disabled) { background: var(--uiFillStrong); }
    &:disabled { opacity: .5; cursor: default; }
    > svg { flex: none; }
    .mark {
      display: grid;
      place-items: center;
      width: 30px;
      height: 30px;
      flex: none;
      border-radius: var(--uiRadiusFull);
      color: var(--uiTextSecondary);
      background: var(--uiFillDefault);
    }
    &[aria-pressed="true"] .mark { color: var(--uiAccent); background: var(--uiFillStrong); }
    .mediaIcon { color: var(--uiTextSecondary); }
    .check { color: var(--uiAccent); }
    .forget { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
    .choiceText {
      min-width: 0;
      flex: 1;
      display: grid;
      gap: var(--uiSpace2);
      overflow-wrap: anywhere;
      strong { font-weight: 550; }
      span { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); line-height: var(--uiLineLabel); }
    }
    .summary {
      overflow: hidden;
      min-width: 0;
      flex: 1;
      text-overflow: ellipsis;
      white-space: nowrap;
      color: var(--uiTextSecondary);
      text-align: right;
      font-size: var(--uiFontBodySm);
    }
  }
  .settings {
    margin-top: var(--uiSpace8);
    padding-top: var(--uiSpace8);
    border-top: 1px solid var(--uiBorderSubtle);
  }
  .options { overflow-y: auto; overscroll-behavior: contain; }
  .note {
    margin: var(--uiSpace8) var(--uiSpace12) var(--uiSpace4);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}
</style>

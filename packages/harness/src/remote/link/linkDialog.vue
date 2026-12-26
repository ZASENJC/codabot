<template>
  <modalDialog
    :modelValue="Boolean(binding)"
    :title="active ? '远程联调设置' : '开启远程联调'"
    width="560px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) close(); }">
    <div v-if="binding" class="linkForm">
      <div class="linkScroll">
        <linkFlow :hostAlias="binding.hostAlias" :remotePath="binding.binding.remotePath" :localPath="binding.binding.localDirectory" :session="sessionChoice !== 'none'" :live="active" />

        <div class="block" role="group" aria-label="可以联调的终端">
          <span class="blockTitle" title="其他终端和进程不能使用联调">终端</span>
          <div v-if="terminalOptions.length" class="chipRow">
            <label v-for="item in terminalOptions" :key="item.key" class="choice" :title="item.hint">
              <input type="checkbox" :checked="picked.includes(item.key)" @change="pick(item.key, ($event.target as HTMLInputElement).checked)" />
              <launchIcon :launch="item.adapter" :size="15" />
              <span class="choiceText">{{ item.label }}</span>
              <icon-check class="choiceCheck" :size="13" aria-hidden="true" />
            </label>
          </div>
          <p v-else class="emptyLine"><icon-terminal-2 :size="15" aria-hidden="true" />先在这台主机上打开一个终端</p>
        </div>

        <div class="block" role="radiogroup" aria-label="联调会话">
          <span class="blockTitle" title="远端的提问投到这个会话，回答原样回传">提问发到</span>
          <div class="chipRow">
            <label v-for="item in sessionOptions" :key="item.value" class="choice" :title="item.hint">
              <input v-model="sessionChoice" type="radio" name="linkSession" :value="item.value" />
              <component :is="item.value === 'none' ? IconMessageOff : IconMessage" :size="15" aria-hidden="true" />
              <span class="choiceText">{{ item.label }}</span>
              <icon-check class="choiceCheck" :size="13" aria-hidden="true" />
            </label>
          </div>
        </div>

        <div class="block" role="radiogroup" aria-label="本机命令">
          <span class="blockTitle">本机命令</span>
          <div class="modeTrack">
            <label v-for="item in modeOptions" :key="item.value" class="modeTile" :data-mode="item.value" :class="{ disabled: item.disabled }" :title="item.hint">
              <input v-model="commandMode" type="radio" name="linkCommandMode" :value="item.value" :disabled="item.disabled" />
              <component :is="item.icon" :size="20" aria-hidden="true" />
              <span class="modeName">{{ item.label }}</span>
              <span class="modeNote">{{ item.note }}</span>
            </label>
          </div>
          <template v-if="commandMode === 'full'">
            <div class="chipRow" role="radiogroup" aria-label="完全访问的时长">
              <icon-clock class="rowIcon" :size="15" aria-hidden="true" />
              <label v-for="item in durationOptions" :key="item.value" class="choice" :title="item.value === 'end' ? undefined : '到期改为智能允许；没设判断模型时改为逐条确认'">
                <input v-model="fullDuration" type="radio" name="linkFullDuration" :value="item.value" />
                <span class="choiceText">{{ item.label }}</span>
                <icon-check class="choiceCheck" :size="13" aria-hidden="true" />
              </label>
            </div>
          </template>
        </div>

        <div class="block">
          <button type="button" class="moreButton" :aria-expanded="moreOpen" @click="toggleMore">
            <icon-chevron-right class="moreArrow" :size="14" aria-hidden="true" />更多
            <span v-if="!moreOpen && takeover" class="moreMark" title="可持续接管终端"><icon-hand-grab :size="13" aria-hidden="true" /></span>
            <span v-if="!moreOpen && excludes.length" class="moreMark" title="追加的读取排除"><icon-eye-off :size="13" aria-hidden="true" />{{ excludes.length }}</span>
          </button>
          <div v-if="moreOpen" ref="moreBody" class="moreBody">
            <checkBox v-model="takeover" class="checkRow" title="第一次接管仍会请你确认，之后直到联调结束都不再逐次确认">
              <span class="iconLabel"><icon-hand-grab :size="15" aria-hidden="true" />主会话可持续接管选中的终端</span>
            </checkBox>
            <label class="excludeField">
              <span class="iconLabel"><icon-eye-off :size="15" aria-hidden="true" />不让远端读取</span>
              <span class="fixedRow" title="始终排除，不能放开"><icon-lock :size="12" aria-hidden="true" /><code v-for="item in fixedExcludes" :key="item">{{ item }}</code></span>
              <textarea v-model="excludeText" class="fieldArea" rows="2" spellcheck="false" placeholder="secrets/&#10;*.sqlite" title="每行一条，.gitignore 语法" aria-label="追加读取排除，每行一条，.gitignore 语法" />
            </label>
          </div>
          <p v-if="excludeProblem" class="notice" role="alert">{{ excludeProblem }}</p>
        </div>

      </div>

      <!-- 风险确认与错误固定在滚动区之外：没勾选时按钮不可用，得一眼看到 -->
      <div v-if="!active || (commandMode === 'full' && !wasFull)" class="riskBox">
        <icon-alert-triangle class="riskIcon" :size="18" aria-hidden="true" />
        <div class="riskList">
          <checkBox v-if="!active" v-model="riskAccepted" class="checkRow">批准的命令以我的身份运行、可访问整台电脑；远端写的代码会在本机执行</checkBox>
          <checkBox v-if="commandMode === 'full' && !wasFull" v-model="fullRiskAccepted" class="checkRow" title="硬性禁止的命令仍会拒绝；输出含疑似密钥时仍会问你">时长内远端可以不经我确认，以我的身份在本机执行任何命令</checkBox>
        </div>
      </div>

      <p v-if="error" class="notice" role="alert">{{ error }}</p>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="close">取消</actionButton>
      <actionButton variant="ink" size="small" :loading="saving" :disabled="!canSave" @click="save">{{ active ? "保存" : "开启联调" }}</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, h, nextTick, ref, watch } from "vue";
import { IconAlertTriangle, IconCheck, IconChevronRight, IconClock, IconEyeOff, IconHandGrab, IconLock, IconMessage, IconMessageOff, IconTerminal2 } from "@tabler/icons-vue";
import type { HarnessLinkCommandMode, HarnessLinkSettings } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import launchIcon from "../launchIcon.vue";
import { errorCode, errorMessage } from "../remoteApi";
import { useRemoteSession } from "../remoteSession";
import { pathWithin } from "../sync/syncFormat";
import { useSyncStore } from "../sync/syncStore";
import { enableLink, linkConfig, updateLink } from "./linkApi";
import linkFlow from "./linkFlow.vue";
import { commandModeIcons, rememberMode, rememberedMode } from "./linkMode";
import { linkTerminalKey, useLinkStore } from "./linkStore";

// 开启远程联调与联调设置（设计 harnessRemoteLinkDesign §3、§16）：开启联调的终端、联调会话、本机命令授权模式、持续接管、追加排除与风险确认。
// 用图示与图标表达选项，完整说明放悬停提示；两条风险确认始终写全。
const { toast, confirmDialog, components: { modalDialog, actionButton, checkBox } } = useHost();
const store = useLinkStore();
const syncStore = useSyncStore();
const session = useRemoteSession();

const binding = computed(() => (store.dialogId.value ? syncStore.bindings.value[store.dialogId.value] : undefined));
const link = computed(() => (store.dialogId.value ? store.links.value[store.dialogId.value] : undefined));
const active = computed(() => Boolean(link.value?.active));

type SessionChoice = "keep" | "current" | "none";
const sessionChoice = ref<SessionChoice>("current");
const takeover = ref(false);
const picked = ref<string[]>([]);
const excludeText = ref("");
const riskAccepted = ref(false);
const moreOpen = ref(false);
const moreBody = ref<HTMLElement>();
const fixedExcludes = [".env", "私钥", "证书", ".git/", ".coda/"];
const terminalOptions = computed(() => session.terminals.value
  .filter(item => item.hostId === binding.value?.binding.hostId && item.status !== "ended")
  .map(item => ({ key: linkTerminalKey(item), id: item.terminalId, label: item.title || "终端", adapter: item.agent.adapter, hint: item.workDir ?? item.cwd ?? "" })));
// 已关闭的终端不再算选中
const pickedLive = computed(() => picked.value.filter(key => terminalOptions.value.some(item => item.key === key)));

function pick(key: string, value: boolean) {
  picked.value = value ? [...picked.value, key] : picked.value.filter(item => item !== key);
}

// 展开的内容可能落在滚动区下方，滚进来
function toggleMore() {
  moreOpen.value = !moreOpen.value;
  if (moreOpen.value) void nextTick(() => moreBody.value?.scrollIntoView({ block: "nearest" }));
}

type FullDuration = "60" | "240" | "end";
const commandMode = ref<HarnessLinkCommandMode>("ask");
const fullDuration = ref<FullDuration>("240");
const fullRiskAccepted = ref(false);
// 判断模型是否已在「设置 → 模块 → Harness」里选好：没选时智能允许不可选。读不到时按没选处理。
const modelReady = ref(false);
const saving = ref(false);
const error = ref("");
// 打开弹窗时的当前会话：联调会话须在绑定的本机目录（或其所在工程）里
const current = ref<{ directory: string; file?: string; title: string } | null>(null);

const currentUsable = computed(() => {
  const session = current.value;
  const local = binding.value?.binding.localDirectory;
  return Boolean(session?.file && local && (pathWithin(session.directory, local) || pathWithin(local, session.directory)));
});
const existing = computed(() => link.value?.settings.sessionFile ? link.value.settings : undefined);
// 弹窗打开时联调已经在完全访问：保存其他设置不必再勾一次风险确认。
const wasFull = computed(() => active.value && link.value?.settings.commandMode === "full");
const modeOptions = computed(() => [
  { value: "ask" as const, label: "逐条确认", note: "每条问我", icon: commandModeIcons.ask, hint: "每条命令都在 Coda 里弹卡，由你批准", disabled: false },
  {
    value: "smart" as const,
    label: "智能允许",
    note: modelReady.value ? "常规放行" : "需设判断模型",
    icon: commandModeIcons.smart,
    hint: modelReady.value
      ? "规则先判，构建、测试这类常规开发命令由判断模型放行；删除、推送、提权、碰凭据等仍弹卡"
      : "需要先在「设置 → 模块 → Harness」里选择判断模型",
    disabled: !modelReady.value,
  },
  { value: "full" as const, label: "完全访问", note: "限时不问", icon: commandModeIcons.full, hint: "限定时长内不再弹卡，远端的命令直接在本机执行；删根目录、格式化磁盘等仍会拒绝", disabled: false },
]);
const durationOptions: { value: FullDuration; label: string }[] = [
  { value: "60", label: "1 小时" },
  { value: "240", label: "4 小时" },
  { value: "end", label: "到联调结束" },
];

const sessionOptions = computed(() => {
  const options: { value: SessionChoice; label: string; hint: string }[] = [];
  if (existing.value && existing.value.sessionFile !== current.value?.file) {
    options.push({ value: "keep", label: existing.value.sessionTitle || existing.value.sessionFile || "", hint: "保持原来的联调会话：远端来信继续投到这里" });
  }
  if (currentUsable.value) {
    options.push({ value: "current", label: current.value?.title || "当前会话", hint: "左侧当前会话：远端 ask / tell 的来信投到这里，回答原样回传" });
  }
  options.push({ value: "none", label: "不指定", hint: "远端只能读写文件、跑命令，ask / tell 会提示联调会话不可用" });
  return options;
});

watch(() => store.dialogId.value, id => {
  if (!id) return;
  current.value = store.hooks.currentSession?.() ?? null;
  const settings = store.links.value[id]?.active ? store.links.value[id]!.settings : undefined;
  takeover.value = settings?.takeover ?? false;
  // 从中栏远程会话打开：选上它的终端（联调中则加进已选的里）；否则默认选右栏正看的终端
  const keyOf = (terminalId: string) => terminalOptions.value.find(item => item.id === terminalId)?.key;
  const asked = keyOf(store.dialogTerminalId.value);
  const first = asked ?? (settings ? undefined : keyOf(session.activeTerminalId.value));
  picked.value = [...new Set([...(settings?.terminals ?? []), ...(first ? [first] : [])])];
  excludeText.value = (settings?.excludes ?? []).join("\n");
  riskAccepted.value = false;
  moreOpen.value = false;
  fullRiskAccepted.value = false;
  error.value = "";
  commandMode.value = settings?.commandMode ?? rememberedMode(id);
  fullDuration.value = settings?.commandMode === "full" ? (settings.fullAccessMinutes === 60 ? "60" : settings.fullAccessMinutes === 240 ? "240" : "end") : "240";
  modelReady.value = false;
  void linkConfig().then(config => {
    if (store.dialogId.value !== id) return;
    modelReady.value = Boolean(config.reviewModelId);
    if (!modelReady.value && commandMode.value === "smart" && !settings) commandMode.value = "ask";
  }).catch(() => {});
  sessionChoice.value = settings?.sessionFile ? (settings.sessionFile === current.value?.file ? "current" : "keep") : currentUsable.value ? "current" : "none";
}, { immediate: true });

const excludes = computed(() => excludeText.value.split("\n").map(line => line.trim()).filter(Boolean));
const excludeProblem = computed(() => {
  const bad = excludes.value.find(line => line.startsWith("!") || line.length > 512);
  return bad ? `排除规则不能以 ! 放开，且每条不超过 512 字：${bad.slice(0, 40)}` : "";
});
const modeProblem = computed(() => {
  if (commandMode.value === "smart" && !modelReady.value) return "智能允许需要先在「设置 → 模块 → Harness」里选择判断模型";
  if (commandMode.value === "full" && !wasFull.value && !fullRiskAccepted.value) return "选完全访问需要先勾选它的风险确认";
  return "";
});
const canSave = computed(() => Boolean(binding.value) && !saving.value && !excludeProblem.value && !modeProblem.value && pickedLive.value.length > 0 && (active.value || riskAccepted.value));

function settings(): HarnessLinkSettings {
  const base: HarnessLinkSettings = { terminals: pickedLive.value, takeover: takeover.value, excludes: excludes.value, commandMode: commandMode.value };
  if (commandMode.value === "full" && fullDuration.value !== "end") base.fullAccessMinutes = Number(fullDuration.value);
  if (sessionChoice.value === "keep" && existing.value) {
    return { ...base, sessionDirectory: existing.value.sessionDirectory, sessionFile: existing.value.sessionFile, sessionTitle: existing.value.sessionTitle };
  }
  if (sessionChoice.value === "current" && current.value?.file) {
    return { ...base, sessionDirectory: current.value.directory, sessionFile: current.value.file, sessionTitle: current.value.title };
  }
  return base;
}

function close() {
  store.dialogId.value = "";
}

/** 开启联调；两边没有按 Git 对齐时列出差异，由主人选择先不开还是仍然开启（选了先不开返回 null）。 */
async function enableOrAsk(id: string) {
  const request = { settings: settings(), riskAccepted: riskAccepted.value };
  try {
    return await enableLink(id, request);
  } catch (failure) {
    if (errorCode(failure) !== "LINK_NOT_ALIGNED") throw failure;
    const text = `${errorMessage(failure, "两边没有按 Git 对齐")}\n\n仍然开启的话，跑命令前会用远端的文件更新本机：\n· 本机已提交、但与远端不同的文件会换成远端的内容（可从 Git 找回，旧版本也在回收站）\n· 本机未提交、远端也不同的文件算冲突，处理前命令不会执行\n· 只在本机的文件不受影响`;
    const confirmed = await confirmDialog
      .confirm(h("div", { style: "white-space: pre-wrap; overflow-wrap: anywhere" }, text), "两边没有按 Git 对齐", { type: "warning", confirmButtonText: "仍然开启", cancelButtonText: "先不开启", closeOnClickModal: false })
      .catch(() => null);
    return confirmed ? await enableLink(id, { ...request, allowUnaligned: true }) : null;
  }
}

async function save() {
  const id = store.dialogId.value;
  if (!id || !canSave.value) return;
  error.value = excludeProblem.value;
  if (error.value) return;
  saving.value = true;
  // 写回状态后 `active` 就变了：提示按保存前是否已开启来定
  const wasActive = active.value;
  try {
    const status = wasActive ? await updateLink(id, settings()) : await enableOrAsk(id);
    if (!status) return;
    store.links.value = { ...store.links.value, [id]: status };
    rememberMode(id, commandMode.value);
    toast.success(wasActive ? "联调设置已保存" : "远程联调已开启");
    close();
  } catch (failure) {
    if (wasActive && errorCode(failure) === "LINK_NOT_ACTIVE") {
      await store.load();
      error.value = "联调已经停止，请确认后重新开启";
      return;
    }
    error.value = errorMessage(failure, wasActive ? "保存失败" : "开启联调失败");
  } finally {
    saving.value = false;
  }
}
</script>

<style lang="scss" scoped>
@use "../sync/syncStyle" as *;

.linkForm,
.linkScroll { display: flex; flex-direction: column; gap: var(--uiSpace12); }
.linkScroll { max-height: 52vh; overflow-y: auto; }

.block { display: flex; flex-direction: column; gap: var(--uiSpace6); }
.blockTitle { align-self: flex-start; color: var(--uiTextSecondary); font-size: var(--uiFontLabel); }
.chipRow { display: flex; flex-wrap: wrap; align-items: center; gap: var(--uiSpace6); }
.rowIcon { flex-shrink: 0; color: var(--uiTextTertiary); }
.emptyLine { display: flex; align-items: center; gap: var(--uiSpace6); margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); }

// 原生单选 / 复选框只在视觉上隐藏，键盘与读屏照常可用
.choice input,
.modeTile input { position: absolute; width: 1px; height: 1px; margin: 0; opacity: 0; pointer-events: none; }

.choice {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  max-width: 100%;
  height: 30px;
  padding: 0 var(--uiSpace12);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  > svg { flex-shrink: 0; }
  .choiceText { max-width: 260px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .choiceCheck { display: none; }

  &:hover { background: var(--uiFillDefault); }
  &:has(input:checked) { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
  &:has(input:checked) .choiceCheck { display: block; }
  &:has(input:focus-visible) { background: var(--uiFocusPlate); }
}

.modeTrack {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: var(--uiSpace4);
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillDefault);
}

.modeTile {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace2);
  padding: var(--uiSpace10) var(--uiSpace4);
  border-radius: var(--uiRadiusSm);
  color: var(--uiTextSecondary);
  cursor: pointer;

  > svg { margin-bottom: var(--uiSpace4); }
  .modeName { font-size: var(--uiFontBodySm); font-weight: 500; }
  .modeNote { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }

  &:hover:not(.disabled) { color: var(--uiTextPrimary); }
  &:has(input:checked) { background: var(--uiSegIndicator); color: var(--uiTextPrimary); }
  &[data-mode="full"]:has(input:checked) > svg { color: var(--uiWarningIcon); }
  &:has(input:focus-visible) { background: var(--uiFocusPlate); }
  &.disabled { cursor: default; opacity: 0.5; }
}

.moreButton {
  display: inline-flex;
  align-items: center;
  align-self: flex-start;
  gap: var(--uiSpace4);
  height: 24px;
  padding: 0 var(--uiSpace8) 0 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  cursor: pointer;

  &:hover { color: var(--uiTextPrimary); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  .moreArrow { transition: transform var(--uiDurationFast) var(--uiEaseStandard); }
  &[aria-expanded="true"] .moreArrow { transform: rotate(90deg); }
}

.moreMark { display: inline-flex; align-items: center; gap: var(--uiSpace2); margin-left: var(--uiSpace4); color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.moreBody { display: flex; flex-direction: column; gap: var(--uiSpace12); padding-left: 18px; }
.iconLabel { display: inline-flex; align-items: center; gap: var(--uiSpace6); }
.linkForm .checkRow { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.excludeField { display: flex; flex-direction: column; gap: var(--uiSpace6); color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }

.fixedRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace4);
  color: var(--uiTextTertiary);

  code { padding: 1px var(--uiSpace6); border-radius: var(--uiRadiusFull); background: var(--uiFillSubtle); font-family: var(--uiFontMono); font-size: var(--uiFontCaption); }
}

.riskBox {
  display: flex;
  gap: var(--uiSpace10);
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .riskIcon { flex-shrink: 0; margin-top: 1px; color: var(--uiWarningIcon); }
  .riskList { display: flex; flex-direction: column; gap: var(--uiSpace8); min-width: 0; }
  .checkRow { color: var(--uiTextPrimary); }
}

.fieldArea {
  @include fieldInput;
  height: auto;
  padding: var(--uiSpace6) var(--uiSpace10);
  font-family: var(--uiFontMono);
  resize: vertical;
}
.notice { @include noticeBox("Danger"); margin: 0; white-space: pre-line; }
</style>

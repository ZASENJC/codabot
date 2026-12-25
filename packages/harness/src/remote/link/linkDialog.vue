<template>
  <modalDialog
    :modelValue="Boolean(binding)"
    :title="active ? '远程联调设置' : '开启远程联调'"
    width="560px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) close(); }">
    <div v-if="binding" class="linkForm">
      <p class="pathLine" dir="ltr" :title="`${binding.binding.localDirectory} ↔ ${binding.hostAlias}:${binding.binding.remotePath}`">
        {{ binding.binding.localDirectory }} ↔ {{ binding.hostAlias }}:{{ binding.binding.remotePath }}
      </p>
      <p v-if="!active" class="hint">
        开启后，选中的终端可以用 <code>coda-local</code> 读本机工作区里的文件、按下面选的方式在本机跑命令，并向联调会话提问；远端改动不用提交，跑命令前会直接同步到本机。两边没有按 Git 对齐时会先问你要不要继续。
      </p>

      <div class="block">
        <span class="blockTitle">开启联调的终端</span>
        <checkBox v-for="item in terminalOptions" :key="item.key" :modelValue="picked.includes(item.key)" class="checkRow" @update:modelValue="(value: boolean) => pick(item.key, value)">
          {{ item.label }}<span v-if="item.hint" class="hint termHint">{{ item.hint }}</span>
        </checkBox>
        <p v-if="!terminalOptions.length" class="hint">这台主机上还没有打开的终端，请先打开一个。</p>
        <p v-else class="hint">其他终端和进程不能使用联调。</p>
      </div>

      <div class="block">
        <span class="blockTitle">联调会话</span>
        <label v-for="item in sessionOptions" :key="item.value" class="radioRow">
          <input v-model="sessionChoice" type="radio" name="linkSession" :value="item.value" />
          <span class="radioText">{{ item.label }}<span class="hint">{{ item.hint }}</span></span>
        </label>
      </div>

      <div class="block">
        <span class="blockTitle">本机命令</span>
        <label v-for="item in modeOptions" :key="item.value" class="radioRow" :class="{ disabled: item.disabled }">
          <input v-model="commandMode" type="radio" name="linkCommandMode" :value="item.value" :disabled="item.disabled" />
          <span class="radioText">{{ item.label }}<span class="hint">{{ item.hint }}</span></span>
        </label>
        <template v-if="commandMode === 'full'">
          <div class="durationRow" role="radiogroup" aria-label="完全访问的时长">
            <span class="hint">时长</span>
            <label v-for="item in durationOptions" :key="item.value" class="radioRow inline">
              <input v-model="fullDuration" type="radio" name="linkFullDuration" :value="item.value" />
              <span>{{ item.label }}</span>
            </label>
          </div>
          <p class="hint">{{ fullDuration === "end" ? "持续到联调结束。" : "到期后自动改为智能允许（没设判断模型时改为逐条确认）。" }}硬性禁止、删除目标不确定、待审项和隐藏字符仍会拦下或弹卡。</p>
          <checkBox v-if="!wasFull" v-model="fullRiskAccepted" class="checkRow risk">
            我知道：时长内远端可以不经我确认，以我的身份在本机执行任何命令
          </checkBox>
        </template>
      </div>

      <checkBox v-model="takeover" class="checkRow">联调期间主会话可持续接管上面选中的终端</checkBox>
      <p class="hint indent">第一次接管仍会请你确认，之后直到联调结束都不再逐次确认。</p>

      <div class="block">
        <span class="blockTitle">追加读取排除</span>
        <textarea v-model="excludeText" class="fieldArea" rows="3" spellcheck="false" placeholder="每行一条，.gitignore 语法，如 secrets/ 或 *.sqlite" aria-label="追加读取排除" />
        <p class="hint">.env、私钥、证书、.git/ 与 .coda/ 等始终排除，不能在这里放开。</p>
      </div>

      <checkBox v-if="!active" v-model="riskAccepted" class="checkRow risk">
        我知道：批准的命令以我的身份在本机运行、可访问整台电脑；远端写的代码（测试、脚本）会在本机执行
      </checkBox>

      <p v-if="error" class="notice" role="alert">{{ error }}</p>
    </div>
    <template #footer>
      <actionButton variant="ghost" size="small" @click="close">取消</actionButton>
      <actionButton variant="ink" size="small" :loading="saving" :disabled="!canSave" @click="save">{{ active ? "保存" : "开启联调" }}</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, h, ref, watch } from "vue";
import type { HarnessLinkCommandMode, HarnessLinkSettings, HarnessRemoteTerminal } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorCode, errorMessage } from "../remoteApi";
import { useRemoteSession } from "../remoteSession";
import { pathWithin } from "../sync/syncFormat";
import { useSyncStore } from "../sync/syncStore";
import { enableLink, linkConfig, updateLink } from "./linkApi";
import { rememberMode, rememberedMode } from "./linkMode";
import { useLinkStore } from "./linkStore";

// 开启远程联调与联调设置（设计 harnessRemoteLinkDesign §3、§16）：开启联调的终端、联调会话、本机命令授权模式、持续接管、追加排除与风险确认。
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
// 终端标识与宿主一致：tmux 终端用会话名（重新接入后终端编号会变），普通终端用编号。
const terminalKey = (item: HarnessRemoteTerminal) => (item.persistence === "tmux" && item.sessionName ? `tmux:${item.sessionName}` : item.terminalId);
const terminalOptions = computed(() => session.terminals.value
  .filter(item => item.hostId === binding.value?.binding.hostId && item.status !== "ended")
  .map(item => ({ key: terminalKey(item), id: item.terminalId, label: item.title || "终端", hint: item.workDir ?? item.cwd ?? "" })));
// 已关闭的终端不再算选中
const pickedLive = computed(() => picked.value.filter(key => terminalOptions.value.some(item => item.key === key)));

function pick(key: string, value: boolean) {
  picked.value = value ? [...picked.value, key] : picked.value.filter(item => item !== key);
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
  { value: "ask" as const, label: "逐条确认", hint: "每条命令都在 Coda 里弹卡，由你批准", disabled: false },
  {
    value: "smart" as const,
    label: "智能允许",
    hint: modelReady.value
      ? "规则先判，构建、测试这类常规开发命令由判断模型放行；删除、推送、提权、碰凭据等仍弹卡"
      : "需要先在「设置 → 模块 → Harness」里选择判断模型",
    disabled: !modelReady.value,
  },
  { value: "full" as const, label: "完全访问", hint: "限定时长内不再弹卡，远端的命令直接在本机执行", disabled: false },
]);
const durationOptions: { value: FullDuration; label: string }[] = [
  { value: "60", label: "1 小时" },
  { value: "240", label: "4 小时" },
  { value: "end", label: "到联调结束" },
];

const sessionOptions = computed(() => {
  const options: { value: SessionChoice; label: string; hint: string }[] = [];
  if (existing.value && existing.value.sessionFile !== current.value?.file) {
    options.push({ value: "keep", label: `保持「${existing.value.sessionTitle || existing.value.sessionFile}」`, hint: "远端来信继续投到这个会话" });
  }
  if (currentUsable.value) {
    options.push({ value: "current", label: `左侧当前会话「${current.value?.title || "未命名"}」`, hint: "远端 ask / tell 的来信投到这里，回答原样回传" });
  }
  options.push({ value: "none", label: "不指定", hint: "远端只能读写文件、跑命令，ask / tell 会提示联调会话不可用" });
  return options;
});

watch(() => store.dialogId.value, id => {
  if (!id) return;
  current.value = store.hooks.currentSession?.() ?? null;
  const settings = store.links.value[id]?.active ? store.links.value[id]!.settings : undefined;
  takeover.value = settings?.takeover ?? false;
  const active = terminalOptions.value.find(item => item.id === session.activeTerminalId.value);
  picked.value = settings ? [...settings.terminals] : active ? [active.key] : [];
  excludeText.value = (settings?.excludes ?? []).join("\n");
  riskAccepted.value = false;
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
    error.value = errorCode(failure) === "LINK_HELPER_UNAVAILABLE"
      ? `${errorMessage(failure, "远端助手不可用")}。联调经远端助手的通道传输：请先在这台主机的「远端助手」卡片里同意并连接。`
      : errorMessage(failure, wasActive ? "保存失败" : "开启联调失败");
  } finally {
    saving.value = false;
  }
}
</script>

<style lang="scss" scoped>
@use "../sync/syncStyle" as *;

.linkForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  max-height: 66vh;
  overflow-y: auto;
}

.pathLine {
  margin: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.block { display: flex; flex-direction: column; gap: var(--uiSpace6); }
.blockTitle { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); }
.hint { margin: 0; color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
.hint code { font-family: var(--uiFontMono); }
.indent { margin-top: calc(var(--uiSpace8) * -1); padding-left: var(--uiSpace20, 20px); }
.radioRow { display: flex; align-items: flex-start; gap: var(--uiSpace6); color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.radioText { display: flex; flex-direction: column; gap: var(--uiSpace2); }
.radioRow.disabled { opacity: 0.55; }
.radioRow.inline { align-items: center; }
.durationRow { display: flex; flex-wrap: wrap; align-items: center; gap: var(--uiSpace12); padding-left: var(--uiSpace20, 20px); }
.linkForm .checkRow { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.termHint { margin-left: var(--uiSpace6); font-family: var(--uiFontMono); }
.linkForm .risk { color: var(--uiTextPrimary); }
.fieldArea {
  @include fieldInput;
  height: auto;
  padding: var(--uiSpace6) var(--uiSpace10);
  font-family: var(--uiFontMono);
  resize: vertical;
}
.notice { @include noticeBox("Danger"); margin: 0; white-space: pre-line; }
</style>

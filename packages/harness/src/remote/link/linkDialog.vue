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
        开启后，这台主机上的进程可以用 <code>coda-local</code> 读本机同步工作区里的文件、在本机跑命令（每条都要你在这里批准），并向联调会话提问。
      </p>

      <div class="block">
        <span class="blockTitle">联调会话</span>
        <label v-for="item in sessionOptions" :key="item.value" class="radioRow">
          <input v-model="sessionChoice" type="radio" name="linkSession" :value="item.value" />
          <span class="radioText">{{ item.label }}<span class="hint">{{ item.hint }}</span></span>
        </label>
      </div>

      <checkBox v-model="takeover" class="checkRow">联调期间主会话可持续接管这台主机上 Coda 打开的终端</checkBox>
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
import { computed, ref, watch } from "vue";
import type { HarnessLinkSettings } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorCode, errorMessage } from "../remoteApi";
import { pathWithin } from "../sync/syncFormat";
import { useSyncStore } from "../sync/syncStore";
import { enableLink, updateLink } from "./linkApi";
import { useLinkStore } from "./linkStore";

// 开启远程联调与联调设置（设计 harnessRemoteLinkDesign §3）：联调会话、持续接管、追加排除与风险确认。
const { toast, components: { modalDialog, actionButton, checkBox } } = useHost();
const store = useLinkStore();
const syncStore = useSyncStore();

const binding = computed(() => (store.dialogId.value ? syncStore.bindings.value[store.dialogId.value] : undefined));
const link = computed(() => (store.dialogId.value ? store.links.value[store.dialogId.value] : undefined));
const active = computed(() => Boolean(link.value?.active));

type SessionChoice = "keep" | "current" | "none";
const sessionChoice = ref<SessionChoice>("current");
const takeover = ref(false);
const excludeText = ref("");
const riskAccepted = ref(false);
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
  excludeText.value = (settings?.excludes ?? []).join("\n");
  riskAccepted.value = false;
  error.value = "";
  sessionChoice.value = settings?.sessionFile ? (settings.sessionFile === current.value?.file ? "current" : "keep") : currentUsable.value ? "current" : "none";
}, { immediate: true });

const excludes = computed(() => excludeText.value.split("\n").map(line => line.trim()).filter(Boolean));
const excludeProblem = computed(() => {
  const bad = excludes.value.find(line => line.startsWith("!") || line.length > 512);
  return bad ? `排除规则不能以 ! 放开，且每条不超过 512 字：${bad.slice(0, 40)}` : "";
});
const canSave = computed(() => Boolean(binding.value) && !saving.value && !excludeProblem.value && (active.value || riskAccepted.value));

function settings(): HarnessLinkSettings {
  const base: HarnessLinkSettings = { takeover: takeover.value, excludes: excludes.value };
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

async function save() {
  const id = store.dialogId.value;
  if (!id || !canSave.value) return;
  error.value = excludeProblem.value;
  if (error.value) return;
  saving.value = true;
  // 写回状态后 `active` 就变了：提示按保存前是否已开启来定
  const wasActive = active.value;
  try {
    const status = wasActive ? await updateLink(id, settings()) : await enableLink(id, { settings: settings(), riskAccepted: riskAccepted.value });
    store.links.value = { ...store.links.value, [id]: status };
    toast.success(wasActive ? "联调设置已保存" : "远程联调已开启");
    close();
  } catch (failure) {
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
.linkForm .checkRow { color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
.linkForm .risk { color: var(--uiTextPrimary); }
.fieldArea {
  @include fieldInput;
  height: auto;
  padding: var(--uiSpace6) var(--uiSpace10);
  font-family: var(--uiFontMono);
  resize: vertical;
}
.notice { @include noticeBox("Danger"); margin: 0; }
</style>

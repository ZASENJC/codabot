<template>
  <modalDialog
    :modelValue="modelValue"
    :title="host ? '编辑远程主机' : '添加远程主机'"
    width="480px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => emit('update:modelValue', value)">
    <form id="remoteHostForm" class="hostForm" @submit.prevent="save">
      <label class="fieldRow">
        <span class="fieldLabel">别名</span>
        <input v-model.trim="form.alias" class="fieldInput" autocomplete="off" spellcheck="false" aria-label="主机别名" />
      </label>
      <div class="fieldGrid">
        <label class="fieldRow">
          <span class="fieldLabel">主机地址</span>
          <input v-model.trim="form.host" class="fieldInput" autocomplete="off" spellcheck="false" aria-label="主机地址" />
        </label>
        <label class="fieldRow portRow">
          <span class="fieldLabel">端口</span>
          <input v-model.number="form.port" class="fieldInput" type="number" min="1" max="65535" aria-label="端口" />
        </label>
      </div>
      <label class="fieldRow">
        <span class="fieldLabel">用户名</span>
        <input v-model.trim="form.username" class="fieldInput" autocomplete="off" spellcheck="false" aria-label="用户名" />
      </label>
      <div class="fieldRow">
        <span class="fieldLabel">认证方式</span>
        <selectBox v-model="form.authKind" size="small" ariaLabel="认证方式">
          <selectOption v-for="item in authOptions" :key="item.value" :label="item.label" :value="item.value" />
        </selectBox>
      </div>
      <label v-if="form.authKind === 'keyFile'" class="fieldRow">
        <span class="fieldLabel">私钥文件路径</span>
        <input v-model.trim="form.keyPath" class="fieldInput" autocomplete="off" spellcheck="false" aria-label="私钥文件路径" />
      </label>
      <div v-if="secretLabel" class="fieldRow">
        <span class="fieldLabel">{{ secretLabel }}</span>
        <div v-if="showSavedSecret" class="savedSecret">
          <span>已保存在系统钥匙串（点击替换）</span>
          <button type="button" class="linkButton" @click="replacing = true">替换</button>
          <button type="button" class="linkButton danger" @click="clearSecret = !clearSecret">
            {{ clearSecret ? "撤销清除" : "清除" }}
          </button>
        </div>
        <textarea
          v-else-if="form.authKind === 'vaultKey'"
          v-model="secret"
          class="fieldInput secretArea"
          autocomplete="off"
          spellcheck="false"
          :aria-label="secretLabel" />
        <input
          v-else
          v-model="secret"
          class="fieldInput"
          type="password"
          autocomplete="new-password"
          :aria-label="secretLabel" />
        <span v-if="clearSecret" class="fieldHint">保存后将删除钥匙串中已保存的凭据。</span>
        <span v-else class="fieldHint">只写不读：凭据保存到系统钥匙串，不会回显。</span>
      </div>
      <div class="fieldRow">
        <span class="fieldLabel">默认远端目录（可选）</span>
        <div class="dirRow">
          <input v-model.trim="form.defaultRemoteDir" class="fieldInput" autocomplete="off" spellcheck="false" aria-label="默认远端目录" />
          <actionButton v-if="host && hostConnected" variant="secondary" size="small" @click="pickerOpen = true">浏览…</actionButton>
        </div>
        <dirTreePicker v-if="host" v-model="pickerOpen" :title="`选择远端目录（${host.alias}）`" :source="remoteDirSource(host.hostId)" :initialPath="form.defaultRemoteDir" @pick="form.defaultRemoteDir = $event" />
      </div>
      <div class="fieldRow">
        <span class="fieldLabel">跳板机（可选，最多 4 跳）</span>
        <selectBox v-model="form.jumpHostId" size="small" ariaLabel="跳板机">
          <selectOption label="直连" value="" />
          <selectOption v-for="item in jumpCandidates" :key="item.hostId" :label="item.alias" :value="item.hostId" />
        </selectBox>
        <span v-if="jumpPath" class="fieldHint">连接路径：{{ jumpPath }} → {{ form.alias || "本主机" }}</span>
      </div>
      <div class="fieldRow">
        <span class="fieldLabel">新建终端时的持久化</span>
        <selectBox v-model="form.persistence" size="small" ariaLabel="持久化偏好">
          <selectOption v-for="item in persistenceOptions" :key="item.value" :label="item.label" :value="item.value" />
        </selectBox>
      </div>
      <div class="fieldRow">
        <span class="fieldLabel">空闲终端自动结束</span>
        <selectBox v-model="form.idleCloseMinutes" size="small" ariaLabel="空闲终端自动结束">
          <selectOption v-for="item in idleCloseOptions" :key="item.value" :label="item.label" :value="item.value" />
        </selectBox>
        <span class="fieldHint">屏幕没有变化、也没有输入超过所选时长，且没在干活时结束（含远端持久会话）；中栏会话留在左栏，可续接。</span>
      </div>
      <div v-if="host && footprint" class="footprintBox">
        <span class="fieldLabel">远端痕迹</span>
        <span class="footprintText">
          上传 {{ footprint.uploadsFiles }} 个文件（{{ formatBytes(footprint.uploadsBytes) }}）· 回收 {{ formatBytes(footprint.trashBytes) }} · 助手 {{ formatBytes(footprint.agentBytes) }} · 受管会话 {{ footprint.managedSessions }} 个
        </span>
        <div v-if="clearStep === 'sessions'" class="footprintActions">
          <span class="fieldHint">远端还有 {{ footprint.managedSessions }} 个受管会话，是否一并结束？</span>
          <button type="button" class="linkButton" :disabled="busy" @click="clearTraces(false)">仅清理文件</button>
          <button type="button" class="linkButton danger" :disabled="busy" @click="clearTraces(true)">同时结束会话</button>
          <button type="button" class="linkButton" @click="clearStep = ''">取消</button>
        </div>
        <div v-else class="footprintActions">
          <button type="button" class="linkButton danger" :disabled="busy" @click="requestClear">
            {{ clearStep === "confirm" ? "确认清理" : "清理远端痕迹" }}
          </button>
          <button v-if="clearStep === 'confirm'" type="button" class="linkButton" @click="clearStep = ''">取消</button>
        </div>
      </div>
      <p v-if="message" class="formError" role="alert">{{ message }}</p>
    </form>
    <template #footer>
      <actionButton
        v-if="host"
        class="deleteButton"
        variant="danger"
        size="small"
        :loading="busy"
        @click="removeHost">
        {{ confirmingDelete ? "确认删除" : "删除主机" }}
      </actionButton>
      <actionButton variant="ghost" size="small" @click="emit('update:modelValue', false)">取消</actionButton>
      <actionButton variant="ink" size="small" :loading="busy" @click="save">保存</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import { harnessRemoteIdleCloseDefault } from "@coda/contracts/harnessRemote";
import type { HarnessRemoteAuthKind, HarnessRemoteFootprint, HarnessRemoteHost, HarnessRemoteHostInput, HarnessRemotePersistencePreference } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { clearFootprint, createHost, deleteHost, errorMessage, getFootprint, patchHost } from "./remoteApi";
import { warnIfSelfHost } from "./selfHostWarning";
import dirTreePicker from "./files/dirTreePicker.vue";
import { remoteDirSource } from "./files/dirSources";
import { jumpCandidatesOf, jumpChainOf } from "./jumpPath";
import { useRemoteSession } from "./remoteSession";

const { components: { modalDialog, actionButton, selectBox, selectOption } } = useHost();

const session = useRemoteSession();

const props = defineProps<{ modelValue: boolean; host?: HarnessRemoteHost }>();
const emit = defineEmits<{ "update:modelValue": [value: boolean]; saved: [host: HarnessRemoteHost]; deleted: [hostId: string] }>();
// 默认远端目录的「浏览…」要读远端目录：只对已保存且已连接的主机提供。
const pickerOpen = ref(false);
const hostConnected = computed(() => Boolean(props.host && session.hostStates.value[props.host.hostId]?.status === "connected"));

const authOptions: { value: HarnessRemoteAuthKind; label: string }[] = [
  { value: "agent", label: "本机 ssh-agent" },
  { value: "keyFile", label: "本机私钥文件" },
  { value: "vaultKey", label: "导入私钥到钥匙串" },
  { value: "password", label: "密码" },
];

const persistenceOptions: { value: HarnessRemotePersistencePreference; label: string }[] = [
  { value: "ask", label: "每次询问" },
  { value: "tmux", label: "始终使用持久会话（tmux）" },
  { value: "plain", label: "始终使用普通终端" },
];

const idleCloseChoices = [0, 30, 60, 120, 240, 480, 1440];
// 打开时的空闲时长：没改就不提交，未设置的主机继续跟随缺省值。
const idleCloseInitial = ref(harnessRemoteIdleCloseDefault);
// 已存的时长不在常用档位里（如经配置写入的 90 分钟）时也列出来，免得打开对话框保存一次就被改掉；改选别的档位后也还能改回来。
const idleCloseOptions = computed(() => {
  const values = idleCloseChoices.includes(idleCloseInitial.value) ? idleCloseChoices : [...idleCloseChoices, idleCloseInitial.value].sort((a, b) => a - b);
  return values.map(value => ({ value, label: idleCloseLabel(value) }));
});

function idleCloseLabel(minutes: number) {
  if (minutes === 0) return "不自动结束";
  const span = minutes % 60 === 0 ? `${minutes / 60} 小时` : `${minutes} 分钟`;
  return minutes === harnessRemoteIdleCloseDefault ? `空闲 ${span}（缺省）` : `空闲 ${span}`;
}

const form = reactive({
  alias: "", host: "", port: 22, username: "", authKind: "agent" as HarnessRemoteAuthKind, keyPath: "", defaultRemoteDir: "",
  jumpHostId: "", persistence: "ask" as HarnessRemotePersistencePreference, idleCloseMinutes: harnessRemoteIdleCloseDefault,
});
const footprint = ref<HarnessRemoteFootprint>();
const clearStep = ref<"" | "confirm" | "sessions">("");
const secret = ref("");
const replacing = ref(false);
const clearSecret = ref(false);
const confirmingDelete = ref(false);
const busy = ref(false);
const message = ref("");

const secretLabel = computed(() => ({ keyFile: "私钥口令（可选）", vaultKey: "私钥正文", password: "密码", agent: "" })[form.authKind]);
const hasSavedSecret = computed(() => Boolean(props.host?.hasSecret) && props.host?.authKind === form.authKind);
// 跳板机：排除自己、会成环的主机，以及会让任何一条链超过 4 跳的主机。
const jumpCandidates = computed(() => jumpCandidatesOf(session.hosts.value, props.host?.hostId));
const jumpPath = computed(() => {
  const picked = session.hosts.value.find(item => item.hostId === form.jumpHostId);
  if (!picked) return "";
  const hops = [...jumpChainOf(session.hosts.value, picked.hostId), picked];
  return `经 ${hops.map(item => item.alias).join(" → ")}`;
});
const showSavedSecret = computed(() => hasSavedSecret.value && !replacing.value);

// 每次打开都按当前主机重置表单；凭据框始终为空。
watch(() => props.modelValue, open => {
  if (!open) return;
  pickerOpen.value = false;
  const host = props.host;
  Object.assign(form, {
    alias: host?.alias ?? "", host: host?.host ?? "", port: host?.port ?? 22, username: host?.username ?? "",
    authKind: host?.authKind ?? "agent", keyPath: host?.keyPath ?? "", defaultRemoteDir: host?.defaultRemoteDir ?? "",
    jumpHostId: host?.jumpHostId ?? "", persistence: host?.persistencePreference ?? "ask",
    idleCloseMinutes: host?.idleCloseMinutes ?? harnessRemoteIdleCloseDefault,
  });
  idleCloseInitial.value = form.idleCloseMinutes;
  footprint.value = undefined;
  clearStep.value = "";
  void loadFootprint();
  secret.value = "";
  replacing.value = false;
  clearSecret.value = false;
  confirmingDelete.value = false;
  message.value = "";
}, { immediate: true });

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return bytes < 1024 ** 3 ? `${(bytes / 1024 ** 2).toFixed(1)} MiB` : `${(bytes / 1024 ** 3).toFixed(2)} GiB`;
}

// 只在该主机已连接时读取远端痕迹；未连接则不显示这一块。
async function loadFootprint() {
  const host = props.host;
  if (!host || session.hostStates.value[host.hostId]?.status !== "connected") return;
  try {
    footprint.value = await getFootprint(host.hostId);
  } catch {
    footprint.value = undefined;
  }
}

function requestClear() {
  if (clearStep.value === "") { clearStep.value = "confirm"; return; }
  if ((footprint.value?.managedSessions ?? 0) > 0) { clearStep.value = "sessions"; return; }
  void clearTraces(false);
}

async function clearTraces(killSessions: boolean) {
  if (!props.host) return;
  busy.value = true;
  try {
    footprint.value = await clearFootprint(props.host.hostId, killSessions);
    clearStep.value = "";
  } catch (error) {
    message.value = errorMessage(error, "清理远端痕迹失败");
  } finally {
    busy.value = false;
  }
}

function validate() {
  if (!form.alias || !form.host || !form.username) return "请填写别名、主机地址和用户名";
  if (!Number.isInteger(form.port) || form.port < 1 || form.port > 65535) return "端口需在 1 到 65535 之间";
  if (form.authKind === "keyFile" && !form.keyPath) return "请填写私钥文件路径";
  if (form.authKind === "vaultKey" && !hasSavedSecret.value && !secret.value) return "请粘贴私钥正文";
  if (form.authKind === "password" && !hasSavedSecret.value && !secret.value) return "请填写密码";
  return "";
}

function buildInput(): HarnessRemoteHostInput {
  const input: HarnessRemoteHostInput = { alias: form.alias, host: form.host, port: form.port, username: form.username, authKind: form.authKind };
  if (form.authKind === "keyFile") input.keyPath = form.keyPath;
  if (form.defaultRemoteDir) input.defaultRemoteDir = form.defaultRemoteDir;
  if (form.jumpHostId) input.jumpHostId = form.jumpHostId;
  input.persistencePreference = form.persistence;
  if (form.idleCloseMinutes !== idleCloseInitial.value) input.idleCloseMinutes = form.idleCloseMinutes;
  if (secret.value && form.authKind !== "agent") input.secret = secret.value;
  return input;
}

async function save() {
  message.value = validate();
  if (message.value || busy.value) return;
  busy.value = true;
  try {
    const input = buildInput();
    const saved = props.host
      ? await patchHost(props.host.hostId, { ...input, defaultRemoteDir: form.defaultRemoteDir, clearSecret: clearSecret.value || form.authKind === "agent" || undefined, clearJumpHost: (!form.jumpHostId && props.host.jumpHostId) ? true : undefined })
      : await createHost(input);
    secret.value = "";
    emit("saved", saved);
    void warnIfSelfHost(saved.hostId);
    emit("update:modelValue", false);
  } catch (error) {
    message.value = errorMessage(error, "保存主机失败");
  } finally {
    busy.value = false;
  }
}

async function removeHost() {
  if (!props.host) return;
  if (!confirmingDelete.value) { confirmingDelete.value = true; return; }
  busy.value = true;
  try {
    await deleteHost(props.host.hostId);
    emit("deleted", props.host.hostId);
    emit("update:modelValue", false);
  } catch (error) {
    message.value = errorMessage(error, "删除主机失败");
  } finally {
    busy.value = false;
  }
}
</script>

<style lang="scss" scoped>
.hostForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
}

.fieldGrid {
  display: grid;
  grid-template-columns: 1fr 96px;
  gap: var(--uiSpace8);
}

.fieldRow {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  min-width: 0;
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.fieldInput {
  box-sizing: border-box;
  height: 30px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);

  &:focus {
    outline: none;
    background: var(--uiInputFocusBg);
    box-shadow: none;
  }
}

.dirRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);

  .fieldInput {
    flex: 1;
    min-width: 0;
  }
}

.secretArea {
  height: 84px;
  padding: var(--uiSpace6) var(--uiSpace10);
  font-family: var(--uiFontMono);
  resize: vertical;
}

.savedSecret {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-height: 30px;
  padding: 0 var(--uiSpace10);
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);

  span {
    flex: 1;
  }
}

.linkButton {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--uiBrandText);
  font: inherit;
  cursor: pointer;

  &.danger {
    color: var(--uiDangerText);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.fieldHint {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.formError {
  margin: 0;
  color: var(--uiDangerText);
  font-size: var(--uiFontBodySm);
}

.footprintBox {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);

  .footprintText {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
  }

  .footprintActions {
    display: flex;
    align-items: center;
    gap: var(--uiSpace10);
  }
}

.deleteButton {
  margin-right: auto;
}
</style>

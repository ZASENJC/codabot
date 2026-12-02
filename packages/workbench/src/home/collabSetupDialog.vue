<template>
  <collabModal
    :modelValue="modelValue"
    title="新建或接入协作空间"
    width="640px"
    @update:modelValue="onUpdateVisible">
    <div class="setupBody">
      <section class="aiGuideCard" aria-label="AI 引导部署">
        <div class="aiGuideInfo">
          <div class="aiGuideTitleRow">
            <icon-sparkles :size="18" class="brandIcon" aria-hidden="true" />
            <h3 class="aiGuideTitle">AI 引导部署在线 Cloudflare Worker（推荐）</h3>
          </div>
          <p class="aiGuideDesc">
            通过 Coda 安全引导卡完成 Cloudflare API Token 预检、D1 / R2 创建与自动化初始化，Token 仅驻留本机内存、绝不写入对话历史。
          </p>
        </div>
        <actionButton
          variant="primary"
          size="medium"
          :loading="aiLaunching"
          @click="launchAiGuide">
          <icon-rocket :size="16" aria-hidden="true" />
          <span>启动 AI 引导</span>
        </actionButton>
      </section>

      <div class="tabBar" role="tablist" aria-label="协作空间接入方式">
        <button
          v-for="tab in tabs"
          :key="tab.id"
          type="button"
          role="tab"
          class="tabButton"
          :class="{ active: activeTab === tab.id }"
          :aria-selected="activeTab === tab.id"
          @click="activeTab = tab.id">
          <component :is="tab.icon" :size="15" aria-hidden="true" />
          <span>{{ tab.label }}</span>
        </button>
      </div>

      <!-- 1. 新建 / 打开本地空间 -->
      <form v-if="activeTab === 'local'" class="panelForm" @submit.prevent="submitLocal">
        <div class="subToggle" role="group" aria-label="本地空间操作模式">
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: localAction === 'create' }"
            @click="localAction = 'create'">
            新建本地协作空间
          </button>
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: localAction === 'open' }"
            @click="localAction = 'open'">
            打开已有本地目录
          </button>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupLocalDir">本地文件夹路径</label>
          <div class="pathRow">
            <input
              id="setupLocalDir"
              v-model="localDirectory"
              type="text"
              class="textInput"
              placeholder="点击右侧选择空文件夹或已有 .codaWorkspace 目录"
              autocomplete="off" />
            <actionButton
              variant="secondary"
              size="medium"
              :disabled="busy || pickerRef?.selecting"
              @click="pickDirectory('local')">
              <icon-folder-open :size="16" aria-hidden="true" />
              <span>选择目录</span>
            </actionButton>
          </div>
        </div>

        <div v-if="localAction === 'create'" class="fieldGroup">
          <label class="fieldLabel" for="setupLocalName">协作空间名称</label>
          <input
            id="setupLocalName"
            v-model="localName"
            type="text"
            class="textInput"
            maxlength="80"
            placeholder="例如：研发运维文档与待办" />
        </div>

        <p v-if="errorMessage" class="formAlert danger" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ errorMessage }}</span>
        </p>

        <div class="formActions">
          <actionButton variant="secondary" size="medium" @click="closeDialog">取消</actionButton>
          <button type="submit" class="inkButton" :disabled="busy || !localDirectory.trim()">
            <icon-loader-2 v-if="busy" class="spinIcon" :size="15" aria-hidden="true" />
            <span>{{ localAction === "create" ? "创建并进入空间" : "打开并进入空间" }}</span>
          </button>
        </div>
      </form>

      <!-- 2. Cloudflare 手工一键部署（通道 2 兜底） -->
      <div v-else-if="activeTab === 'cfManual'" class="panelForm">
        <div class="infoNote">
          <icon-shield-lock :size="16" aria-hidden="true" />
          <span>自托管零平台抽成（Cloudflare 免费额度含 D1 5GB 存储与每日读写配额、可选 R2 10GB 附件存储）。需要 Token 权限：Workers Scripts (Edit)、D1 (Edit)、Account Settings (Read)，启用附件加选 Workers R2 Storage (Edit)。Token 仅暂存本机 Rust 内存，关闭窗口即销毁。</span>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupCfToken">Cloudflare API Token</label>
          <div class="pathRow">
            <input
              id="setupCfToken"
              v-model="cfToken"
              :type="showCfToken ? 'text' : 'password'"
              class="textInput mono"
              autocomplete="off"
              spellcheck="false"
              placeholder="粘贴 Cloudflare API Token"
              :disabled="busy || Boolean(preflight?.sessionId)" />
            <button
              type="button"
              class="iconGhostBtn"
              :aria-label="showCfToken ? '隐藏 Token' : '显示 Token'"
              @click="showCfToken = !showCfToken">
              <component :is="showCfToken ? IconEyeOff : IconEye" :size="16" aria-hidden="true" />
            </button>
          </div>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupCfAccount">指定 Account ID（可选）</label>
          <input
            id="setupCfAccount"
            v-model="cfAccountId"
            type="text"
            class="textInput mono"
            autocomplete="off"
            placeholder="留空将自动检测账号列表"
            :disabled="busy || Boolean(preflight?.sessionId)" />
        </div>

        <div v-if="!preflight?.sessionId" class="formActions">
          <actionButton variant="secondary" size="medium" @click="closeDialog">取消</actionButton>
          <button
            type="button"
            class="inkButton"
            :disabled="busy || !cfToken.trim()"
            @click="runCfPreflight">
            <icon-loader-2 v-if="busy" class="spinIcon" :size="15" aria-hidden="true" />
            <span>执行账号与权限预检</span>
          </button>
        </div>

        <div v-if="preflight" class="preflightBox" :class="preflight.ok ? 'ok' : 'fail'">
          <div class="preflightHead">
            <component :is="preflight.ok ? IconCircleCheck : IconAlertTriangle" :size="16" aria-hidden="true" />
            <span>{{ preflight.message || (preflight.ok ? "预检通过" : "预检未通过") }}</span>
          </div>
          <div class="preflightMeta">
            <span v-if="preflight.accountName">账号：{{ preflight.accountName }}</span>
            <span>workers.dev 子域：{{ preflight.subdomainReady ? (preflight.workersSubdomain || preflight.subdomain || "已激活") : "未激活" }}</span>
            <span>R2 附件：{{ preflight.r2Available ? "可用" : "未开通（将用纯文本模式）" }}</span>
          </div>
        </div>

        <form v-if="preflight?.sessionId" class="deployStep" @submit.prevent="runCfDeploy">
          <div class="twoCol">
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupDeployWsName">协作空间名称</label>
              <input
                id="setupDeployWsName"
                v-model="deployWorkspaceName"
                type="text"
                class="textInput"
                placeholder="例如：Coda 团队空间" />
            </div>
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupDeployWorkerName">Worker 名称（小写英文/连字符）</label>
              <input
                id="setupDeployWorkerName"
                v-model="deployWorkerName"
                type="text"
                class="textInput mono"
                placeholder="coda-team-workspace" />
            </div>
          </div>

          <div class="twoCol">
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupDeployOwner">管理员显示昵称</label>
              <input
                id="setupDeployOwner"
                v-model="deployOwnerName"
                type="text"
                class="textInput"
                placeholder="Owner" />
            </div>
            <label class="checkRow" :class="{ disabled: !preflight.r2Available }">
              <input
                v-model="deployEnableR2"
                type="checkbox"
                :disabled="!preflight.r2Available" />
              <span>启用 Cloudflare R2 图片与附件存储</span>
            </label>
          </div>

          <div class="formActions">
            <actionButton variant="secondary" size="medium" :disabled="busy" @click="resetCfPreflight">重新预检</actionButton>
            <button
              type="submit"
              class="brandButton"
              :disabled="busy || !deployWorkspaceName.trim() || !deployWorkerName.trim()">
              <icon-loader-2 v-if="busy" class="spinIcon" :size="15" aria-hidden="true" />
              <span>一键部署并初始化空间</span>
            </button>
          </div>
        </form>

        <p v-if="errorMessage" class="formAlert danger" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ errorMessage }}</span>
        </p>
      </div>

      <!-- 3. 连接已有 Worker / 邀请码 / Bootstrap -->
      <form v-else-if="activeTab === 'connect'" class="panelForm" @submit.prevent="submitConnect">
        <div class="subToggle" role="group" aria-label="在线连接方式">
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: connectMode === 'invite' }"
            @click="connectMode = 'invite'">
            粘贴邀请码
          </button>
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: connectMode === 'token' }"
            @click="connectMode = 'token'">
            成员 Token
          </button>
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: connectMode === 'bootstrap' }"
            @click="connectMode = 'bootstrap'">
            ADMIN_SECRET 初始化
          </button>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupWorkerOrigin">Worker 访问域名（HTTPS）</label>
          <input
            id="setupWorkerOrigin"
            v-model="workerOrigin"
            type="url"
            class="textInput mono"
            placeholder="https://your-workspace.example.com" />
        </div>

        <template v-if="connectMode === 'invite'">
          <div class="twoCol">
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupInviteCode">团队邀请码</label>
              <input
                id="setupInviteCode"
                v-model="inviteCode"
                type="text"
                class="textInput mono"
                autocomplete="off"
                placeholder="粘贴管理员发放的邀请码" />
            </div>
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupInviteNick">我的团队昵称</label>
              <input
                id="setupInviteNick"
                v-model="connectDisplayName"
                type="text"
                class="textInput"
                placeholder="例如：张工" />
            </div>
          </div>
        </template>

        <template v-else-if="connectMode === 'token'">
          <div class="fieldGroup">
            <label class="fieldLabel" for="setupMemberToken">成员 Token</label>
            <input
              id="setupMemberToken"
              v-model="memberToken"
              type="password"
              class="textInput mono"
              autocomplete="off"
              placeholder="粘贴已有成员访问令牌（将加密存入系统钥匙串）" />
          </div>
        </template>

        <template v-else>
          <div class="fieldGroup">
            <label class="fieldLabel" for="setupAdminSecret">ADMIN_SECRET</label>
            <input
              id="setupAdminSecret"
              v-model="adminSecret"
              type="password"
              class="textInput mono"
              autocomplete="off"
              placeholder="部署 apps/workspace 时设置的 ADMIN_SECRET" />
          </div>
          <div class="twoCol">
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupBootWsName">空间名称</label>
              <input
                id="setupBootWsName"
                v-model="bootstrapWorkspaceName"
                type="text"
                class="textInput"
                placeholder="例如：团队协作空间" />
            </div>
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupBootNick">所有者昵称</label>
              <input
                id="setupBootNick"
                v-model="connectDisplayName"
                type="text"
                class="textInput"
                placeholder="Owner" />
            </div>
          </div>
          <label class="checkRow">
            <input v-model="rotateOwnerToken" type="checkbox" />
            <span>若已初始化过，轮换并重签 Owner Token</span>
          </label>
        </template>

        <p v-if="errorMessage" class="formAlert danger" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ errorMessage }}</span>
        </p>

        <div class="formActions">
          <actionButton variant="secondary" size="medium" @click="closeDialog">取消</actionButton>
          <button type="submit" class="inkButton" :disabled="busy || !canSubmitConnect">
            <icon-loader-2 v-if="busy" class="spinIcon" :size="15" aria-hidden="true" />
            <span>连接并进入空间</span>
          </button>
        </div>
      </form>

      <!-- 4. 从便携归档包还原 -->
      <form v-else class="panelForm" @submit.prevent="submitImport">
        <div class="fieldGroup">
          <label class="fieldLabel" for="setupArchiveFile">选择 .codaWorkspace.zip 归档包</label>
          <div class="filePickRow">
            <input
              id="setupArchiveFile"
              type="file"
              accept=".zip,application/zip"
              @change="onSelectZip" />
            <span v-if="archiveFileName" class="fileMeta">{{ archiveFileName }}</span>
          </div>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupImportDir">还原目标本地文件夹</label>
          <div class="pathRow">
            <input
              id="setupImportDir"
              v-model="importDirectory"
              type="text"
              class="textInput"
              placeholder="选择一个空文件夹存放还原后的协作空间" />
            <actionButton
              variant="secondary"
              size="medium"
              :disabled="busy || pickerRef?.selecting"
              @click="pickDirectory('import')">
              <icon-folder-open :size="16" aria-hidden="true" />
              <span>选择目录</span>
            </actionButton>
          </div>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupImportName">覆盖空间名称（可选）</label>
          <input
            id="setupImportName"
            v-model="importNameOverride"
            type="text"
            class="textInput"
            placeholder="留空则沿用归档包内的空间名称" />
        </div>

        <p v-if="errorMessage" class="formAlert danger" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ errorMessage }}</span>
        </p>

        <div class="formActions">
          <actionButton variant="secondary" size="medium" @click="closeDialog">取消</actionButton>
          <button
            type="submit"
            class="inkButton"
            :disabled="busy || !archiveFile || !importDirectory.trim()">
            <icon-loader-2 v-if="busy" class="spinIcon" :size="15" aria-hidden="true" />
            <span>导入归档并进入空间</span>
          </button>
        </div>
      </form>
    </div>

    <workspacePicker ref="pickerRef" hideTrigger />
  </collabModal>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch, type Component } from "vue";
import {
  IconAlertTriangle,
  IconArchive,
  IconCircleCheck,
  IconCloudPlus,
  IconEye,
  IconEyeOff,
  IconFolderOpen,
  IconFolderPlus,
  IconLink,
  IconLoader2,
  IconRocket,
  IconShieldLock,
  IconSparkles,
} from "@tabler/icons-vue";
import { useHost, type WorkspacePickerHandle } from "../host";
import collabModal from "../collab/collabModal.vue";
import {
  cfAbort,
  cfDeploy,
  cfPreflight,
  connectOnlineWorkspace,
  createLocalWorkspace,
  fileToBase64,
  formatWorkspaceError,
  importArchive,
  openLocalWorkspace,
  type CfPreflightResult,
  type WorkspaceSummary,
} from "../collab/api";

export type SetupTab = "local" | "cfManual" | "connect" | "import";

const props = withDefaults(defineProps<{
  modelValue: boolean;
  initialTab?: SetupTab;
}>(), {
  initialTab: "local",
});

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
  connected: [workspaceId: string, workspace?: WorkspaceSummary];
  openFloatingAgent: [];
}>();

const {
  toast,
  startCfDeployGuide,
  components: { actionButton, workspacePicker },
} = useHost();

const tabs: { id: SetupTab; label: string; icon: Component }[] = [
  { id: "local", label: "本地空间", icon: IconFolderPlus },
  { id: "cfManual", label: "CF 一键部署", icon: IconCloudPlus },
  { id: "connect", label: "连接 / 邀请码", icon: IconLink },
  { id: "import", label: "导入归档", icon: IconArchive },
];

const activeTab = ref<SetupTab>(props.initialTab);
const busy = ref(false);
const aiLaunching = ref(false);
const errorMessage = ref("");
const pickerRef = ref<WorkspacePickerHandle>();

// 本地空间
const localAction = ref<"create" | "open">("create");
const localDirectory = ref("");
const localName = ref("");

// CF 手工一键部署
const cfToken = ref("");
const showCfToken = ref(false);
const cfAccountId = ref("");
const preflight = ref<CfPreflightResult | null>(null);
const deployWorkspaceName = ref("团队协作空间");
const deployWorkerName = ref(`coda-ws-${Math.random().toString(36).slice(2, 7)}`);
const deployOwnerName = ref("Owner");
const deployEnableR2 = ref(true);

// 在线连接
const connectMode = ref<"invite" | "token" | "bootstrap">("invite");
const workerOrigin = ref("");
const inviteCode = ref("");
const connectDisplayName = ref("");
const memberToken = ref("");
const adminSecret = ref("");
const bootstrapWorkspaceName = ref("");
const rotateOwnerToken = ref(false);

// 导入归档
const archiveFile = ref<File | null>(null);
const archiveFileName = ref("");
const importDirectory = ref("");
const importNameOverride = ref("");

const canSubmitConnect = computed(() => {
  if (!workerOrigin.value.trim()) return false;
  if (connectMode.value === "invite") return Boolean(inviteCode.value.trim() && connectDisplayName.value.trim());
  if (connectMode.value === "token") return Boolean(memberToken.value.trim());
  return Boolean(adminSecret.value.trim());
});

watch(
  () => props.initialTab,
  tab => {
    activeTab.value = tab;
  },
);

watch(
  () => props.modelValue,
  open => {
    if (open) {
      activeTab.value = props.initialTab;
      errorMessage.value = "";
    } else {
      void abortActiveSession();
    }
  },
);

watch(activeTab, () => {
  errorMessage.value = "";
});

async function abortActiveSession() {
  const sid = preflight.value?.sessionId;
  if (!sid) return;
  preflight.value = null;
  cfToken.value = "";
  try {
    await cfAbort({ sessionId: sid });
  } catch {
    // 清理阶段静默忽略过期会话报错。
  }
}

onBeforeUnmount(() => {
  void abortActiveSession();
});

function onUpdateVisible(val: boolean) {
  emit("update:modelValue", val);
}

function closeDialog() {
  emit("update:modelValue", false);
}

async function pickDirectory(target: "local" | "import") {
  const selected = await pickerRef.value?.chooseDirectory();
  if (!selected) return;
  if (target === "local") {
    localDirectory.value = selected;
    if (!localName.value.trim()) {
      const folderName = selected.split(/[/\\]/).filter(Boolean).at(-1);
      if (folderName) localName.value = folderName;
    }
  } else {
    importDirectory.value = selected;
  }
}

async function launchAiGuide() {
  if (aiLaunching.value) return;
  aiLaunching.value = true;
  try {
    const result = await startCfDeployGuide({
      workspaceName: deployWorkspaceName.value.trim() || undefined,
    });
    closeDialog();
    if (result === "floatingAgent") {
      emit("openFloatingAgent");
      toast.info("请在右侧 Work 浮窗 Agent 中继续 Cloudflare 部署引导，或切回手工一键部署");
    }
  } catch (err) {
    toast.error(formatWorkspaceError(err, "无法启动 AI 部署引导"));
  } finally {
    aiLaunching.value = false;
  }
}

async function submitLocal() {
  if (busy.value) return;
  const dir = localDirectory.value.trim();
  if (!dir) return;
  busy.value = true;
  errorMessage.value = "";
  try {
    const { workspace } = localAction.value === "create"
      ? await createLocalWorkspace({ directory: dir, name: localName.value.trim() || dir.split(/[/\\]/).filter(Boolean).at(-1) || "本地协作空间" })
      : await openLocalWorkspace({ directory: dir });
    toast.success(`已进入空间「${workspace.name}」`);
    closeDialog();
    emit("connected", workspace.workspaceId, workspace);
  } catch (err) {
    errorMessage.value = formatWorkspaceError(err, "无法创建或打开本地空间");
  } finally {
    busy.value = false;
  }
}

async function runCfPreflight() {
  if (busy.value || !cfToken.value.trim()) return;
  busy.value = true;
  errorMessage.value = "";
  try {
    const res = await cfPreflight({
      cfApiToken: cfToken.value.trim(),
      ...(cfAccountId.value.trim() ? { accountId: cfAccountId.value.trim() } : {}),
    });
    preflight.value = res;
    deployEnableR2.value = Boolean(res.r2Available);
    if (!res.ok) {
      errorMessage.value = res.message || "Cloudflare 预检未通过";
    }
  } catch (err) {
    errorMessage.value = formatWorkspaceError(err, "Cloudflare 预检失败");
  } finally {
    busy.value = false;
  }
}

async function resetCfPreflight() {
  await abortActiveSession();
  errorMessage.value = "";
}

async function runCfDeploy() {
  const sid = preflight.value?.sessionId;
  if (busy.value || !sid) return;
  busy.value = true;
  errorMessage.value = "";
  try {
    const res = await cfDeploy({
      sessionId: sid,
      workspaceName: deployWorkspaceName.value.trim(),
      workerName: deployWorkerName.value.trim().toLowerCase(),
      enableR2: deployEnableR2.value && Boolean(preflight.value?.r2Available),
      ...(deployOwnerName.value.trim() ? { ownerDisplayName: deployOwnerName.value.trim() } : {}),
    });
    preflight.value = null;
    cfToken.value = "";
    toast.success(`Worker 部署成功：${res.workerOrigin || res.workerUrl || res.workerName}`);
    closeDialog();
    emit("connected", res.workspaceId);
  } catch (err) {
    errorMessage.value = formatWorkspaceError(err, "Worker 部署失败，请检查权限或域名配置");
  } finally {
    busy.value = false;
  }
}

async function submitConnect() {
  if (busy.value || !canSubmitConnect.value) return;
  busy.value = true;
  errorMessage.value = "";
  try {
    const origin = workerOrigin.value.trim().replace(/\/+$/, "");
    const payload = connectMode.value === "invite"
      ? {
          workerOrigin: origin,
          mode: "invite" as const,
          inviteCode: inviteCode.value.trim(),
          displayName: connectDisplayName.value.trim(),
        }
      : connectMode.value === "token"
        ? {
            workerOrigin: origin,
            mode: "token" as const,
            memberToken: memberToken.value.trim(),
          }
        : {
            workerOrigin: origin,
            mode: "bootstrap" as const,
            adminSecret: adminSecret.value.trim(),
            ...(bootstrapWorkspaceName.value.trim() ? { workspaceName: bootstrapWorkspaceName.value.trim() } : {}),
            ...(connectDisplayName.value.trim() ? { displayName: connectDisplayName.value.trim() } : {}),
            ...(rotateOwnerToken.value ? { rotateOwnerToken: true } : {}),
          };

    const { workspace } = await connectOnlineWorkspace(payload);
    adminSecret.value = "";
    memberToken.value = "";
    inviteCode.value = "";
    toast.success(`已连接在线空间「${workspace.name}」`);
    closeDialog();
    emit("connected", workspace.workspaceId, workspace);
  } catch (err) {
    errorMessage.value = formatWorkspaceError(err, "连接在线协作空间失败");
  } finally {
    busy.value = false;
  }
}

function onSelectZip(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0] ?? null;
  archiveFile.value = file;
  archiveFileName.value = file?.name ?? "";
}

async function submitImport() {
  if (busy.value || !archiveFile.value || !importDirectory.value.trim()) return;
  busy.value = true;
  errorMessage.value = "";
  try {
    const zipBase64 = await fileToBase64(archiveFile.value);
    const res = await importArchive({
      directory: importDirectory.value.trim(),
      ...(importNameOverride.value.trim() ? { name: importNameOverride.value.trim() } : {}),
      zipBase64,
    });
    if (!res.workspace?.workspaceId) {
      throw new Error("归档导入成功但未返回空间标识");
    }
    toast.success(`已还原协作空间「${res.workspace.name}」`);
    closeDialog();
    emit("connected", res.workspace.workspaceId, res.workspace);
  } catch (err) {
    errorMessage.value = formatWorkspaceError(err, "归档包导入失败");
  } finally {
    busy.value = false;
  }
}
</script>

<style scoped lang="scss">
.setupBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.aiGuideCard {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace16);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBrandTint);
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent);

  .aiGuideInfo {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    min-width: 0;
  }

  .aiGuideTitleRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .brandIcon {
    color: var(--uiBrand);
    flex-shrink: 0;
  }

  .aiGuideTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
    line-height: var(--uiLineTitleSm);
  }

  .aiGuideDesc {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}

.tabBar {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4);
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
}

.tabButton {
  display: inline-flex;
  flex: 1 1 0;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace6);
  min-width: 112px;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-weight: 600;
    box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.panelForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.subToggle {
  display: inline-flex;
  align-self: flex-start;
  gap: var(--uiSpace2);
  padding: var(--uiSpace2);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
}

.subToggleBtn {
  height: 28px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;

  &.active {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    box-shadow: var(--uiShadowNode);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
  line-height: var(--uiLineLabel);
}

.pathRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.twoCol {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--uiSpace12);
  align-items: end;
}

.textInput {
  box-sizing: border-box;
  width: 100%;
  height: 36px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl, var(--uiRadiusSm));
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font: inherit;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard);

  &.mono {
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
  }

  &::placeholder {
    color: var(--uiTextTertiary);
  }

  &:hover:not(:focus, :disabled) {
    background: var(--uiFillStrong);
  }

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
  }

  &:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
}

.iconGhostBtn {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 36px;
  height: 36px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusControl, var(--uiRadiusSm));
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.infoNote {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  svg {
    flex-shrink: 0;
    margin-top: 1px;
    color: var(--uiInfoIcon);
  }
}

.preflightBox {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);

  &.ok {
    background: var(--uiSuccessTint);
    color: var(--uiSuccessText);
  }

  &.fail {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }

  .preflightHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    font-size: var(--uiFontBodySm);
    font-weight: 600;
  }

  .preflightMeta {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace12);
    font-size: var(--uiFontLabel);
  }
}

.deployStep {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.checkRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  height: 36px;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  input[type="checkbox"] {
    width: 16px;
    height: 16px;
    accent-color: var(--uiBrand);
  }

  &.disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
}

.filePickRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  padding: var(--uiSpace10, 10px) var(--uiSpace12);
  border-radius: var(--uiRadiusControl, var(--uiRadiusSm));
  background: var(--uiFillDefault);

  input[type="file"] {
    font-size: var(--uiFontLabel);
    color: var(--uiTextSecondary);
  }

  .fileMeta {
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.formAlert {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  margin: 0;
  padding: var(--uiSpace10, 10px) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  &.danger {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }
}

.formActions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);
}

.inkButton,
.brandButton {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace6);
  height: 32px;
  padding: 0 var(--uiSpace16);
  border: 0;
  border-radius: var(--uiRadiusFull);
  font: inherit;
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

  &:active:not(:disabled) {
    transform: scale(0.97);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.inkButton {
  background: var(--uiInkFill, var(--uiTextPrimary));
  color: var(--uiTextOnInk, var(--uiBgCanvas));

  &:hover:not(:disabled) {
    background: var(--uiInkFillHover, var(--uiTextPrimary));
  }

  &:focus-visible {
    outline: none;
    background: var(--uiInkFillPressed, var(--uiTextPrimary));
  }
}

.brandButton {
  background: var(--uiBrandFill);
  color: var(--uiTextOnBrand);
  box-shadow: var(--uiBrandRim, 0 0 0 0 transparent);

  &:hover:not(:disabled) {
    background: var(--uiBrandFillHover);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandFillPressed);
  }
}

.spinIcon {
  animation: setupSpin 0.9s linear infinite;
}

@keyframes setupSpin {
  to { transform: rotate(360deg); }
}

@media (max-width: 640px) {
  .aiGuideCard {
    flex-direction: column;
    align-items: stretch;
  }

  .twoCol {
    grid-template-columns: 1fr;
  }
}
</style>

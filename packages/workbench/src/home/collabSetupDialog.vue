<template>
  <collabModal
    :modelValue="modelValue"
    title="新建或接入协作空间"
    width="660px"
    @update:modelValue="onUpdateVisible">
    <div class="setupBody">
      <section class="aiGuideCard" aria-label="AI 一步步引导部署">
        <div class="aiGuideInfo">
          <div class="aiGuideTitleRow">
            <icon-sparkles :size="18" class="brandIcon" aria-hidden="true" />
            <h3 class="aiGuideTitle">新手推荐：让 AI 向导一步步带你建免费云空间</h3>
          </div>
          <p class="aiGuideDesc">
            适合需要多人共享、发公开阅读链接或收集在线问卷的团队。零命令行，自动建好 Cloudflare 免费数据库并初始化；密钥只在本机核验，不发给 AI。
          </p>
        </div>
        <actionButton
          variant="brand"
          size="medium"
          :loading="aiLaunching"
          @click="launchAiGuide">
          <icon-rocket :size="16" aria-hidden="true" />
          <span>启动 AI 向导</span>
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
        <p class="sceneTip">
          数据完全存在你自己电脑的文件夹里，无需注册任何云账号，选个目录就能立刻记文档、待办与知识库。
        </p>

        <div class="subToggle" role="group" aria-label="本地空间操作模式">
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: localAction === 'create' }"
            @click="localAction = 'create'">
            新建本机空间
          </button>
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: localAction === 'open' }"
            @click="localAction = 'open'">
            打开已有空间目录
          </button>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupLocalDir">电脑上的存放文件夹</label>
          <div class="pathRow">
            <input
              id="setupLocalDir"
              v-model="localDirectory"
              type="text"
              class="textInput"
              placeholder="点击右侧按钮选择一个空文件夹（或已有的协作空间文件夹）"
              autocomplete="off" />
            <actionButton
              variant="secondary"
              size="medium"
              :disabled="busy || pickerRef?.selecting"
              @click="pickDirectory('local')">
              <icon-folder-open :size="16" aria-hidden="true" />
              <span>选择文件夹</span>
            </actionButton>
          </div>
        </div>

        <div v-if="localAction === 'create'" class="fieldGroup">
          <label class="fieldLabel" for="setupLocalName">给空间起个名字</label>
          <input
            id="setupLocalName"
            v-model="localName"
            type="text"
            class="textInput"
            maxlength="80"
            placeholder="例如：个人工作笔记与待办" />
        </div>

        <p v-if="errorMessage" class="formAlert danger" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ errorMessage }}</span>
        </p>

        <div class="formActions">
          <actionButton variant="secondary" size="medium" @click="closeDialog">取消</actionButton>
          <actionButton
            nativeType="submit"
            variant="ink"
            size="medium"
            :loading="busy"
            :disabled="busy || !localDirectory.trim()">
            <span>{{ localAction === "create" ? "创建并进入空间" : "打开并进入空间" }}</span>
          </actionButton>
        </div>
      </form>

      <!-- 2. Cloudflare 表单向导一键部署（通道 2） -->
      <div v-else-if="activeTab === 'cfManual'" class="panelForm">
        <div v-if="!preflight?.sessionId" class="guideCard">
          <div class="guideHeadRow">
            <icon-shield-lock :size="16" class="guideHeadIcon" aria-hidden="true" />
            <span class="guideHeadTitle">第 1 步：花 1 分钟拿一个 Cloudflare API 令牌</span>
          </div>

          <ol class="stepList">
            <li>
              点此打开
              <a
                class="inlineLink"
                href="https://dash.cloudflare.com/profile/api-tokens"
                target="_blank"
                rel="noopener noreferrer">
                Cloudflare API 令牌页
                <icon-external-link :size="12" aria-hidden="true" />
              </a>
              ，认准页面<strong>上方</strong>的<strong>「创建令牌 (Create Token)」</strong>（切勿用下方的 Global API Key 全局密钥）。
            </li>
            <li>
              拉到最底部点<strong>「创建自定义令牌 (Create Custom Token) → 开始使用」</strong>（别选默认 Workers 模板，它会漏掉数据库权限），添加以下权限：
              <div class="permBadges">
                <span class="permChip">账户 · Workers 脚本：<strong>编辑 (Edit)</strong></span>
                <span class="permChip">账户 · D1：<strong>编辑 (Edit)</strong></span>
                <span class="permChip read">账户 · 账户设置：<strong>读取 (Read)</strong></span>
                <span class="permChip opt">账户 · Workers R2 存储：<strong>编辑</strong>（传图片附件才需）</span>
              </div>
            </li>
            <li>点底部「继续以显示摘要 → 创建令牌」，复制生成的那串约 40 位字符粘贴到下方（仅暂存本机内存，关窗即毁）。</li>
          </ol>
        </div>

        <div v-if="!preflight?.sessionId" class="fieldGroup">
          <label class="fieldLabel" for="setupCfToken">粘贴 API 令牌（API Token）</label>
          <div class="pathRow">
            <input
              id="setupCfToken"
              v-model="cfToken"
              :type="showCfToken ? 'text' : 'password'"
              class="textInput mono"
              autocomplete="off"
              spellcheck="false"
              placeholder="粘贴刚生成的约 40 位 API 令牌字符串"
              :disabled="busy"
              @keydown.enter.prevent="runCfPreflight" />
            <button
              type="button"
              class="iconGhostBtn"
              :aria-label="showCfToken ? '隐藏令牌' : '显示令牌'"
              @click="showCfToken = !showCfToken">
              <component :is="showCfToken ? IconEyeOff : IconEye" :size="16" aria-hidden="true" />
            </button>
          </div>
          <p v-if="cfTokenFormatHint" class="formAlert warning" role="status">
            <icon-alert-triangle :size="15" aria-hidden="true" />
            <span>{{ cfTokenFormatHint }}</span>
          </p>
        </div>

        <div v-if="!preflight?.sessionId" class="advancedArea">
          <button
            type="button"
            class="advancedToggle"
            :aria-expanded="showCfAdvanced"
            @click="showCfAdvanced = !showCfAdvanced">
            <span>{{ showCfAdvanced ? "收起多账号选项" : "我有多个 Cloudflare 账号（可选填 Account ID，单账号留空即可）" }}</span>
          </button>
          <div v-if="showCfAdvanced" class="fieldGroup">
            <label class="fieldLabel" for="setupCfAccount">指定 Account ID（留空自动识别）</label>
            <input
              id="setupCfAccount"
              v-model="cfAccountId"
              type="text"
              class="textInput mono"
              autocomplete="off"
              placeholder="单账号请直接留空"
              :disabled="busy" />
          </div>
        </div>

        <div v-if="!preflight?.sessionId" class="formActions">
          <actionButton variant="secondary" size="medium" @click="closeDialog">取消</actionButton>
          <actionButton
            variant="ink"
            size="medium"
            :loading="busy"
            :disabled="busy || !cfToken.trim() || Boolean(cfTokenBlocking)"
            @click="runCfPreflight">
            <span>检查令牌并下一步</span>
          </actionButton>
        </div>

        <div v-if="preflight" class="preflightBox" :class="preflight.ok ? 'ok' : 'fail'">
          <div class="preflightHead">
            <component :is="preflight.ok ? IconCircleCheck : IconAlertTriangle" :size="16" aria-hidden="true" />
            <span>{{ preflight.ok ? "第 1 步通过：Cloudflare 账号与权限已就绪" : (preflight.message || "权限检查未通过") }}</span>
          </div>
          <div class="preflightMeta">
            <span v-if="preflight.accountName">账户：{{ preflight.accountName }}</span>
            <span>默认后缀：{{ preflight.subdomainReady ? `${resolvedSubdomain}.workers.dev` : "尚未激活" }}</span>
            <span>图片附件 (R2)：{{ preflight.r2Available ? "可用" : "未开通（自动用免费纯文字模式）" }}</span>
          </div>
          <div v-if="!preflight.ok && preflight.errorCode === 'CF_SUBDOMAIN_NOT_REGISTERED'" class="preflightActionRow">
            <a
              class="inlineLink"
              href="https://dash.cloudflare.com/?to=/:account/workers-and-pages"
              target="_blank"
              rel="noopener noreferrer">
              前往 Cloudflare 激活免费 workers.dev 子域
              <icon-external-link :size="13" aria-hidden="true" />
            </a>
          </div>
        </div>

        <form v-if="preflight?.sessionId" class="deployStep" @submit.prevent="runCfDeploy">
          <p class="stepHeading">第 2 步：给你的云端空间起个名字并一键部署</p>
          <div class="twoCol">
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupDeployWsName">协作空间名称</label>
              <input
                id="setupDeployWsName"
                v-model="deployWorkspaceName"
                type="text"
                class="textInput"
                placeholder="例如：产品研发团队空间"
                @input="onWorkspaceNameInput" />
            </div>
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupDeployWorkerName">网址英文前缀（小写字母/数字/短横线）</label>
              <input
                id="setupDeployWorkerName"
                v-model="deployWorkerName"
                type="text"
                class="textInput mono"
                placeholder="coda-team-workspace"
                @input="workerNameManuallyEdited = true" />
            </div>
          </div>

          <p class="previewUrlRow">
            <span>预计生成空间网址：</span>
            <code>https://{{ normalizedWorkerPreview }}.{{ resolvedSubdomain }}.workers.dev</code>
          </p>

          <div class="twoCol">
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupDeployOwner">你在空间里的昵称</label>
              <input
                id="setupDeployOwner"
                v-model="deployOwnerName"
                type="text"
                class="textInput"
                placeholder="例如：管理员" />
            </div>
            <label class="checkRow" :class="{ disabled: !preflight.r2Available }">
              <input
                v-model="deployEnableR2"
                type="checkbox"
                :disabled="!preflight.r2Available" />
              <span>开启图片与文件附件上传（R2 存储）</span>
            </label>
          </div>

          <p v-if="busy" class="deployWaitHint" role="status">
            <icon-loader-2 class="spinIcon" :size="14" aria-hidden="true" />
            <span>正在自动创建云数据库、上传服务并等待全球节点生效（首次约需 10–25 秒，请勿关闭窗口）…</span>
          </p>

          <div class="formActions">
            <actionButton variant="secondary" size="medium" :disabled="busy" @click="resetCfPreflight">换一个令牌</actionButton>
            <actionButton
              nativeType="submit"
              variant="brand"
              size="medium"
              :loading="busy"
              :disabled="busy || !deployWorkspaceName.trim() || !isValidPreviewSlug">
              <span>一键创建并进入空间</span>
            </actionButton>
          </div>
        </form>

        <p v-if="errorMessage && preflight?.ok !== false" class="formAlert danger" role="alert">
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
            我有团队邀请码
          </button>
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: connectMode === 'token' }"
            @click="connectMode = 'token'">
            已有成员令牌
          </button>
          <button
            type="button"
            class="subToggleBtn"
            :class="{ active: connectMode === 'bootstrap' }"
            @click="connectMode = 'bootstrap'">
            命令行自建初始化
          </button>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupWorkerOrigin">团队空间网址（以 https:// 开头）</label>
          <input
            id="setupWorkerOrigin"
            v-model="workerOrigin"
            type="url"
            class="textInput mono"
            placeholder="例如：https://team.example.com 或 https://xxx.workers.dev" />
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
                placeholder="粘贴管理员发给你的邀请码" />
            </div>
            <div class="fieldGroup">
              <label class="fieldLabel" for="setupInviteNick">你的显示昵称</label>
              <input
                id="setupInviteNick"
                v-model="connectDisplayName"
                type="text"
                class="textInput"
                placeholder="例如：小王" />
            </div>
          </div>
        </template>

        <template v-else-if="connectMode === 'token'">
          <div class="fieldGroup">
            <label class="fieldLabel" for="setupMemberToken">成员访问令牌</label>
            <input
              id="setupMemberToken"
              v-model="memberToken"
              type="password"
              class="textInput mono"
              autocomplete="off"
              placeholder="粘贴已有成员令牌（将安全存入系统钥匙串）" />
          </div>
        </template>

        <template v-else>
          <div class="fieldGroup">
            <label class="fieldLabel" for="setupAdminSecret">ADMIN_SECRET（手动部署 Worker 时配置的管理员密钥）</label>
            <input
              id="setupAdminSecret"
              v-model="adminSecret"
              type="password"
              class="textInput mono"
              autocomplete="off"
              placeholder="粘贴手动部署时设置的 ADMIN_SECRET" />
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
              <label class="fieldLabel" for="setupBootNick">管理员昵称</label>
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
            <span>若该空间之前已初始化过，重新签发本机管理员凭证</span>
          </label>
        </template>

        <p v-if="errorMessage" class="formAlert danger" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ errorMessage }}</span>
        </p>

        <div class="formActions">
          <actionButton variant="secondary" size="medium" @click="closeDialog">取消</actionButton>
          <actionButton
            nativeType="submit"
            variant="ink"
            size="medium"
            :loading="busy"
            :disabled="busy || !canSubmitConnect">
            <span>连接并进入空间</span>
          </actionButton>
        </div>
      </form>

      <!-- 4. 从便携归档包还原 -->
      <form v-else class="panelForm" @submit.prevent="submitImport">
        <p class="sceneTip">
          从之前导出的 <code>.codaWorkspace.zip</code> 备份包还原成一个新的本机协作空间。
        </p>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupArchiveFile">选择备份压缩包（.codaWorkspace.zip）</label>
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
          <label class="fieldLabel" for="setupImportDir">还原到哪个空文件夹</label>
          <div class="pathRow">
            <input
              id="setupImportDir"
              v-model="importDirectory"
              type="text"
              class="textInput"
              placeholder="点击右侧选择一个空文件夹存放还原后的空间" />
            <actionButton
              variant="secondary"
              size="medium"
              :disabled="busy || pickerRef?.selecting"
              @click="pickDirectory('import')">
              <icon-folder-open :size="16" aria-hidden="true" />
              <span>选择文件夹</span>
            </actionButton>
          </div>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" for="setupImportName">空间新名称（可选，留空沿用原名）</label>
          <input
            id="setupImportName"
            v-model="importNameOverride"
            type="text"
            class="textInput"
            placeholder="留空则保持备份包内的原空间名称" />
        </div>

        <p v-if="errorMessage" class="formAlert danger" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ errorMessage }}</span>
        </p>

        <div class="formActions">
          <actionButton variant="secondary" size="medium" @click="closeDialog">取消</actionButton>
          <actionButton
            nativeType="submit"
            variant="ink"
            size="medium"
            :loading="busy"
            :disabled="busy || !archiveFile || !importDirectory.trim()">
            <span>还原并进入空间</span>
          </actionButton>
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
  IconExternalLink,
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
  workspace,
  toast,
  startCfDeployGuide,
  components: { actionButton, workspacePicker },
} = useHost();

const tabs: { id: SetupTab; label: string; icon: Component }[] = [
  { id: "local", label: "本机空间", icon: IconFolderPlus },
  { id: "cfManual", label: "一键建云空间", icon: IconCloudPlus },
  { id: "connect", label: "加入团队空间", icon: IconLink },
  { id: "import", label: "导入备份", icon: IconArchive },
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

// CF 一键建云空间
const randomSuffix = Math.random().toString(36).slice(2, 6);
const cfToken = ref("");
const showCfToken = ref(false);
const showCfAdvanced = ref(false);
const cfAccountId = ref("");
const preflight = ref<CfPreflightResult | null>(null);
const deployWorkspaceName = ref("团队协作空间");
const deployWorkerName = ref(`coda-ws-${randomSuffix}`);
const workerNameManuallyEdited = ref(false);
const deployOwnerName = ref("管理员");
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

const cfTokenBlocking = computed(() => {
  const trimmed = cfToken.value.trim();
  if (!trimmed) return "";
  if (/^https?:\/\//i.test(trimmed) || trimmed.includes("@")) {
    return "这里需要粘贴 Cloudflare 生成的约 40 位 API 令牌字符串，而不是网址或邮箱。";
  }
  if (/^[0-9a-f]{37}$/i.test(trimmed)) {
    return "这是 37 位的「Global API Key（全局 API 密钥）」，请改用页面上方「创建令牌 (Create Token)」生成的 API 令牌。";
  }
  return "";
});

const cfTokenFormatHint = computed(() => {
  if (cfTokenBlocking.value) return cfTokenBlocking.value;
  const trimmed = cfToken.value.trim();
  if (trimmed && trimmed.length < 16) {
    return "令牌长度偏短，请确认是否完整复制了整串字符。";
  }
  return "";
});

const resolvedSubdomain = computed(() =>
  preflight.value?.workersSubdomain || preflight.value?.subdomain || "你的子域",
);

const normalizedWorkerPreview = computed(() =>
  deployWorkerName.value.trim().toLowerCase() || `coda-ws-${randomSuffix}`,
);

const isValidPreviewSlug = computed(() =>
  /^[a-z0-9][a-z0-9-]{1,52}[a-z0-9]$/.test(deployWorkerName.value.trim().toLowerCase()),
);

const canSubmitConnect = computed(() => {
  if (!workerOrigin.value.trim()) return false;
  if (connectMode.value === "invite") return Boolean(inviteCode.value.trim() && connectDisplayName.value.trim());
  if (connectMode.value === "token") return Boolean(memberToken.value.trim());
  return Boolean(adminSecret.value.trim());
});

function deriveSlugFromName(name: string): string {
  const ascii = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48)
    .replace(/-+$/g, "");
  return ascii.length >= 3 ? ascii : `coda-ws-${randomSuffix}`;
}

function onWorkspaceNameInput() {
  if (!workerNameManuallyEdited.value) {
    deployWorkerName.value = deriveSlugFromName(deployWorkspaceName.value);
  }
}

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
  cfToken.value = "";
  showCfToken.value = false;
  if (!sid) return;
  preflight.value = null;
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
    const customName = deployWorkspaceName.value.trim();
    const result = await startCfDeployGuide({
      workspaceName: customName && customName !== "团队协作空间" ? customName : undefined,
    });
    if (result === "floatingAgent") {
      activeTab.value = "cfManual";
      if (workspace.project) {
        emit("openFloatingAgent");
        toast.info("已切换到「一键建云空间」并打开右侧浮窗，可对话或按下方步骤一键部署");
      } else {
        toast.info("独立版 Work 已为你切换到「一键建云空间」，按步骤粘贴令牌即可一键部署");
      }
      return;
    }
    closeDialog();
  } catch (err) {
    toast.error(formatWorkspaceError(err, "无法启动 AI 部署向导"));
  } finally {
    aiLaunching.value = false;
  }
}

function stripPathQuotes(raw: string): string {
  const trimmed = raw.trim();
  if (
    trimmed.length >= 2 &&
    ((trimmed.startsWith('"') && trimmed.endsWith('"')) ||
      (trimmed.startsWith("'") && trimmed.endsWith("'")))
  ) {
    return trimmed.slice(1, -1).trim();
  }
  return trimmed;
}

async function submitLocal() {
  if (busy.value) return;
  const dir = stripPathQuotes(localDirectory.value);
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
    errorMessage.value = formatWorkspaceError(err, "无法创建或打开本机空间");
  } finally {
    busy.value = false;
  }
}

async function runCfPreflight() {
  if (busy.value || !cfToken.value.trim() || cfTokenBlocking.value) return;
  busy.value = true;
  errorMessage.value = "";
  try {
    const res = await cfPreflight({
      cfApiToken: cfToken.value.trim(),
      ...(cfAccountId.value.trim() ? { accountId: cfAccountId.value.trim() } : {}),
    });
    preflight.value = res;
    deployEnableR2.value = Boolean(res.r2Available);
    if (res.ok && res.sessionId) {
      cfToken.value = "";
      showCfToken.value = false;
    }
    if (!res.ok) {
      errorMessage.value = res.message || "Cloudflare 权限检查未通过";
    }
  } catch (err) {
    errorMessage.value = formatWorkspaceError(err, "Cloudflare 权限检查失败");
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
  if (busy.value || !sid || !isValidPreviewSlug.value) return;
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
    showCfToken.value = false;
    toast.success(`云端空间创建成功：${res.workerOrigin || res.workerUrl || res.workerName}`);
    closeDialog();
    emit("connected", res.workspaceId);
  } catch (err) {
    // 后端 cfDeploy 一次性消费并擦除内存态 sessionId，失败后退回第 1 步并保留已填空间名与英文前缀，方便开启代理或补齐权限后直接重试。
    preflight.value = null;
    workerNameManuallyEdited.value = true;
    errorMessage.value = formatWorkspaceError(err, "云端空间部署未完成，请按提示检查后重新验证令牌并部署");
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
  const dir = stripPathQuotes(importDirectory.value);
  if (busy.value || !archiveFile.value || !dir) return;
  busy.value = true;
  errorMessage.value = "";
  try {
    const zipBase64 = await fileToBase64(archiveFile.value);
    const res = await importArchive({
      directory: dir,
      ...(importNameOverride.value.trim() ? { name: importNameOverride.value.trim() } : {}),
      zipBase64,
    });
    if (!res.workspace?.workspaceId) {
      throw new Error("备份还原成功但未返回空间标识");
    }
    toast.success(`已还原协作空间「${res.workspace.name}」`);
    closeDialog();
    emit("connected", res.workspace.workspaceId, res.workspace);
  } catch (err) {
    errorMessage.value = formatWorkspaceError(err, "备份压缩包还原失败");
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
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: var(--uiSpace2);
  padding: var(--uiSpace2);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
}

.tabButton {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace6);
  height: 28px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) {
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-weight: 600;
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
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

.sceneTip {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.guideCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .guideHeadRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);

    .guideHeadIcon {
      flex-shrink: 0;
      color: var(--uiBrand);
    }

    .guideHeadTitle {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 600;
    }
  }

  .stepList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin: 0;
    padding-left: var(--uiSpace20);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: 1.55;

    strong {
      color: var(--uiTextPrimary);
      font-weight: 600;
    }
  }

  .permBadges {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
    margin-top: var(--uiSpace4);

    .permChip {
      padding: 2px var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgElevated);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontCaption);

      strong {
        color: var(--uiBrandText);
      }

      &.read strong {
        color: var(--uiInfoText);
      }

      &.opt {
        opacity: 0.85;
      }
    }
  }
}

.inlineLink {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 0 var(--uiSpace4);
  border-radius: var(--uiRadiusSm);
  color: var(--uiBrandText);
  font-weight: 500;
  text-decoration: none;

  &:hover {
    text-decoration: underline;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.advancedArea {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);

  .advancedToggle {
    align-self: flex-start;
    padding: var(--uiSpace2) var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextTertiary);
    font: inherit;
    font-size: var(--uiFontLabel);
    cursor: pointer;

    &:hover {
      color: var(--uiTextPrimary);
      text-decoration: underline;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }
  }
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
  height: 26px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) {
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-weight: 600;
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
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
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl);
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
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.iconGhostBtn {
  display: grid;
  place-items: center;
  flex-shrink: 0;
  width: 32px;
  height: 32px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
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

  .preflightActionRow {
    margin-top: var(--uiSpace2);
    font-size: var(--uiFontLabel);
  }
}

.deployStep {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .stepHeading {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;
  }

  .previewUrlRow {
    margin: 0;
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    word-break: break-all;

    code {
      color: var(--uiTextPrimary);
      font-family: var(--uiFontMono);
    }
  }

  .deployWaitHint {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    margin: 0;
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-size: var(--uiFontLabel);

    .spinIcon {
      flex-shrink: 0;
      animation: setupSpin 1s linear infinite;
    }
  }
}

.checkRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  height: 32px;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  input[type="checkbox"] {
    width: 16px;
    height: 16px;
    accent-color: var(--uiAccent);
  }

  &.disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.filePickRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusControl);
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
  align-items: flex-start;
  gap: var(--uiSpace8);
  margin: 0;
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  svg {
    flex-shrink: 0;
    margin-top: 1px;
  }

  &.danger {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);

    svg {
      color: var(--uiDangerIcon);
    }
  }

  &.warning {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);

    svg {
      color: var(--uiWarningIcon);
    }
  }
}

.formActions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: var(--uiSpace8);
  margin-top: var(--uiSpace4);
}

@keyframes setupSpin {
  to {
    transform: rotate(360deg);
  }
}

@media (max-width: 640px) {
  .aiGuideCard {
    flex-direction: column;
    align-items: stretch;
  }

  .tabBar {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    border-radius: var(--uiRadiusMd);
  }

  .twoCol {
    grid-template-columns: 1fr;
  }
}
</style>

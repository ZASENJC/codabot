<template>
  <section class="cfDeployCard" :data-status="tool.status" @keydown.stop @keyup.stop>
    <header class="cardHeader">
      <icon-cloud class="cardIcon" :size="16" aria-hidden="true" />
      <span class="cardTitle">{{ headerTitle }}</span>
      <span class="cardState" role="status">{{ statusLabel }}</span>
    </header>

    <template v-if="isPreflight">
      <template v-if="isWaitingForToken">
        <div class="securityNotice">
          <icon-shield-lock :size="15" aria-hidden="true" />
          <span>密钥仅在你自己电脑的内存里核验一次，绝不发给 AI、不存进聊天记录，部署完自动销毁。</span>
        </div>

        <div class="guideBox">
          <button
            type="button"
            class="guideToggle"
            :aria-expanded="guideExpanded"
            @click="guideExpanded = !guideExpanded">
            <span class="guideToggleTitle">新手 3 步拿到 Cloudflare API 令牌（约 1 分钟）</span>
            <component :is="guideExpanded ? IconChevronUp : IconChevronDown" :size="15" aria-hidden="true" />
          </button>

          <div v-if="guideExpanded" class="guideBody">
            <div class="stepItem">
              <span class="stepNum">1</span>
              <div class="stepContent">
                <p class="stepText">
                  点下方按钮打开 Cloudflare 令牌页，认准页面<strong>上方</strong>的
                  <strong>「创建令牌 (Create Token)」</strong>——<strong>不要</strong>点下方的「Global API Key（全局 API 密钥）」。
                </p>
                <div class="guideLinks">
                  <a
                    class="guideLinkPill"
                    href="https://dash.cloudflare.com/profile/api-tokens"
                    target="_blank"
                    rel="noopener noreferrer">
                    <span>打开 Cloudflare API 令牌页</span>
                    <icon-external-link :size="13" aria-hidden="true" />
                  </a>
                </div>
              </div>
            </div>

            <div class="stepItem">
              <span class="stepNum">2</span>
              <div class="stepContent">
                <p class="stepText">
                  拉到页面最底部点 <strong>「创建自定义令牌 (Create Custom Token) → 开始使用」</strong>（别选默认 Workers 模板，它会漏掉数据库权限且要求绑定域名），在「权限 (Permissions)」里配齐这几行：
                </p>
                <ul class="permChecklist" aria-label="所需 Cloudflare API 令牌权限">
                  <li>
                    <span class="permScope">账户 (Account) · Workers 脚本 (Workers Scripts)</span>
                    <span class="permLevel edit">编辑 (Edit)</span>
                  </li>
                  <li>
                    <span class="permScope">账户 (Account) · D1</span>
                    <span class="permLevel edit">编辑 (Edit)</span>
                  </li>
                  <li>
                    <span class="permScope">账户 (Account) · 账户设置 (Account Settings)</span>
                    <span class="permLevel read">读取 (Read)</span>
                  </li>
                  <li class="optional">
                    <span class="permScope">账户 (Account) · Workers R2 存储 (Workers R2 Storage)</span>
                    <span class="permLevel edit">编辑 · 传图片附件才需</span>
                  </li>
                </ul>
              </div>
            </div>

            <div class="stepItem">
              <span class="stepNum">3</span>
              <div class="stepContent">
                <p class="stepText">
                  名称随便填（如 <code>Coda</code>），点底部<strong>「继续以显示摘要 → 创建令牌」</strong>，复制生成的那串约 40 位字符粘贴到下方。
                </p>
              </div>
            </div>
          </div>
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" :for="tokenInputId">粘贴 API 令牌（API Token）</label>
          <div class="inputRow">
            <input
              :id="tokenInputId"
              v-model="cfApiToken"
              :type="showToken ? 'text' : 'password'"
              class="fieldInput mono"
              autocomplete="off"
              spellcheck="false"
              placeholder="粘贴刚创建的约 40 位 API 令牌字符串"
              :disabled="submitting"
              @keydown.enter.prevent="submitPreflight" />
            <button
              type="button"
              class="eyeBtn"
              :aria-label="showToken ? '隐藏令牌' : '显示令牌检查是否粘对'"
              :title="showToken ? '隐藏令牌' : '显示令牌'"
              @click="showToken = !showToken">
              <component :is="showToken ? IconEyeOff : IconEye" :size="15" aria-hidden="true" />
            </button>
          </div>
          <p v-if="tokenFormatHint" class="formatWarn" role="status">
            <icon-alert-triangle :size="14" aria-hidden="true" />
            <span>{{ tokenFormatHint }}</span>
          </p>
        </div>

        <div class="advancedWrap">
          <button
            type="button"
            class="advancedToggle"
            :aria-expanded="showAdvancedAccount"
            @click="showAdvancedAccount = !showAdvancedAccount">
            <span>{{ showAdvancedAccount ? "收起多账号选项" : "我有多个 Cloudflare 账号（可选指定 Account ID，一般留空即可）" }}</span>
          </button>
          <div v-if="showAdvancedAccount" class="fieldGroup">
            <label class="fieldLabel" :for="accountInputId">指定 Account ID（留空自动识别）</label>
            <input
              :id="accountInputId"
              v-model="accountIdInput"
              type="text"
              class="fieldInput mono"
              autocomplete="off"
              spellcheck="false"
              placeholder="单账号用户请直接留空"
              :disabled="submitting"
              @keydown.enter.prevent="submitPreflight" />
          </div>
        </div>

        <div v-if="preflightFailure" class="preflightAlert" role="alert">
          <div class="alertHead">
            <icon-alert-triangle :size="15" aria-hidden="true" />
            <p class="alertMessage">{{ preflightFailure.message }}</p>
          </div>
          <div v-if="preflightFailure.errorCode === 'CF_SUBDOMAIN_NOT_REGISTERED'" class="subdomainGuide">
            <p>首次使用 Cloudflare Workers 时，只需点下方打开「Workers 和 Pages」，按页面右侧提示免费起一个 <code>*.workers.dev</code> 子域名，保存后直接点下方「重试检查」即可：</p>
            <a
              class="guideLinkPill"
              href="https://dash.cloudflare.com/?to=/:account/workers-and-pages"
              target="_blank"
              rel="noopener noreferrer">
              <span>前往激活免费 workers.dev 子域</span>
              <icon-external-link :size="13" aria-hidden="true" />
            </a>
          </div>
          <div
            v-else-if="preflightFailure.errorCode === 'CF_GLOBAL_API_KEY_NOT_SUPPORTED' || preflightFailure.errorCode === 'CF_TOKEN_UNAUTHORIZED' || preflightFailure.errorCode === 'CF_D1_PERMISSION_MISSING' || preflightFailure.errorCode === 'CF_WORKERS_PERMISSION_MISSING'"
            class="subdomainGuide">
            <a
              class="guideLinkPill"
              href="https://dash.cloudflare.com/profile/api-tokens"
              target="_blank"
              rel="noopener noreferrer">
              <span>前往 Cloudflare 检查或重新创建令牌</span>
              <icon-external-link :size="13" aria-hidden="true" />
            </a>
          </div>
        </div>

        <p v-if="localError" class="errorText" role="alert">{{ localError }}</p>

        <div class="cardActions">
          <actionButton
            variant="ink"
            size="small"
            :loading="submitting"
            :disabled="!cfApiToken.trim() || Boolean(tokenFormatBlocking) || submitting"
            @click="submitPreflight">
            {{ preflightFailure ? "重试检查" : "检查权限并继续" }}
          </actionButton>
          <actionButton
            variant="secondary"
            size="small"
            :disabled="submitting"
            @click="abortPreflight">
            取消
          </actionButton>
        </div>
      </template>

      <div v-else-if="tool.status === 'running'" class="runningRow">
        <icon-loader-2 class="spinIcon" :size="14" aria-hidden="true" />
        <span>正在打开安全检查卡…</span>
      </div>

      <div v-else-if="preflightResult" class="resultSummary">
        <div class="metaGrid">
          <span v-if="preflightResult.accountName || preflightResult.accountId" class="metaBadge">
            账户：{{ preflightResult.accountName || preflightResult.accountId }}
          </span>
          <span v-if="preflightResult.subdomain" class="metaBadge" :class="{ ready: preflightResult.subdomainReady }">
            默认域名后缀：{{ preflightResult.subdomain }}.workers.dev
          </span>
          <span class="metaBadge" :class="{ ready: preflightResult.d1Available }">
            D1 数据库：{{ preflightResult.d1Available ? "已就绪" : "缺少权限" }}
          </span>
          <span class="metaBadge" :class="{ ready: preflightResult.r2Available }">
            图片附件 (R2)：{{ preflightResult.r2Available ? "可用" : "未开通（纯文字模式）" }}
          </span>
        </div>
        <p class="summaryMessage">{{ displayPreflightMessage }}</p>
        <div v-if="!preflightResult.ok && preflightResult.errorCode === 'CF_SUBDOMAIN_NOT_REGISTERED'" class="subdomainGuide">
          <p>请先在 Cloudflare 控制台免费激活 <code>*.workers.dev</code> 子域后再重新发起检查。</p>
          <a
            class="guideLinkPill"
            href="https://dash.cloudflare.com/?to=/:account/workers-and-pages"
            target="_blank"
            rel="noopener noreferrer">
            <span>前往激活免费 workers.dev 子域</span>
            <icon-external-link :size="13" aria-hidden="true" />
          </a>
        </div>
      </div>

      <p v-else class="summaryMessage">{{ fallbackResultMessage }}</p>
    </template>

    <template v-else>
      <div v-if="tool.status === 'running'" class="deployRunningBox">
        <div class="runningRow">
          <icon-loader-2 class="spinIcon" :size="14" aria-hidden="true" />
          <span>{{ deployRunningText }}</span>
          <span v-if="deployProgress" class="stepCounter">
            {{ deployProgress.step }}/{{ deployProgress.totalSteps }}
          </span>
        </div>
        <div v-if="deployProgress" class="progressTrack" aria-hidden="true">
          <div class="progressFill" :style="{ width: `${Math.min(100, Math.round((deployProgress.step / Math.max(1, deployProgress.totalSteps)) * 100))}%` }" />
        </div>
      </div>

      <div v-else-if="deployResult" class="resultSummary">
        <div class="metaGrid">
          <span class="metaBadge ready">{{ deployResult.workspaceName }}</span>
          <span class="metaBadge">服务名：{{ deployResult.workerName }}</span>
          <span class="metaBadge">{{ deployResult.r2Enabled ? "支持图片与附件 (D1 + R2)" : "纯文字模式 (免费 D1)" }}</span>
        </div>
        <p class="originRow">
          <span>空间网址：</span>
          <a class="originLink" :href="deployResult.workerOrigin" target="_blank" rel="noopener noreferrer">
            {{ deployResult.workerOrigin }}
          </a>
        </p>
        <p v-if="deployResult.workerOrigin.endsWith('.workers.dev')" class="domainHint">
          提示：国内网络直连默认 <code>*.workers.dev</code> 偶有波动，后续随时可在协作空间「设置」里换绑你自己的域名。
        </p>
        <div v-if="workbenchAvailable && deployResult.workspaceId" class="cardActions">
          <actionButton
            variant="ink"
            size="small"
            :loading="openingWorkspace"
            @click="enterDeployedWorkspace(deployResult.workspaceId)">
            <icon-external-link v-if="!openingWorkspace" :size="14" aria-hidden="true" />
            <span>立即进入协作空间</span>
          </actionButton>
        </div>
      </div>

      <div v-else class="deployErrorBox">
        <p class="summaryMessage" :class="{ isError: tool.status === 'error' }">{{ fallbackResultMessage }}</p>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, useId, watch } from "vue";
import axios from "axios";
import {
  IconAlertTriangle,
  IconChevronDown,
  IconChevronUp,
  IconCloud,
  IconExternalLink,
  IconEye,
  IconEyeOff,
  IconLoader2,
  IconShieldLock,
} from "@tabler/icons-vue";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import { workbenchAvailable } from "@/lib/appMode";
import actionButton from "@/components/ui/actionButton.vue";
import { openWorkspacePage } from "@/components/bot/openWorkspace";

interface CfPreflightResult {
  ok: boolean;
  sessionId?: string;
  accountId?: string;
  accountName?: string;
  subdomain?: string;
  subdomainReady?: boolean;
  workersAvailable?: boolean;
  d1Available?: boolean;
  r2Available?: boolean;
  errorCode?: string;
  message?: string;
}

interface CfDeployResult {
  workspaceId: string;
  workspaceName: string;
  workerOrigin: string;
  workerName: string;
  d1DatabaseId?: string;
  r2BucketName?: string;
  r2Enabled: boolean;
}

interface CfWaitingPayload {
  waiting?: boolean;
  cardRequestId?: string;
  accountId?: string;
}

interface CfDeployProgressPayload {
  deploying?: boolean;
  step: number;
  totalSteps: number;
  message: string;
}

const props = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();

const tokenInputId = useId();
const accountInputId = useId();
const cfApiToken = ref("");
const accountIdInput = ref("");
const showToken = ref(false);
const guideExpanded = ref(true);
const showAdvancedAccount = ref(false);
const submitting = ref(false);
const openingWorkspace = ref(false);
const localError = ref("");
const preflightFailure = ref<CfPreflightResult>();

const isPreflight = computed(() => props.tool.name === "workspaceCfPreflight");

const parsedResult = computed<Record<string, unknown> | undefined>(() => {
  if (typeof props.tool.result !== "string" || !props.tool.result.trim()) return undefined;
  try {
    const parsed: unknown = JSON.parse(props.tool.result);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? parsed as Record<string, unknown>
      : undefined;
  } catch {
    return undefined;
  }
});

const waitingPayload = computed<CfWaitingPayload | undefined>(() => {
  const data = parsedResult.value;
  if (!data || data.waiting !== true || typeof data.cardRequestId !== "string" || !data.cardRequestId) {
    return undefined;
  }
  return data as CfWaitingPayload;
});

const deployProgress = computed<CfDeployProgressPayload | undefined>(() => {
  if (isPreflight.value || props.tool.status !== "running") return undefined;
  const data = parsedResult.value;
  if (!data || data.deploying !== true || typeof data.step !== "number" || typeof data.totalSteps !== "number") {
    return undefined;
  }
  return {
    deploying: true,
    step: data.step,
    totalSteps: data.totalSteps,
    message: typeof data.message === "string" ? data.message : "",
  };
});

const isWaitingForToken = computed(() =>
  isPreflight.value && props.tool.status === "running" && Boolean(waitingPayload.value?.cardRequestId),
);

const preflightResult = computed<CfPreflightResult | undefined>(() => {
  if (!isPreflight.value || isWaitingForToken.value) return undefined;
  const data = parsedResult.value;
  if (!data || typeof data.ok !== "boolean") return undefined;
  return data as unknown as CfPreflightResult;
});

const displayPreflightMessage = computed(() => {
  const raw = preflightResult.value?.message ?? "";
  if (preflightResult.value?.ok) {
    return preflightResult.value.r2Available
      ? "权限检查通过：账户、默认子域名、D1 数据库与 R2 存储均已就绪。"
      : "权限检查通过：账户、默认子域名与 D1 数据库已就绪（未开通 R2，将使用免费纯文字模式）。";
  }
  return raw;
});

const deployResult = computed<CfDeployResult | undefined>(() => {
  if (isPreflight.value) return undefined;
  const data = parsedResult.value;
  if (!data || typeof data.workspaceId !== "string" || typeof data.workerOrigin !== "string") return undefined;
  return data as unknown as CfDeployResult;
});

const deployArgs = computed(() => {
  const raw = props.tool.args && typeof props.tool.args === "object"
    ? props.tool.args as Record<string, unknown>
    : {};
  return {
    workspaceName: typeof raw.workspaceName === "string" ? raw.workspaceName : "",
    workerName: typeof raw.workerName === "string" ? raw.workerName : "",
    enableR2: raw.enableR2 === true,
  };
});

const deployRunningText = computed(() => {
  if (deployProgress.value?.message) return deployProgress.value.message;
  const target = deployArgs.value.workspaceName
    ? `「${deployArgs.value.workspaceName}」（${deployArgs.value.workerName}）`
    : deployArgs.value.workerName;
  return `正在部署在线协作空间 ${target} · ${deployArgs.value.enableR2 ? "支持图片附件模式" : "免费纯文字模式"}…`;
});

const tokenFormatBlocking = computed(() => {
  const trimmed = cfApiToken.value.trim();
  if (!trimmed) return "";
  if (/^https?:\/\//i.test(trimmed) || trimmed.includes("@")) {
    return "这里需要粘贴约 40 位的 API 令牌字符串，而不是网址或邮箱地址。";
  }
  if (/^[0-9a-f]{37}$/i.test(trimmed)) {
    return "这是 37 位的「Global API Key（全局 API 密钥）」，请改用页面上方「创建令牌 (Create Token)」生成的 API 令牌。";
  }
  return "";
});

const tokenFormatHint = computed(() => {
  if (tokenFormatBlocking.value) return tokenFormatBlocking.value;
  const trimmed = cfApiToken.value.trim();
  if (trimmed && trimmed.length < 16) {
    return "令牌长度偏短，请确认是否完整复制了 Cloudflare 生成的整串字符。";
  }
  return "";
});

watch(() => [waitingPayload.value?.accountId, props.tool.args] as const, ([waitAcc, args]) => {
  if (accountIdInput.value) return;
  const fromArgs = args && typeof args === "object" ? (args as Record<string, unknown>).accountId : undefined;
  const candidate = typeof waitAcc === "string" ? waitAcc : (typeof fromArgs === "string" ? fromArgs : "");
  if (candidate.trim()) {
    accountIdInput.value = candidate.trim();
    showAdvancedAccount.value = true;
  }
}, { immediate: true });

watch(() => props.tool.status, status => {
  if (status !== "running") {
    cfApiToken.value = "";
    showToken.value = false;
  }
});

onBeforeUnmount(() => {
  cfApiToken.value = "";
  showToken.value = false;
});

const headerTitle = computed(() =>
  isPreflight.value ? "Cloudflare 账号与权限检查" : "一键创建云端协作空间",
);

const statusLabel = computed(() => {
  if (props.tool.status === "running") {
    return isWaitingForToken.value ? "等待粘贴令牌" : "正在部署…";
  }
  if (props.tool.status === "success") {
    if (isPreflight.value && preflightResult.value && !preflightResult.value.ok) return "需补充设置";
    return "已完成";
  }
  if (props.tool.status === "interrupted") return "已取消";
  return "需要处理";
});

const fallbackResultMessage = computed(() => {
  if (typeof props.tool.result === "string" && props.tool.result.trim()) return props.tool.result;
  if (props.tool.status === "interrupted") return "操作已取消";
  return isPreflight.value ? "权限检查已结束" : "部署流程已结束";
});

const requestHeaders = { "x-coda-workspace": "1", "x-coda-desktop": "1" };

const invalidTokenErrorCodes = new Set([
  "CF_TOKEN_UNAUTHORIZED",
  "CF_GLOBAL_API_KEY_NOT_SUPPORTED",
  "CF_TOKEN_FORMAT_INVALID",
]);

function clearSensitiveTokenInput() {
  cfApiToken.value = "";
  showToken.value = false;
}

async function submitPreflight() {
  const cardRequestId = waitingPayload.value?.cardRequestId;
  const token = cfApiToken.value.trim();
  if (!cardRequestId || !token || tokenFormatBlocking.value || submitting.value) return;
  submitting.value = true;
  localError.value = "";
  preflightFailure.value = undefined;
  try {
    const response = await axios.post<{ code: number; data?: CfPreflightResult; message?: string }>(
      "/api/workspace/cf/preflight",
      {
        cfApiToken: token,
        accountId: accountIdInput.value.trim() || undefined,
        cardRequestId,
      },
      { headers: requestHeaders, timeout: 60_000 },
    );
    const body = response.data;
    if (body.code !== 0 && body.code !== 200) {
      localError.value = body.message || "检查请求未成功，请核对令牌后重试";
      return;
    }
    const result = body.data;
    if (result && result.ok === false) {
      preflightFailure.value = result;
      if (result.errorCode && invalidTokenErrorCodes.has(result.errorCode)) {
        clearSensitiveTokenInput();
      }
      return;
    }
    clearSensitiveTokenInput();
  } catch (error) {
    if (axios.isAxiosError<{ message?: string; data?: CfPreflightResult }>(error)) {
      const status = error.response?.status;
      if (status === 401 || status === 403) {
        clearSensitiveTokenInput();
      }
      if (error.response?.data?.data?.ok === false) {
        preflightFailure.value = error.response.data.data;
        if (preflightFailure.value.errorCode && invalidTokenErrorCodes.has(preflightFailure.value.errorCode)) {
          clearSensitiveTokenInput();
        }
      } else {
        localError.value = error.response?.data?.message || "无法连接本机检查服务，请稍后重试";
      }
    } else {
      localError.value = error instanceof Error ? error.message : "检查请求失败";
    }
  } finally {
    submitting.value = false;
  }
}

async function abortPreflight() {
  const cardRequestId = waitingPayload.value?.cardRequestId;
  cfApiToken.value = "";
  showToken.value = false;
  if (!cardRequestId || submitting.value) return;
  submitting.value = true;
  localError.value = "";
  try {
    await axios.post(
      "/api/workspace/cf/abort",
      { cardRequestId },
      { headers: requestHeaders, timeout: 15_000 },
    );
  } catch (error) {
    localError.value = axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "取消失败"
      : "取消失败";
  } finally {
    submitting.value = false;
  }
}

async function enterDeployedWorkspace(workspaceId: string) {
  if (openingWorkspace.value) return;
  openingWorkspace.value = true;
  try {
    await openWorkspacePage({ workspaceId });
  } finally {
    openingWorkspace.value = false;
  }
}
</script>

<style scoped lang="scss">
.cfDeployCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  margin-bottom: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

  .cardHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .cardIcon {
      flex-shrink: 0;
      color: var(--uiBrand);
    }

    .cardTitle {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 600;
    }

    .cardState {
      flex-shrink: 0;
      margin-left: auto;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }
  }

  &[data-status="error"] .cardState {
    color: var(--uiDangerText);
  }

  .securityNotice {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-size: var(--uiFontCaption);
    line-height: 1.45;

    > svg {
      flex-shrink: 0;
      margin-top: 2px;
    }
  }

  .guideBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace10);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .guideToggle {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      width: 100%;
      padding: var(--uiSpace2) var(--uiSpace4);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontCaption);
      font-weight: 600;
      text-align: left;
      cursor: pointer;

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
        color: var(--uiBrandText);
      }
    }

    .guideBody {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
    }

    .stepItem {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace8);

      .stepNum {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        width: 18px;
        height: 18px;
        margin-top: 1px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        font-weight: 600;
      }

      .stepContent {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        min-width: 0;
        flex: 1;
      }

      .stepText {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: 1.5;

        strong {
          color: var(--uiTextPrimary);
          font-weight: 600;
        }
      }
    }
  }

  .guideLinks {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
  }

  .guideLinkPill {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    align-self: flex-start;
    padding: 3px var(--uiSpace10);
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    color: var(--uiBrandText);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    text-decoration: none;

    &:hover {
      background: var(--uiBrandTint);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
    }
  }

  .permChecklist {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    margin: 0;
    padding: 0;
    list-style: none;

    li {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      padding: 4px var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgElevated);
      font-size: var(--uiFontCaption);

      &.optional {
        opacity: 0.85;
      }

      .permScope {
        color: var(--uiTextPrimary);
        min-width: 0;
      }

      .permLevel {
        flex-shrink: 0;
        padding: 1px var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        font-size: var(--uiFontCaption);
        font-weight: 600;

        &.edit {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }

        &.read {
          background: var(--uiInfoTint);
          color: var(--uiInfoText);
        }
      }
    }
  }

  .fieldGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);

    .fieldLabel {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
    }

    .inputRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
    }

    .fieldInput {
      box-sizing: border-box;
      width: 100%;
      height: 32px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusControl);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      caret-color: var(--uiBrand);
      font: inherit;
      font-size: var(--uiFontBodySm);

      &.mono {
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);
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

    .eyeBtn {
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

      &:hover {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
      }
    }

    .formatWarn {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace6);
      margin: var(--uiSpace2) 0 0;
      padding: var(--uiSpace6) var(--uiSpace8);
      border-radius: var(--uiRadiusSm);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      font-size: var(--uiFontCaption);
      line-height: 1.45;

      > svg {
        flex-shrink: 0;
        margin-top: 2px;
        color: var(--uiWarningIcon);
      }
    }
  }

  .advancedWrap {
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
      font-size: var(--uiFontCaption);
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

  .preflightAlert {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
    line-height: 1.5;

    .alertHead {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace6);

      > svg {
        flex-shrink: 0;
        margin-top: 2px;
        color: var(--uiDangerIcon);
      }
    }

    .alertMessage {
      margin: 0;
      font-weight: 500;
    }
  }

  .subdomainGuide {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin-top: var(--uiSpace2);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontCaption);

    p {
      margin: 0;
    }
  }

  .errorText {
    margin: 0;
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
  }

  .cardActions {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    flex-wrap: wrap;
  }

  .deployRunningBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .progressTrack {
      height: 3px;
      margin: 0 var(--uiSpace4);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      overflow: hidden;

      .progressFill {
        height: 100%;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
        transition: width var(--uiDurationFast) var(--uiEaseStandard);
      }
    }
  }

  .runningRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);

    .spinIcon {
      flex-shrink: 0;
      animation: cfSpin 1s linear infinite;
    }

    .stepCounter {
      margin-left: auto;
      color: var(--uiTextTertiary);
      font-variant-numeric: tabular-nums;
    }
  }

  .resultSummary {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .metaGrid {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace6);
    }

    .metaBadge {
      padding: 2px var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);

      &.ready {
        background: var(--uiSuccessTint);
        color: var(--uiSuccessText);
      }
    }

    .originRow {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      word-break: break-all;

      .originLink {
        padding: 1px var(--uiSpace4);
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
    }

    .domainHint {
      margin: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: 1.45;
    }
  }

  .deployErrorBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
  }

  .summaryMessage {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;

    &.isError {
      padding: var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusSm);
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }
  }
}

@keyframes cfSpin {
  to {
    transform: rotate(360deg);
  }
}
</style>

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
          <span>API Token 仅在本地 Rust 内存校验，不落盘、不发送给模型、不写入会话记录。</span>
        </div>

        <ul class="permissionList" aria-label="所需 Cloudflare API Token 权限">
          <li>Workers Scripts: Edit（必需）</li>
          <li>D1: Edit（必需）</li>
          <li>Account Settings: Read（必需）</li>
          <li>Workers R2 Storage: Edit（可选，仅启用 R2 附件存储时需要）</li>
        </ul>

        <div class="fieldGroup">
          <label class="fieldLabel" :for="tokenInputId">Cloudflare API Token</label>
          <input
            :id="tokenInputId"
            v-model="cfApiToken"
            type="password"
            class="fieldInput"
            autocomplete="off"
            spellcheck="false"
            placeholder="粘贴你的 Cloudflare API Token"
            :disabled="submitting"
            @keydown.enter.prevent="submitPreflight" />
        </div>

        <div class="fieldGroup">
          <label class="fieldLabel" :for="accountInputId">Account ID（可选，多账号时建议指定）</label>
          <input
            :id="accountInputId"
            v-model="accountIdInput"
            type="text"
            class="fieldInput"
            autocomplete="off"
            spellcheck="false"
            placeholder="留空将自动检测"
            :disabled="submitting"
            @keydown.enter.prevent="submitPreflight" />
        </div>

        <div v-if="preflightFailure" class="preflightAlert" role="alert">
          <p class="alertMessage">{{ preflightFailure.message }}</p>
          <div v-if="preflightFailure.errorCode === 'CF_SUBDOMAIN_NOT_REGISTERED'" class="subdomainGuide">
            <p>请先前往 Cloudflare 控制台「Workers & Pages」为该账号注册免费的 <code>*.workers.dev</code> 子域，完成后点击下方重试。</p>
            <a class="guideLink" href="https://dash.cloudflare.com/" target="_blank" rel="noopener noreferrer">
              <span>前往 Cloudflare 控制台</span>
              <icon-external-link :size="13" aria-hidden="true" />
            </a>
          </div>
        </div>

        <p v-if="localError" class="errorText" role="alert">{{ localError }}</p>

        <div class="cardActions">
          <actionButton
            variant="primary"
            size="compact"
            :loading="submitting"
            :disabled="!cfApiToken.trim() || submitting"
            @click="submitPreflight">
            {{ preflightFailure ? "重试预检" : "验证并预检" }}
          </actionButton>
          <actionButton
            variant="secondary"
            size="compact"
            :disabled="submitting"
            @click="abortPreflight">
            取消
          </actionButton>
        </div>
      </template>

      <div v-else-if="tool.status === 'running'" class="runningRow">
        <icon-loader-2 class="spinIcon" :size="14" aria-hidden="true" />
        <span>正在初始化 Cloudflare 安全预检卡…</span>
      </div>

      <div v-else-if="preflightResult" class="resultSummary">
        <div class="metaGrid">
          <span v-if="preflightResult.accountName || preflightResult.accountId" class="metaBadge">
            账号：{{ preflightResult.accountName || preflightResult.accountId }}
          </span>
          <span v-if="preflightResult.subdomain" class="metaBadge" :class="{ ready: preflightResult.subdomainReady }">
            子域：{{ preflightResult.subdomain }}.workers.dev
          </span>
          <span class="metaBadge" :class="{ ready: preflightResult.d1Available }">
            D1：{{ preflightResult.d1Available ? "可用" : "未就绪" }}
          </span>
          <span class="metaBadge" :class="{ ready: preflightResult.r2Available }">
            R2：{{ preflightResult.r2Available ? "可用" : "未开通" }}
          </span>
        </div>
        <p class="summaryMessage">{{ preflightResult.message }}</p>
        <div v-if="!preflightResult.ok && preflightResult.errorCode === 'CF_SUBDOMAIN_NOT_REGISTERED'" class="subdomainGuide">
          <p>该 Cloudflare 账号尚未注册 <code>*.workers.dev</code> 子域，请先在控制台完成初始化后再次发起预检。</p>
          <a class="guideLink" href="https://dash.cloudflare.com/" target="_blank" rel="noopener noreferrer">
            <span>前往 Cloudflare 控制台</span>
            <icon-external-link :size="13" aria-hidden="true" />
          </a>
        </div>
      </div>

      <p v-else class="summaryMessage">{{ fallbackResultMessage }}</p>
    </template>

    <template v-else>
      <div v-if="tool.status === 'running'" class="runningRow">
        <icon-loader-2 class="spinIcon" :size="14" aria-hidden="true" />
        <span>
          正在部署 Worker {{ deployArgs.workerName || "" }}
          <template v-if="deployArgs.workspaceName">（{{ deployArgs.workspaceName }}）</template>
          · {{ deployArgs.enableR2 ? "D1 + R2" : "D1 纯文本模式" }}…
        </span>
      </div>

      <div v-else-if="deployResult" class="resultSummary">
        <div class="metaGrid">
          <span class="metaBadge ready">{{ deployResult.workspaceName }}</span>
          <span class="metaBadge">Worker：{{ deployResult.workerName }}</span>
          <span class="metaBadge">{{ deployResult.r2Enabled ? "D1 + R2 附件存储" : "D1 纯文本模式" }}</span>
        </div>
        <p class="originRow">
          <span>访问地址：</span>
          <a class="originLink" :href="deployResult.workerOrigin" target="_blank" rel="noopener noreferrer">
            {{ deployResult.workerOrigin }}
          </a>
        </p>
        <div v-if="workbenchAvailable && deployResult.workspaceId" class="cardActions">
          <actionButton
            variant="secondary"
            size="compact"
            :loading="openingWorkspace"
            @click="enterDeployedWorkspace(deployResult.workspaceId)">
            <icon-external-link v-if="!openingWorkspace" :size="14" aria-hidden="true" />
            <span>进入协作空间</span>
          </actionButton>
        </div>
      </div>

      <p v-else class="summaryMessage">{{ fallbackResultMessage }}</p>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, useId, watch } from "vue";
import axios from "axios";
import { IconCloud, IconExternalLink, IconLoader2, IconShieldLock } from "@tabler/icons-vue";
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

const props = defineProps<{ tool: AgentToolCall; directory?: string; toolSessionId?: string }>();
defineEmits<{ copy: [content: string] }>();

const tokenInputId = useId();
const accountInputId = useId();
const cfApiToken = ref("");
const accountIdInput = ref("");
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

const isWaitingForToken = computed(() =>
  isPreflight.value && props.tool.status === "running" && Boolean(waitingPayload.value?.cardRequestId),
);

const preflightResult = computed<CfPreflightResult | undefined>(() => {
  if (!isPreflight.value || isWaitingForToken.value) return undefined;
  const data = parsedResult.value;
  if (!data || typeof data.ok !== "boolean") return undefined;
  return data as unknown as CfPreflightResult;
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

watch(() => [waitingPayload.value?.accountId, props.tool.args] as const, ([waitAcc, args]) => {
  if (accountIdInput.value) return;
  const fromArgs = args && typeof args === "object" ? (args as Record<string, unknown>).accountId : undefined;
  const candidate = typeof waitAcc === "string" ? waitAcc : (typeof fromArgs === "string" ? fromArgs : "");
  if (candidate.trim()) accountIdInput.value = candidate.trim();
}, { immediate: true });

watch(() => props.tool.status, status => {
  if (status !== "running") {
    cfApiToken.value = "";
  }
});

onBeforeUnmount(() => {
  cfApiToken.value = "";
});

const headerTitle = computed(() =>
  isPreflight.value ? "Cloudflare 安全预检" : "Cloudflare Worker 部署",
);

const statusLabel = computed(() => {
  if (props.tool.status === "running") {
    return isWaitingForToken.value ? "等待安全输入" : "执行中…";
  }
  if (props.tool.status === "success") {
    if (isPreflight.value && preflightResult.value && !preflightResult.value.ok) return "未通过";
    return "已完成";
  }
  if (props.tool.status === "interrupted") return "已中断";
  return "未完成";
});

const fallbackResultMessage = computed(() => {
  if (typeof props.tool.result === "string" && props.tool.result.trim()) return props.tool.result;
  if (props.tool.status === "interrupted") return "操作已取消或中断";
  return isPreflight.value ? "Cloudflare 预检已结束" : "Cloudflare 部署已结束";
});

const requestHeaders = { "x-coda-workspace": "1", "x-coda-desktop": "1" };

async function submitPreflight() {
  const cardRequestId = waitingPayload.value?.cardRequestId;
  const token = cfApiToken.value.trim();
  if (!cardRequestId || !token || submitting.value) return;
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
      localError.value = body.message || "预检请求失败，请检查 Token 后重试";
      return;
    }
    const result = body.data;
    if (result && result.ok === false) {
      preflightFailure.value = result;
      return;
    }
    cfApiToken.value = "";
  } catch (error) {
    if (axios.isAxiosError<{ message?: string; data?: CfPreflightResult }>(error)) {
      if (error.response?.data?.data?.ok === false) {
        preflightFailure.value = error.response.data.data;
      } else {
        localError.value = error.response?.data?.message || "无法连接本机预检接口，请稍后重试";
      }
    } else {
      localError.value = error instanceof Error ? error.message : "预检请求失败";
    }
  } finally {
    submitting.value = false;
  }
}

async function abortPreflight() {
  const cardRequestId = waitingPayload.value?.cardRequestId;
  cfApiToken.value = "";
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
      ? error.response?.data?.message || "取消预检失败"
      : "取消预检失败";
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
  border: 1px solid var(--uiBorderSubtle);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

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

  .permissionList {
    margin: 0;
    padding-left: var(--uiSpace18);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: 1.5;
  }

  .fieldGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);

    .fieldLabel {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }

    .fieldInput {
      box-sizing: border-box;
      width: 100%;
      padding: var(--uiSpace6) var(--uiSpace8);
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgElevated);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);

      &:focus {
        outline: none;
        border-color: var(--uiBrand);
      }

      &:disabled {
        opacity: 0.65;
      }
    }
  }

  .preflightAlert {
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
    line-height: 1.5;

    .alertMessage {
      margin: 0;
      font-weight: 500;
    }
  }

  .subdomainGuide {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    margin-top: var(--uiSpace4);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontCaption);

    p {
      margin: 0;
    }

    .guideLink {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      align-self: flex-start;
      color: var(--uiBrandText);
      text-decoration: none;

      &:hover {
        text-decoration: underline;
      }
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
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }
    }

    .originRow {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      word-break: break-all;

      .originLink {
        color: var(--uiBrandText);
        text-decoration: none;

        &:hover {
          text-decoration: underline;
        }
      }
    }
  }

  .summaryMessage {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
}

@keyframes cfSpin {
  to {
    transform: rotate(360deg);
  }
}
</style>

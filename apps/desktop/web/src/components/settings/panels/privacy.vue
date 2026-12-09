<template>
  <div class="privacy">
    <div class="settingRow">
      <div class="settingRowText">
        <span id="collectionTitle" class="settingRowTitle">匿名使用统计</span>
        <span class="settingRowDesc">统计不包含提示词、对话、文件内容、项目名称、路径、账号或密钥。</span>
      </div>
      <div class="settingRowControl">
        <toggleSwitch
          :modelValue="privacySettings.dataCollectionEnabled"
          aria-labelledby="collectionTitle"
          @change="value => settings.privacy = { ...privacySettings, dataCollectionEnabled: value === true }" />
      </div>
    </div>

    <div class="settingBlock">
      <div id="metricsTitle" class="settingSubTitle">统计内容</div>
      <dl class="metricList" aria-labelledby="metricsTitle">
        <div v-for="metric in metrics" :key="metric.label" class="settingRow metricRow">
          <dt class="settingRowTitle metricLabel">{{ metric.label }}</dt>
          <dd class="settingRowDesc metricValue">{{ metric.description }}</dd>
        </div>
      </dl>
    </div>

    <div class="settingBlock">
      <div id="anonymousIdTitle" class="settingSubTitle">匿名 ID</div>
      <code class="anonymousId" aria-labelledby="anonymousIdTitle">{{ privacySettings.anonymousId || "开启后自动生成" }}</code>
    </div>

    <div v-if="diagnosticsAvailable" class="settingBlock">
      <div class="settingSubTitle">诊断日志</div>
      <div class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">本机运行日志</span>
          <span class="settingRowDesc">{{ logSummary }}</span>
        </div>
        <div class="settingRowControl">
          <actionButton v-if="logStatus?.canReveal" variant="secondary" size="medium" :disabled="Boolean(logBusy)" @click="revealLogs">打开文件夹</actionButton>
          <actionButton variant="secondary" size="medium" :loading="logBusy === 'export'" :disabled="Boolean(logBusy) || !logStatus" @click="exportLogs">导出</actionButton>
          <actionButton variant="secondary" size="medium" :loading="logBusy === 'clear'" :disabled="Boolean(logBusy) || !logStatus?.bytes" @click="clearLogs">清空</actionButton>
        </div>
      </div>
      <div class="settingRow">
        <div class="settingRowText">
          <span id="verboseLogTitle" class="settingRowTitle">详细日志</span>
          <span class="settingRowDesc">{{ verboseSummary }}</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch
            :modelValue="verboseOn"
            :disabled="Boolean(logBusy) || !logStatus"
            aria-labelledby="verboseLogTitle"
            @change="value => setVerbose(value === true)" />
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import axios from "axios";
import { t, translate } from "@coda/i18n/vue";

import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { isRemoteConnection, isTauriShell } from "@/lib/platform";
import saveFile from "@/lib/saveFile";
import { privacySettings, settings } from "@/stores/settings";

// 诊断日志只在本机客户端提供（设计 docs/diagnosticLogDesign.md §9）：连接其他设备与网页版不显示。
type LogStatus = { bytes: number; files: number; verboseUntil: number | null; retentionDays: number; canReveal: boolean };
const diagnosticsAvailable = isTauriShell && !isRemoteConnection;
const logStatus = ref<LogStatus>();
const logBusy = ref<"export" | "clear" | "verbose" | "reveal">();
const now = ref(Date.now());

const verboseOn = computed(() => (logStatus.value?.verboseUntil ?? 0) > now.value);
const logSummary = computed(() => {
  const status = logStatus.value;
  const base = translate("记录错误、警告与关键操作，只存在本机，提交反馈时可附带其中的错误与警告。");
  if (!status) return base;
  return `${base}${t`保留 ${status.retentionDays} 天，当前占用 ${formatBytes(status.bytes)}。`}`;
});
const verboseSummary = computed(() => {
  const until = logStatus.value?.verboseUntil;
  if (verboseOn.value && until) {
    const time = new Date(until).toLocaleString(undefined, { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });
    return t`已开启，${time} 自动关闭。`;
  }
  return translate("排查问题时临时开启，多记录调试信息，24 小时后自动关闭。");
});

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function failed(err: unknown, fallback: string) {
  const message = axios.isAxiosError<{ message?: string }>(err) ? err.response?.data?.message : undefined;
  toast.error(message || fallback);
}

async function loadLogStatus() {
  try {
    const { data } = await axios.get<{ data: LogStatus }>("/api/diagnostics/status");
    logStatus.value = data.data;
    now.value = Date.now();
  } catch {
    logStatus.value = undefined;
  }
}

async function exportLogs() {
  logBusy.value = "export";
  try {
    const stamp = new Date().toISOString().slice(0, 10).replaceAll("-", "");
    const content = async () => (await axios.get<Blob>("/api/diagnostics/export", { responseType: "blob" })).data;
    if (await saveFile(content, `codaLogs${stamp}.log`)) toast.success(translate("诊断日志已导出"));
  } catch (err) {
    failed(err, translate("导出诊断日志失败，请重试"));
  } finally {
    logBusy.value = undefined;
  }
}

async function clearLogs() {
  const confirmed = await confirmDialog.confirm(translate("清空后，本机已记录的运行日志与更新记录都会删除，无法恢复。"), translate("清空诊断日志"), {
    confirmButtonText: translate("清空"), cancelButtonText: translate("取消"), type: "warning",
  }).then(() => true, () => false);
  if (!confirmed) return;
  logBusy.value = "clear";
  try {
    await axios.post("/api/diagnostics/clear");
    await loadLogStatus();
  } catch (err) {
    failed(err, translate("清空诊断日志失败，请重试"));
  } finally {
    logBusy.value = undefined;
  }
}

async function setVerbose(enabled: boolean) {
  logBusy.value = "verbose";
  try {
    const { data } = await axios.post<{ data: { verboseUntil: number | null } }>("/api/diagnostics/verbose", { enabled });
    if (logStatus.value) logStatus.value = { ...logStatus.value, verboseUntil: data.data.verboseUntil };
    now.value = Date.now();
  } catch (err) {
    failed(err, translate("切换详细日志失败，请重试"));
  } finally {
    logBusy.value = undefined;
  }
}

async function revealLogs() {
  logBusy.value = "reveal";
  try {
    await axios.post("/api/diagnostics/reveal");
  } catch (err) {
    failed(err, translate("打开日志文件夹失败"));
  } finally {
    logBusy.value = undefined;
  }
}

onMounted(() => {
  if (diagnosticsAvailable) void loadLogStatus();
});

const metrics = [
  { get label() { return translate("使用与回访"); }, get description() { return translate("随机匿名标识、访问次数与时间"); } },
  { get label() { return translate("使用活跃"); }, get description() { return translate("使用时长和交互次数，不含输入内容"); } },
  { get label() { return translate("运行环境"); }, get description() { return translate("软件版本、桌面/网页/手机端、系统、浏览器和语言"); } },
  { get label() { return translate("功能使用"); }, get description() { return translate("Coda、首页、工作台画布与文档的打开次数"); } },
  { get label() { return translate("使用规模"); }, get description() { return translate("项目数量，当前画布的节点与连线数量及节点类型"); } },
  { get label() { return translate("Agent 使用"); }, get description() { return translate("Coda 与 Work 的发送次数、完成情况和耗时"); } },
];
</script>

<style lang="scss" scoped>
.privacy {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .metricList {
    display: flex;
    flex-direction: column;
    min-width: 0;
    margin: 0;

    .metricRow {
      justify-content: space-between;
      min-height: 44px;
      padding: var(--uiSpace8) 0;

      .metricLabel {
        flex-shrink: 0;
      }

      .metricValue {
        margin: 0;
        text-align: right;
      }
    }
  }

  .anonymousId {
    display: block;
    margin-top: var(--uiSpace4);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    overflow-wrap: anywhere;
    user-select: text;
  }

  @media (max-width: 640px) {
    .metricList .metricRow {
      flex-direction: column;
      align-items: flex-start;
      gap: var(--uiSpace2);

      .metricValue {
        text-align: left;
      }
    }
  }
}
</style>

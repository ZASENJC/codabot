<template>
  <section class="webSearchPanel" :aria-busy="testing">
    <el-form labelPosition="top" size="small" :disabled="disabled || testing">
      <el-form-item label="搜索服务">
        <el-select
          class="fullWidth"
          :modelValue="draft.provider"
          fitInputWidth
          :popperOptions="{ strategy: 'fixed' }"
          @update:modelValue="setProvider($event)">
          <el-option label="DuckDuckGo（免 Key）" value="duckduckgo" />
          <el-option label="DeepSeek" value="antigravity" />
          <el-option label="Tavily" value="tavily" />
        </el-select>
      </el-form-item>

      <el-form-item v-if="draft.provider === 'antigravity'" label="DeepSeek API Key">
        <el-input
          :modelValue="draft.apiKey"
          type="password"
          showPassword
          autocomplete="off"
          placeholder="请输入官方 DeepSeek API Key"
          @update:modelValue="setStringField('apiKey', $event)" />
      </el-form-item>

      <template v-if="draft.provider === 'tavily'">
        <el-form-item label="Tavily Base URL">
          <el-input
            :modelValue="draft.tavilyBaseUrl"
            placeholder="https://api.tavily.com"
            @update:modelValue="setStringField('tavilyBaseUrl', $event)" />
          <p class="fieldHint">默认为 Tavily 官方地址；使用兼容服务时填写公开 HTTPS 根地址，请求发往该地址下的 /search 且不跟随重定向。</p>
        </el-form-item>
        <el-form-item label="Tavily API Key">
          <el-input
            :modelValue="draft.tavilyApiKey"
            type="password"
            showPassword
            autocomplete="off"
            placeholder="请输入 Tavily API Key"
            @update:modelValue="setStringField('tavilyApiKey', $event)" />
        </el-form-item>
      </template>

      <div class="testSection">
        <div class="testActions">
          <el-button
            :loading="testing"
            :disabled="disabled || testing"
            @click="runTestConnection">
            {{ testing ? "测试中…" : "测试连接" }}
          </el-button>
          <span class="testHint">使用当前表单配置发起 1 条连通性搜索（不自动保存）。</span>
        </div>
        <p v-if="testResult" class="testStatus isSuccess" role="status" aria-live="polite">
          连接成功（{{ providerLabels[testResult.provider] ?? testResult.provider }} · 耗时 {{ testResult.elapsedMs }} ms · 返回 {{ testResult.resultCount }} 条结果）
        </p>
        <p v-if="testError" class="testStatus isError" role="alert">
          {{ testError }}
        </p>
      </div>

      <el-form-item label="默认搜索深度">
        <el-select
          class="fullWidth"
          :modelValue="draft.defaultDepth"
          fitInputWidth
          :popperOptions="{ strategy: 'fixed' }"
          @update:modelValue="setDepth($event)">
          <el-option label="基础（basic）" value="basic" />
          <el-option label="深度（advanced）" value="advanced" />
        </el-select>
        <p class="fieldHint">调用 web_search 未显式指定 depth 时使用；当前仅 Tavily 原生区分搜索深度。</p>
      </el-form-item>

      <el-form-item label="默认排除域名">
        <el-input
          :modelValue="draft.defaultExcludeDomains"
          type="textarea"
          :rows="3"
          placeholder="每行或逗号分隔输入公开域名，如 example.com"
          @update:modelValue="setStringField('defaultExcludeDomains', $event)" />
        <p class="fieldHint">全局默认排除域名（最多 20 个公开域名），每次搜索自动与参数中的 excludeDomains 合并过滤。</p>
      </el-form-item>

      <el-form-item label="最多返回结果">
        <el-input-number
          :modelValue="draft.maxResults"
          :min="1"
          :max="20"
          :step="1"
          stepStrictly
          @update:modelValue="setNumberField('maxResults', $event, 8, 1, 20)" />
      </el-form-item>

      <el-form-item label="超时（毫秒）">
        <el-input-number
          :modelValue="draft.timeoutMs"
          :min="1000"
          :max="60000"
          :step="1000"
          stepStrictly
          @update:modelValue="setNumberField('timeoutMs', $event, 30000, 1000, 60000)" />
      </el-form-item>
    </el-form>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { ElButton, ElForm, ElFormItem, ElInput, ElInputNumber, ElOption, ElSelect } from "element-plus";
import "element-plus/es/components/base/style/css";
import "element-plus/es/components/button/style/css";
import "element-plus/es/components/form/style/css";
import "element-plus/es/components/input/style/css";
import "element-plus/es/components/input-number/style/css";
import "element-plus/es/components/option/style/css";
import "element-plus/es/components/select/style/css";

type SearchProvider = "duckduckgo" | "antigravity" | "tavily";
type SearchDepth = "basic" | "advanced";

type SearchPanelConfig = {
  provider: SearchProvider;
  apiKey: string;
  tavilyBaseUrl: string;
  tavilyApiKey: string;
  defaultDepth: SearchDepth;
  defaultExcludeDomains: string;
  maxResults: number;
  timeoutMs: number;
};

type TestConnectionResult = {
  ok: boolean;
  provider: string;
  elapsedMs: number;
  resultCount: number;
};

const props = defineProps<{
  modelValue: Record<string, unknown>;
  disabled: boolean;
  callAction: (action: string, input?: Record<string, unknown>) => Promise<unknown>;
}>();

const emit = defineEmits<{ "update:modelValue": [value: Record<string, unknown>] }>();

const providerLabels: Record<string, string> = {
  duckduckgo: "DuckDuckGo",
  antigravity: "DeepSeek",
  tavily: "Tavily",
};

const defaults: SearchPanelConfig = {
  provider: "duckduckgo",
  apiKey: "",
  tavilyBaseUrl: "https://api.tavily.com",
  tavilyApiKey: "",
  defaultDepth: "basic",
  defaultExcludeDomains: "",
  maxResults: 8,
  timeoutMs: 30000,
};

function readString(value: unknown, fallback: string): string {
  return typeof value === "string" ? value : fallback;
}

function readInteger(value: unknown, fallback: number, min: number, max: number): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, Math.round(value)));
}

function readExcludeDomainsText(value: unknown): string {
  if (typeof value === "string") return value;
  if (Array.isArray(value)) return value.filter((item): item is string => typeof item === "string").join("\n");
  return defaults.defaultExcludeDomains;
}

const draft = computed<SearchPanelConfig>(() => {
  const source = props.modelValue ?? {};
  const providerRaw = source.provider;
  const provider: SearchProvider = providerRaw === "antigravity" || providerRaw === "tavily" ? providerRaw : "duckduckgo";
  const depthRaw = source.defaultDepth;
  const defaultDepth: SearchDepth = depthRaw === "advanced" ? "advanced" : "basic";
  return {
    provider,
    apiKey: readString(source.apiKey, defaults.apiKey),
    tavilyBaseUrl: readString(source.tavilyBaseUrl, defaults.tavilyBaseUrl),
    tavilyApiKey: readString(source.tavilyApiKey, defaults.tavilyApiKey),
    defaultDepth,
    defaultExcludeDomains: readExcludeDomainsText(source.defaultExcludeDomains),
    maxResults: readInteger(source.maxResults, defaults.maxResults, 1, 20),
    timeoutMs: readInteger(source.timeoutMs, defaults.timeoutMs, 1000, 60000),
  };
});

const testing = ref(false);
const testResult = ref<TestConnectionResult>();
const testError = ref("");
let unmounted = false;

function emitDraft(patch: Partial<SearchPanelConfig>) {
  emit("update:modelValue", { ...draft.value, ...patch });
}

function setProvider(value: unknown) {
  const provider: SearchProvider = value === "antigravity" || value === "tavily" ? value : "duckduckgo";
  emitDraft({ provider });
}

function setDepth(value: unknown) {
  const defaultDepth: SearchDepth = value === "advanced" ? "advanced" : "basic";
  emitDraft({ defaultDepth });
}

function setStringField(field: "apiKey" | "tavilyBaseUrl" | "tavilyApiKey" | "defaultExcludeDomains", value: unknown) {
  emitDraft({ [field]: typeof value === "string" ? value : "" });
}

function setNumberField(field: "maxResults" | "timeoutMs", value: unknown, fallback: number, min: number, max: number) {
  emitDraft({ [field]: readInteger(value, fallback, min, max) });
}

function extractErrorMessage(cause: unknown): string {
  if (cause && typeof cause === "object") {
    const response = (cause as { response?: { data?: { message?: unknown } } }).response;
    if (typeof response?.data?.message === "string" && response.data.message.trim()) {
      return response.data.message.trim();
    }
  }
  if (cause instanceof Error && cause.message.trim()) return cause.message.trim();
  return "连接测试失败，请稍后重试";
}

async function runTestConnection() {
  if (props.disabled || testing.value) return;
  testing.value = true;
  testResult.value = undefined;
  testError.value = "";
  try {
    const result = await props.callAction("testConnection", { config: draft.value }) as TestConnectionResult;
    if (unmounted) return;
    testResult.value = {
      ok: Boolean(result?.ok),
      provider: typeof result?.provider === "string" ? result.provider : draft.value.provider,
      elapsedMs: typeof result?.elapsedMs === "number" ? result.elapsedMs : 0,
      resultCount: typeof result?.resultCount === "number" ? result.resultCount : 0,
    };
  } catch (cause) {
    if (!unmounted) testError.value = extractErrorMessage(cause);
  } finally {
    if (!unmounted) testing.value = false;
  }
}

watch(
  () => [
    draft.value.provider,
    draft.value.apiKey,
    draft.value.tavilyBaseUrl,
    draft.value.tavilyApiKey,
    draft.value.timeoutMs,
  ],
  () => {
    testResult.value = undefined;
    testError.value = "";
  },
);

onBeforeUnmount(() => {
  unmounted = true;
});
</script>

<style scoped lang="scss">
.webSearchPanel {
  display: grid;
  gap: var(--uiSpace8, 8px);

  .fullWidth {
    width: 100%;
  }

  .fieldHint {
    margin: var(--uiSpace4, 4px) 0 0;
    color: var(--uiTextSecondary, #52525b);
    font-size: var(--uiFontCaption, 11px);
    line-height: 1.5;
  }

  .testSection {
    display: grid;
    gap: var(--uiSpace8, 8px);
    margin: 0 0 var(--uiSpace12, 12px);
  }

  .testActions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8, 8px);
  }

  .testHint {
    color: var(--uiTextSecondary, #52525b);
    font-size: var(--uiFontCaption, 11px);
    line-height: 1.4;
  }

  .testStatus {
    margin: 0;
    padding: var(--uiSpace8, 8px) var(--uiSpace12, 12px);
    border-radius: 8px;
    font-size: var(--uiFontLabel, 12px);
    line-height: 1.5;

    &.isSuccess {
      background: var(--uiSuccessTint, #e8f9eb);
      color: var(--uiSuccessText, #057836);
    }

    &.isError {
      background: var(--uiDangerTint, #ffeff0);
      color: var(--uiDangerText, #a6344c);
    }
  }
}
</style>

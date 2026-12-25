<template>
  <section class="webSearchPanel" :aria-busy="testing">
    <form class="searchForm" @submit.prevent>
      <formField label="搜索服务">
        <selectBox
          class="fullWidth"
          :modelValue="draft.provider"
          fitInputWidth
          :disabled="disabled || testing"
          ariaLabel="搜索服务"
          @update:modelValue="setProvider($event)">
          <selectOption label="DuckDuckGo（免 Key）" value="duckduckgo" />
          <selectOption label="Coda（按次扣积分）" value="coda" />
          <selectOption label="DeepSeek" value="antigravity" />
          <selectOption label="Tavily" value="tavily" />
        </selectBox>
        <p v-if="draft.provider === 'coda'" class="fieldHint" role="status">{{ codaHint }}</p>
      </formField>

      <formField v-if="draft.provider === 'antigravity'" label="DeepSeek API Key">
        <textInput
          :modelValue="draft.apiKey"
          type="password"
          showPassword
          dir="ltr"
          autocomplete="off"
          :disabled="disabled || testing"
          placeholder="请输入官方 DeepSeek API Key"
          @update:modelValue="setStringField('apiKey', $event)" />
      </formField>

      <template v-if="draft.provider === 'tavily'">
        <formField label="Tavily Base URL">
          <textInput
            :modelValue="draft.tavilyBaseUrl"
            type="url"
            dir="ltr"
            :disabled="disabled || testing"
            placeholder="https://api.tavily.com"
            @update:modelValue="setStringField('tavilyBaseUrl', $event)" />
          <p class="fieldHint">默认为 Tavily 官方地址；使用兼容服务时填写公开 HTTPS 根地址，请求发往该地址下的 /search 且不跟随重定向。</p>
        </formField>
        <formField label="Tavily API Key">
          <textInput
            :modelValue="draft.tavilyApiKey"
            type="password"
            showPassword
            dir="ltr"
            autocomplete="off"
            :disabled="disabled || testing"
            placeholder="请输入 Tavily API Key"
            @update:modelValue="setStringField('tavilyApiKey', $event)" />
        </formField>
      </template>

      <div v-if="draft.provider !== 'coda'" class="testSection">
        <div class="testActions">
          <actionButton
            variant="secondary"
            size="medium"
            compactTouch
            :loading="testing"
            :disabled="disabled || testing"
            @click="runTestConnection">
            {{ testing ? "测试中…" : "测试连接" }}
          </actionButton>
          <span class="testHint">使用当前表单配置发起 1 条连通性搜索（不自动保存）。</span>
        </div>
        <inlineAlert
          v-if="testResult"
          type="success"
          showIcon
          :title="`连接成功（${providerLabels[testResult.provider] ?? testResult.provider} · 耗时 ${testResult.elapsedMs} ms · 返回 ${testResult.resultCount} 条结果）`" />
        <inlineAlert v-if="testError" type="error" showIcon :title="testError" />
      </div>

      <formField v-if="draft.provider !== 'coda'" label="默认搜索深度">
        <selectBox
          class="fullWidth"
          :modelValue="draft.defaultDepth"
          fitInputWidth
          :disabled="disabled || testing"
          ariaLabel="默认搜索深度"
          @update:modelValue="setDepth($event)">
          <selectOption label="基础（basic）" value="basic" />
          <selectOption label="深度（advanced）" value="advanced" />
        </selectBox>
        <p class="fieldHint">调用 web_search 未显式指定 depth 时使用；当前仅 Tavily 原生区分搜索深度。</p>
      </formField>

      <formField label="默认排除域名">
        <textInput
          :modelValue="draft.defaultExcludeDomains"
          type="textarea"
          :rows="3"
          :disabled="disabled || testing"
          placeholder="每行或逗号分隔输入公开域名，如 example.com"
          @update:modelValue="setStringField('defaultExcludeDomains', $event)" />
        <p class="fieldHint">全局默认排除域名（最多 20 个公开域名），每次搜索自动与参数中的 excludeDomains 合并过滤。</p>
      </formField>

      <div class="numberFieldGrid">
        <formField label="最多返回结果">
          <numberInput
            :modelValue="draft.maxResults"
            :min="1"
            :max="20"
            :step="1"
            :precision="0"
            :disabled="disabled || testing"
            aria-label="最多返回结果"
            @update:modelValue="setNumberField('maxResults', $event, 8, 1, 20)" />
        </formField>

        <formField v-if="draft.provider !== 'coda'" label="超时（毫秒）">
          <numberInput
            :modelValue="draft.timeoutMs"
            :min="1000"
            :max="60000"
            :step="1000"
            :precision="0"
            :disabled="disabled || testing"
            aria-label="超时（毫秒）"
            @update:modelValue="setNumberField('timeoutMs', $event, 30000, 1000, 60000)" />
        </formField>
      </div>
    </form>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import actionButton from "@/components/ui/actionButton.vue";
import formField from "@/components/ui/formField.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import numberInput from "@/components/ui/numberInput.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import type { CodaSearchStatus } from "@coda/contracts/webSearch";
import { codaSearchHint, loadCodaSearch } from "./codaSearch";

type SearchProvider = "duckduckgo" | "coda" | "antigravity" | "tavily";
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
  coda: "Coda",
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

function readProvider(value: unknown): SearchProvider {
  return value === "coda" || value === "antigravity" || value === "tavily" ? value : "duckduckgo";
}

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
  const provider = readProvider(source.provider);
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

const codaStatus = ref<CodaSearchStatus>();
const codaHint = computed(() => codaStatus.value ? codaSearchHint(codaStatus.value) : "正在查询价格…");
watch(() => draft.value.provider, async provider => {
  if (provider !== "coda") return;
  codaStatus.value = undefined;
  const status = await loadCodaSearch().then(value => value.coda, (): CodaSearchStatus => ({ state: "unknown" }));
  if (!unmounted) codaStatus.value = status;
}, { immediate: true });

function emitDraft(patch: Partial<SearchPanelConfig>) {
  emit("update:modelValue", { ...draft.value, ...patch });
}

function setProvider(value: unknown) {
  emitDraft({ provider: readProvider(value) });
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
  display: flex;
  flex-direction: column;
  min-width: 0;

  .searchForm {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .fullWidth {
    width: 100%;
  }

  .fieldHint {
    margin: var(--uiSpace4) 0 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .testSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    margin: 0 0 var(--uiSpace16);
  }

  .testActions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .testHint {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .numberFieldGrid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--uiSpace12);

    :deep(.formField) {
      margin-bottom: 0;
    }

    @media (max-width: 640px) {
      grid-template-columns: minmax(0, 1fr);
    }
  }
}
</style>

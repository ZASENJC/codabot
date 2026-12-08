<template>
  <div class="harnessPanel" :aria-busy="loading || saving">
    <div class="settingSubTitle">远程联调</div>
    <div class="settingRow">
      <div class="settingRowText">
        <label for="harnessLinkReviewModel" class="settingRowTitle">智能允许的判断模型</label>
        <span class="settingRowDesc">联调选「智能允许」时，规则没有拦下的本机命令交给这个模型判断能否直接执行；拿不准、出错或超时都改为弹卡请你确认。不选就不能用智能允许。</span>
      </div>
      <div class="settingRowControl">
        <selectBox
          id="harnessLinkReviewModel"
          :modelValue="modelId"
          class="modelSelect"
          filterable
          placeholder="未选择（智能允许不可用）"
          :disabled="loading || saving || unavailable"
          ariaLabel="选择智能允许的判断模型"
          @update:modelValue="save">
          <selectOption value="" label="未选择（智能允许不可用）" />
          <selectOption
            v-for="model in choices"
            :key="model.modelId"
            :value="model.modelId"
            :label="model.label" />
        </selectBox>
      </div>
    </div>
    <inlineAlert v-if="error" :title="error" type="error" showIcon />
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { ensureAiModelsLoaded, modelChoices } from "@/stores/settings";

// Harness 模块设置（设计 harnessRemoteLinkDesign §16.4）：远程联调「智能允许」用的判断模型，存在本机运行时的 `<data>/harness/linkConfig.json`。
type LinkConfig = { reviewModelId: string | null };

const endpoint = "/api/harness/remote/link/config";
const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const modelId = ref("");
const loading = ref(false);
const saving = ref(false);
const unavailable = ref(false);
const error = ref("");
const lifetime = new AbortController();

// 已选的模型不在当前列表里（供应商被移除、账号变了）时仍列出来，免得看起来像没选。
const choices = computed(() => {
  const list = modelChoices.value.map(model => ({ modelId: model.modelId, label: model.label }));
  if (modelId.value && !list.some(model => model.modelId === modelId.value)) list.unshift({ modelId: modelId.value, label: `${modelId.value}（当前不可用）` });
  return list;
});

async function request(method: "GET" | "POST", body?: LinkConfig): Promise<LinkConfig> {
  const response = await fetch(endpoint, {
    method,
    headers: body ? { ...headers, "Content-Type": "application/json" } : headers,
    body: body ? JSON.stringify(body) : undefined,
    signal: lifetime.signal,
  });
  const result = await response.json().catch(() => null) as { data?: LinkConfig; message?: unknown } | null;
  if (!response.ok || !result?.data) {
    throw Object.assign(new Error(typeof result?.message === "string" && result.message ? result.message : `请求失败（${response.status}）`), { status: response.status });
  }
  return result.data;
}

async function load() {
  loading.value = true;
  error.value = "";
  try {
    modelId.value = (await request("GET")).reviewModelId ?? "";
  } catch (cause) {
    if (lifetime.signal.aborted) return;
    const status = (cause as { status?: number }).status;
    unavailable.value = status === 404 || status === 403;
    error.value = unavailable.value ? "Harness 模块未启用或当前设备不能修改这项设置" : (cause as Error).message;
  } finally {
    loading.value = false;
  }
}

async function save(value: unknown) {
  const next = String(value ?? "").trim();
  if (saving.value || next === modelId.value) return;
  const previous = modelId.value;
  modelId.value = next;
  saving.value = true;
  error.value = "";
  try {
    modelId.value = (await request("POST", { reviewModelId: next || null })).reviewModelId ?? "";
  } catch (cause) {
    if (lifetime.signal.aborted) return;
    modelId.value = previous;
    error.value = (cause as Error).message;
  } finally {
    saving.value = false;
  }
}

onMounted(() => {
  ensureAiModelsLoaded();
  void load();
});
onUnmounted(() => lifetime.abort());
</script>

<style scoped lang="scss">
.harnessPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;

  .modelSelect {
    width: min(260px, 100%);
  }
}
</style>

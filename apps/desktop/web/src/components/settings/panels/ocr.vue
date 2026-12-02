<template>
  <form class="ocrPanel" :aria-busy="loading || saving" @submit.prevent="save">
    <div class="settingRow">
      <div class="settingRowText">
        <label for="ocrEngine" class="settingRowTitle">OCR 引擎</label>
        <span v-if="systemSupported" class="statusHint ok">
          <icon-circle-check :size="14" aria-hidden="true" />
          <span>检测到 {{ capabilities?.systemOcr.label || "macOS 实况文本 (Vision)" }} 引擎可用。系统 OCR 直接调用系统底层能力，速度最快，但准确率受系统版本影响。</span>
        </span>
        <span v-else-if="capabilities" class="statusHint warn">
          <icon-alert-triangle :size="14" aria-hidden="true" />
          <span>{{ capabilities.systemOcr.reason || "当前平台暂未检测到系统 OCR 引擎，将使用多模态大模型 OCR。" }}</span>
        </span>
      </div>
      <div class="settingRowControl engineControls">
        <selectBox
          id="ocrEngine"
          :modelValue="draft.engine"
          class="engineSelect"
          :disabled="!canConfigure || saving"
          ariaLabel="选择默认 OCR 引擎"
          @update:modelValue="value => (draft.engine = value as OcrEngine)">
          <selectOption value="system" label="System OCR（系统级快速识别）" :disabled="!systemSupported" />
          <selectOption value="vision" label="多模态大模型 OCR（公式精翻）" />
        </selectBox>
        <actionButton variant="secondary" size="medium" compactTouch :loading="loading" :disabled="saving" @click="refresh()">刷新</actionButton>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <label for="ocrLanguage" class="settingRowTitle">识别语言</label>
        <span class="settingRowDesc">系统 OCR 优先识别语种；选「自动检测」时支持中英混排自动识别。</span>
      </div>
      <div class="settingRowControl">
        <selectBox
          id="ocrLanguage"
          :modelValue="draft.language"
          class="langSelect"
          :disabled="!canConfigure || saving"
          ariaLabel="选择 OCR 识别语言"
          @update:modelValue="value => (draft.language = String(value || 'auto'))">
          <selectOption
            v-for="item in languageOptions"
            :key="item.value"
            :value="item.value"
            :label="item.label" />
        </selectBox>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">基础审校：中文遣词造句标黄标红</span>
        <span class="settingRowDesc">系统快速识别后交由可选多模态模型对照原图标红错漏字、标黄不合理中文表达；未配置模型时自动提醒。</span>
      </div>
      <div class="settingRowControl">
        <label class="toggleWrap">
          <input v-model="draft.proofreadEnabled" type="checkbox" :disabled="!canConfigure || saving" />
          <span>{{ draft.proofreadEnabled ? "默认开启" : "默认跳过" }}</span>
        </label>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <label for="ocrVisionModel" class="settingRowTitle">多模态审校模型（可选）</label>
        <span v-if="draft.proofreadEnabled && !draft.visionModelId" class="statusHint warn">
          <icon-alert-triangle :size="14" aria-hidden="true" />
          <span>尚未配置多模态审校模型：运行 OCR 工作流时将仅保留系统识别底本并提示提醒。</span>
        </span>
        <span v-else class="settingRowDesc">留空表示暂不绑定，可在发起 OCR 工作流时临时选择。</span>
      </div>
      <div class="settingRowControl">
        <selectBox
          id="ocrVisionModel"
          :modelValue="draft.visionModelId || ''"
          class="modelSelect"
          filterable
          clearable
          placeholder="未配置（仅系统 OCR 并提醒）"
          :disabled="!canConfigure || saving"
          ariaLabel="选择多模态审校模型"
          @update:modelValue="onSelectVisionModel">
          <selectOption value="" label="未配置（暂不使用多模态审校）" />
          <selectOption
            v-for="model in modelChoices"
            :key="model.modelId"
            :value="model.modelId"
            :label="model.label" />
        </selectBox>
      </div>
    </div>

    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">高阶步骤：三大模型三审三校一致表决</span>
        <span class="settingRowDesc">基于已有底本配置 3 个大模型独立审校并匿名交叉投票，自动合入一致表决版本。</span>
      </div>
      <div class="settingRowControl threePassTop">
        <label class="toggleWrap">
          <input v-model="draft.threePassEnabled" type="checkbox" :disabled="!canConfigure || saving" />
          <span>{{ draft.threePassEnabled ? "默认开启" : "按需开启" }}</span>
        </label>
        <selectBox
          :modelValue="draft.consensusRule"
          class="ruleSelect"
          :disabled="!canConfigure || saving"
          ariaLabel="三审三校一致表决规则"
          @update:modelValue="value => (draft.consensusRule = value === 'unanimous' ? 'unanimous' : 'majority')">
          <selectOption value="majority" label="多数一致 (≥2/3)" />
          <selectOption value="unanimous" label="全票一致 (3/3)" />
        </selectBox>
      </div>
    </div>

    <div class="seatsGrid">
      <div v-for="(seat, idx) in draft.threePassSeats" :key="seat.seatId" class="seatRow">
        <span class="seatRole">{{ seat.role }}</span>
        <selectBox
          :modelValue="seat.modelId"
          class="seatSelect"
          filterable
          clearable
          placeholder="选择大模型"
          :disabled="!canConfigure || saving"
          :ariaLabel="`选择${seat.role}模型`"
          @update:modelValue="value => onSelectSeatModel(idx, value)">
          <selectOption value="" label="未配置" />
          <selectOption
            v-for="model in modelChoices"
            :key="model.modelId"
            :value="model.modelId"
            :label="model.label" />
        </selectBox>
      </div>
    </div>

    <div class="footerBar">
      <inlineAlert v-if="error" :title="error" type="error" showIcon />
      <inlineAlert v-else-if="savedNotice" title="OCR 配置已保存" type="success" showIcon />
      <actionButton
        variant="ink"
        size="medium"
        compactTouch
        nativeType="submit"
        :disabled="!canConfigure || loading || !changed"
        :loading="saving">
        保存配置
      </actionButton>
    </div>
  </form>
</template>

<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import axios from "axios";
import { IconAlertTriangle, IconCircleCheck } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { ensureAiModelsLoaded, modelChoices } from "@/stores/settings";

type OcrEngine = "system" | "vision";
type OcrSeat = { seatId: string; role: string; modelId: string; customProviderId?: string };
type OcrConfig = {
  engine: OcrEngine;
  language: string;
  proofreadEnabled: boolean;
  visionModelId?: string;
  visionCustomProviderId?: string;
  threePassEnabled: boolean;
  consensusRule: "majority" | "unanimous";
  threePassSeats: OcrSeat[];
};
type OcrCapabilities = {
  platform: string;
  canConfigure: boolean;
  systemOcr: {
    supported: boolean;
    engine: string;
    platform: string;
    label: string;
    languages: string[];
    reason?: string;
  };
  config: OcrConfig;
};

const defaultSeats = (): OcrSeat[] => [
  { seatId: "pass1", role: "一审·校勘忠实", modelId: "" },
  { seatId: "pass2", role: "二审·遣词逻辑", modelId: "" },
  { seatId: "pass3", role: "三审·终审统一", modelId: "" },
];

const headers = { "x-coda-workspace": "1" };
const capabilities = ref<OcrCapabilities>();
const draft = ref<OcrConfig>({
  engine: "system",
  language: "auto",
  proofreadEnabled: true,
  visionModelId: "",
  threePassEnabled: false,
  consensusRule: "majority",
  threePassSeats: defaultSeats(),
});
const loading = ref(false);
const saving = ref(false);
const error = ref("");
const savedNotice = ref(false);
const lifetime = new AbortController();

const languageLabels: Record<string, string> = {
  auto: "自动检测（中英混排推荐）",
  "zh-Hans": "简体中文",
  "zh-Hant": "繁體中文",
  "en-US": "English",
  "ja-JP": "日本語",
  "ko-KR": "한국어",
  "fr-FR": "Français",
  "ru-RU": "Русский",
};

const systemSupported = computed(() => capabilities.value?.systemOcr.supported === true);
const canConfigure = computed(() => capabilities.value?.canConfigure === true);
const languageOptions = computed(() => {
  const list = capabilities.value?.systemOcr.languages?.length
    ? capabilities.value.systemOcr.languages
    : ["auto", "zh-Hans", "zh-Hant", "en-US", "ja-JP", "ko-KR"];
  return list.map(value => ({ value, label: languageLabels[value] ?? value }));
});
const changed = computed(() => {
  if (!capabilities.value) return false;
  return JSON.stringify(normalizeForCompare(draft.value)) !== JSON.stringify(normalizeForCompare(capabilities.value.config));
});

function normalizeForCompare(cfg: OcrConfig) {
  return {
    ...cfg,
    visionModelId: cfg.visionModelId || "",
    visionCustomProviderId: cfg.visionCustomProviderId || "",
    threePassSeats: (cfg.threePassSeats || defaultSeats()).map(s => ({
      seatId: s.seatId,
      role: s.role,
      modelId: s.modelId || "",
      customProviderId: s.customProviderId || "",
    })),
  };
}

function onSelectVisionModel(value: unknown) {
  const id = typeof value === "string" ? value.trim() : "";
  draft.value.visionModelId = id;
  const matched = modelChoices.value.find(m => m.modelId === id);
  draft.value.visionCustomProviderId = matched?.customProviderId || undefined;
}

function onSelectSeatModel(index: number, value: unknown) {
  const seat = draft.value.threePassSeats[index];
  if (!seat) return;
  const id = typeof value === "string" ? value.trim() : "";
  seat.modelId = id;
  const matched = modelChoices.value.find(m => m.modelId === id);
  seat.customProviderId = matched?.customProviderId || undefined;
}

function messageOf(cause: unknown) {
  return axios.isAxiosError(cause)
    ? cause.response?.data?.message || cause.message
    : cause instanceof Error
      ? cause.message
      : "OCR 配置操作失败";
}

async function refresh(initial = false) {
  loading.value = true;
  error.value = "";
  try {
    const { data } = await axios.get("/api/ocr/capabilities", { headers, signal: lifetime.signal });
    if (data.code !== 200) throw new Error(data.message);
    capabilities.value = data.data;
    if (initial && capabilities.value) {
      const c = capabilities.value.config;
      draft.value = {
        engine: c.engine,
        language: c.language || "auto",
        proofreadEnabled: c.proofreadEnabled !== false,
        visionModelId: c.visionModelId || "",
        visionCustomProviderId: c.visionCustomProviderId || undefined,
        threePassEnabled: c.threePassEnabled === true,
        consensusRule: c.consensusRule === "unanimous" ? "unanimous" : "majority",
        threePassSeats: c.threePassSeats?.length === 3
          ? c.threePassSeats.map(s => ({ ...s }))
          : defaultSeats(),
      };
    }
  } catch (cause) {
    if (!lifetime.signal.aborted && !axios.isCancel(cause)) {
      error.value = messageOf(cause);
    }
  } finally {
    loading.value = false;
  }
}

async function save() {
  if (saving.value || !canConfigure.value) return;
  saving.value = true;
  error.value = "";
  savedNotice.value = false;
  try {
    const payload = {
      ...draft.value,
      visionModelId: draft.value.visionModelId || "",
      visionCustomProviderId: draft.value.visionCustomProviderId || "",
    };
    const { data } = await axios.post("/api/ocr/config", payload, { headers, signal: lifetime.signal });
    if (data.code !== 200) throw new Error(data.message);
    await refresh(true);
    savedNotice.value = true;
    window.dispatchEvent(new Event("coda:ocr-config-updated"));
  } catch (cause) {
    if (!axios.isCancel(cause)) error.value = messageOf(cause);
  } finally {
    saving.value = false;
  }
}

onMounted(() => {
  ensureAiModelsLoaded();
  void refresh(true);
});
onUnmounted(() => lifetime.abort());
</script>

<style scoped lang="scss">
.ocrPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;

  .settingRow {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace12) 0;

    .settingRowText {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      min-width: 0;
      flex: 1;

      .settingRowTitle {
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        font-weight: 500;
        color: var(--uiTextPrimary);
      }

      .settingRowDesc {
        font-size: var(--uiFontLabel);
        color: var(--uiTextSecondary);
        line-height: var(--uiLineLabel);
      }

      .statusHint {
        display: inline-flex;
        align-items: flex-start;
        gap: var(--uiSpace6);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);

        svg {
          flex-shrink: 0;
          margin-top: 2px;
        }

        &.ok {
          color: var(--uiSuccessText);

          svg {
            color: var(--uiSuccessIcon);
          }
        }

        &.warn {
          color: var(--uiWarningText);

          svg {
            color: var(--uiWarningIcon);
          }
        }
      }
    }

    .settingRowControl {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      flex-shrink: 0;

      .engineSelect {
        width: 210px;
      }

      .langSelect,
      .modelSelect {
        width: 230px;
      }

      .ruleSelect {
        width: 148px;
      }

      .toggleWrap {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        color: var(--uiTextSecondary);
        cursor: pointer;
        white-space: nowrap;
      }
    }
  }

  .seatsGrid {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    box-shadow: var(--uiSurfaceRim);

    .seatRow {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);

      .seatRole {
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 500;
        color: var(--uiTextPrimary);
        white-space: nowrap;
      }

      .seatSelect {
        width: 260px;
      }
    }
  }

  .footerBar {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: var(--uiSpace12);
    padding-top: var(--uiSpace4);
  }
}
</style>

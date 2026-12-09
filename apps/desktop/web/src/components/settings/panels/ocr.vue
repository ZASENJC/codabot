<template>
  <form class="ocrPanel" :aria-busy="loading || saving" @submit.prevent="save">
    <div class="settingSubTitle">识别引擎</div>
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

    <div class="settingSubTitle">基础审校</div>
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">中文遣词造句标黄标红</span>
        <span class="settingRowDesc">系统快速识别后交由可选多模态模型对照原图标红错漏字、标黄不合理中文表达；未配置模型时自动提醒。</span>
      </div>
      <div class="settingRowControl">
        <span class="settingTag">{{ draft.proofreadEnabled ? "默认开启" : "默认跳过" }}</span>
        <toggleSwitch
          v-model="draft.proofreadEnabled"
          :disabled="!canConfigure || saving"
          aria-label="默认开启基础审校" />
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
          defaultFirstOption
          placeholder="未配置（仅系统 OCR 并提醒）"
          noDataText="当前站点没有可用模型"
          noMatchText="没有匹配的模型"
          :disabled="!canConfigure || saving"
          ariaLabel="选择多模态审校模型"
          @update:modelValue="onSelectVisionModel"
          @visibleChange="visible => visible && ensureAiModelsLoaded()">
          <template v-if="draft.visionModelId" #prefix>
            <modelIcon :model="draft.visionModelId" :size="14" />
          </template>
          <selectOption value="" label="未配置（暂不使用多模态审校）" />
          <selectGroup v-for="group in aiModelGroups" :key="group.id" :label="group.label">
            <selectOption
              v-for="model in group.models"
              :key="model.modelId"
              :value="model.modelId"
              :label="model.label">
              <div class="ocrModelOptionRow">
                <modelIcon :model="model.modelId" :size="15" />
                <span class="ocrModelOptionName">{{ model.label }}</span>
              </div>
            </selectOption>
          </selectGroup>
        </selectBox>
      </div>
    </div>

    <div class="settingSubTitle">三审三校表决</div>
    <div class="settingRow">
      <div class="settingRowText">
        <span class="settingRowTitle">三大模型三审三校一致表决</span>
        <span class="settingRowDesc">基于已有底本配置 3 个大模型独立审校并匿名交叉投票，自动合入一致表决版本。</span>
      </div>
      <div class="settingRowControl threePassTop">
        <span class="settingTag">{{ draft.threePassEnabled ? "默认开启" : "按需开启" }}</span>
        <toggleSwitch
          v-model="draft.threePassEnabled"
          :disabled="!canConfigure || saving"
          aria-label="默认开启三大模型三审三校" />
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
          defaultFirstOption
          placeholder="选择大模型"
          noDataText="当前站点没有可用模型"
          noMatchText="没有匹配的模型"
          :disabled="!canConfigure || saving"
          :ariaLabel="`选择${seat.role}模型`"
          @update:modelValue="value => onSelectSeatModel(idx, value)"
          @visibleChange="visible => visible && ensureAiModelsLoaded()">
          <template v-if="seat.modelId" #prefix>
            <modelIcon :model="seat.modelId" :size="14" />
          </template>
          <selectOption value="" label="未配置" />
          <selectGroup v-for="group in aiModelGroups" :key="group.id" :label="group.label">
            <selectOption
              v-for="model in group.models"
              :key="model.modelId"
              :value="model.modelId"
              :label="model.label">
              <div class="ocrModelOptionRow">
                <modelIcon :model="model.modelId" :size="15" />
                <span class="ocrModelOptionName">{{ model.label }}</span>
              </div>
            </selectOption>
          </selectGroup>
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
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import axios from "axios";
import { IconAlertTriangle, IconCircleCheck } from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { aiModelGroups, ensureAiModelsLoaded, modelChoices } from "@/stores/settings";

const props = withDefaults(defineProps<{ visible?: boolean }>(), { visible: true });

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
watch(() => props.visible, visible => {
  if (visible && capabilities.value && !changed.value && !saving.value) void refresh(true);
});
onUnmounted(() => lifetime.abort());
</script>

<style scoped lang="scss">
.ocrPanel {
  display: flex;
  flex-direction: column;
  min-width: 0;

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

  .engineSelect {
    width: min(210px, 100%);
  }

  .langSelect,
  .modelSelect {
    width: min(230px, 100%);
  }

  .ruleSelect {
    width: min(148px, 100%);
  }

  .seatsGrid {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    margin-top: var(--uiSpace4);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    box-shadow: none;

    .seatRow {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8) var(--uiSpace12);

      .seatRole {
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 500;
        color: var(--uiTextPrimary);
        white-space: nowrap;
      }

      .seatSelect {
        width: min(260px, 100%);
      }
    }
  }

  .footerBar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: var(--uiSpace12);
    padding-top: var(--uiSpace12);
  }

  @media (max-width: 640px) {
    .seatsGrid .seatRow {
      flex-direction: column;
      align-items: stretch;

      .seatSelect {
        width: 100%;
      }
    }
  }
}

.ocrModelOptionRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-width: 0;

  > :deep(svg),
  > :deep(.modelIcon) {
    flex-shrink: 0;
  }

  .ocrModelOptionName {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}
</style>

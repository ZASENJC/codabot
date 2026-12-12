<template>
  <div class="acpQuestionCard" role="region" :aria-label="heading">
    <div class="questionHead">
      <icon-message-question class="questionIcon" :size="16" aria-hidden="true" />
      <span>{{ heading }}</span>
    </div>
    <p v-if="note" class="questionNote">{{ note }}</p>

    <div v-for="(field, index) in fields" :key="field.key" class="questionField">
      <template v-if="field.kind !== 'boolean'">
        <div :id="`${uid}-${field.key}`" class="fieldTitle">
          <span v-if="fields.length > 1" class="fieldIndex">{{ index + 1 }}.</span>
          <span>{{ field.title }}</span>
          <span v-if="field.kind === 'multi'" class="fieldHint">可多选</span>
        </div>
        <p v-if="field.description && !field.otherKey" class="fieldDesc">{{ field.description }}</p>
      </template>

      <div
        v-if="field.choices.length"
        class="choiceList"
        :role="field.kind === 'multi' ? 'group' : 'radiogroup'"
        :aria-labelledby="`${uid}-${field.key}`">
        <button
          v-for="item in field.choices"
          :key="String(item.value)"
          type="button"
          class="choiceRow"
          :class="{ selected: isPicked(field, item) }"
          :role="field.kind === 'multi' ? 'checkbox' : 'radio'"
          :aria-checked="isPicked(field, item)"
          :disabled="busy || isCapped(field, item)"
          @click="pick(field, item)">
          <span class="choiceLabel">{{ item.label }}</span>
          <span v-if="item.recommended" class="choiceTag">推荐</span>
          <icon-check v-if="isPicked(field, item)" class="choiceCheck" :size="14" aria-hidden="true" />
        </button>
      </div>
      <checkBox v-else-if="field.kind === 'boolean'" v-model="values[field.key]" :disabled="busy">{{ field.title }}</checkBox>
      <textInput
        v-else
        v-model="values[field.key]"
        size="small"
        :maxlength="field.maxLength"
        :disabled="busy"
        :placeholder="field.kind === 'text' ? '输入回答' : '输入数字'"
        :aria-labelledby="`${uid}-${field.key}`"
        @keydown.enter.prevent="submit" />

      <textInput
        v-if="field.otherKey"
        v-model="values[field.otherKey]"
        size="small"
        :disabled="busy"
        placeholder="其他回答（可选）"
        :aria-label="`${field.title}：其他回答`"
        @keydown.enter.prevent="submit" />
    </div>

    <div class="questionActions">
      <actionButton v-if="fields.length" variant="ink" size="small" :disabled="busy || !ready" @click="submit">提交回答</actionButton>
      <actionButton size="small" :disabled="busy" @click="reply('decline')">跳过</actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, reactive, ref, useId } from "vue";
import { IconCheck, IconMessageQuestion } from "@tabler/icons-vue";
import type { AcpElicitRequest } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import {
  buildElicitContent,
  canSubmitElicit,
  initialElicitValues,
  parseElicitForm,
  type ElicitChoice,
  type ElicitField,
} from "./acpElicitForm";

// ACP 内核的表单提问（`agy` 的 ask_question）：每题一组可点选的选项（推荐项带标记），配对的自由回答放在选项下方。
// 提交时按表单自己的键与值回给内核，跳过回 `decline`；回复中整张卡禁用，失败时由调用方提示、卡片保留。
const props = defineProps<{
  elicit: AcpElicitRequest;
  vendorLabel?: string;
  reply: (action: "accept" | "decline", content?: Record<string, unknown>) => Promise<void>;
}>();

const { components: { actionButton, checkBox, textInput } } = useHost();

const uid = useId();
const fields = computed(() => parseElicitForm(props.elicit.schema));
const values = reactive(initialElicitValues(fields.value, props.elicit.schema));
const busy = ref(false);
const ready = computed(() => canSubmitElicit(fields.value, values));

const questionCount = computed(() => fields.value.filter(field => field.choices.length).length);
const heading = computed(() => {
  const label = props.vendorLabel || "Antigravity";
  return questionCount.value > 1 ? `${label} 有 ${questionCount.value} 个问题` : `${label} 提问`;
});
// ACT: `agy` / `codex` 的默认套话消息与标题重复，不再重复显示；其他内核的说明照常显示。
const genericMessage = /^(?:the agent has (?:a|an|\d+) questions?\.?|codex 有 \d+ 个问题)$/iu;
const note = computed(() => {
  const message = props.elicit.message.trim();
  if (!fields.value.length) return message ? `${message}（这个提问的表单无法在这里填写，只能跳过）` : "这个提问的表单无法在这里填写，只能跳过。";
  return genericMessage.test(message) ? "" : message;
});

function isPicked(field: ElicitField, item: ElicitChoice): boolean {
  const current = values[field.key];
  return field.kind === "multi" ? Array.isArray(current) && current.includes(item.value) : current === item.value;
}

/** 多选已到上限时，没选中的选项不能再点。 */
function isCapped(field: ElicitField, item: ElicitChoice): boolean {
  const current = values[field.key];
  return field.kind === "multi" && field.maxItems !== undefined && Array.isArray(current)
    && current.length >= field.maxItems && !current.includes(item.value);
}

/** 单选再点一次取消，好只用「其他回答」作答。 */
function pick(field: ElicitField, item: ElicitChoice) {
  if (field.kind === "multi") {
    const current = Array.isArray(values[field.key]) ? (values[field.key] as unknown[]) : [];
    values[field.key] = current.includes(item.value) ? current.filter(value => value !== item.value) : [...current, item.value];
    return;
  }
  values[field.key] = values[field.key] === item.value ? undefined : item.value;
}

async function reply(action: "accept" | "decline", content?: Record<string, unknown>) {
  if (busy.value) return;
  busy.value = true;
  try {
    await props.reply(action, content);
  } finally {
    busy.value = false;
  }
}

function submit() {
  if (!ready.value) return;
  void reply("accept", buildElicitContent(fields.value, values));
}
</script>

<style lang="scss" scoped>
// 与授权卡同形：fillSubtle 底板、md 圆角、无描边，一张卡一个主按钮。选项行沿用列表的选中语法：
// 悬停 fillDefault，选中 fillStrong + 主文字 600 + 墨色对勾（设计规范 D69）。
.acpQuestionCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.questionHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  color: var(--uiTextPrimary);
  font-weight: 600;

  .questionIcon {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
  }
}

.questionNote,
.fieldDesc {
  margin: 0;
  color: var(--uiTextSecondary);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.questionField {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  min-width: 0;
}

.fieldTitle {
  color: var(--uiTextPrimary);
  font-weight: 500;
  white-space: pre-wrap;
  overflow-wrap: anywhere;

  .fieldIndex {
    margin-right: var(--uiSpace4);
    color: var(--uiTextTertiary);
    font-variant-numeric: tabular-nums;
  }

  .fieldHint {
    margin-left: var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    font-weight: 400;
  }
}

.choiceList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
}

.choiceRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-height: 36px;
  padding: var(--uiSpace6) var(--uiSpace12);
  border: none;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  &.selected {
    background: var(--uiFillStrong);
    font-weight: 600;
  }

  &:disabled {
    cursor: default;
    opacity: 0.55;
  }

  .choiceLabel {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .choiceTag {
    flex-shrink: 0;
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    line-height: var(--uiLineLabel);
  }

  .choiceCheck {
    flex-shrink: 0;
    color: var(--uiAccent);
  }
}

.questionActions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
}
</style>

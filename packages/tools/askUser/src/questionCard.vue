<template>
  <el-card class="questionCard" shadow="never" @keydown.stop @keyup.stop>
    <div class="questionHeader">
      <icon-message-question :size="18" />
      <span class="questionTitle">{{ title }}</span>
      <el-tag size="small" :type="answer && !skipped ? 'success' : 'info'">{{ statusText }}</el-tag>
    </div>
    <template v-if="tool.status === 'error'">
      <p class="questionText">表单暂时未生成，请 AI 重新整理。</p>
      <details v-if="tool.result" class="errorDetails">
        <summary>查看错误详情</summary>
        <pre class="errorText">{{ tool.result }}</pre>
      </details>
    </template>
    <p v-else-if="question" class="questionText">{{ question }}</p>
    <template v-if="waiting">
      <form-create v-if="formRules.length" v-model="formValues" v-model:api="formApi" :rule="formRules" :option="formOptions" />
      <template v-else>
        <el-checkbox-group v-if="options.length && isMultiple" v-model="selectedMultiple" class="questionOptions" :disabled="submitting" :aria-label="question">
          <el-checkbox v-for="option in options" :key="option" :value="option" border>{{ option }}</el-checkbox>
        </el-checkbox-group>
        <el-radio-group v-else-if="options.length" v-model="selected" class="questionOptions" :disabled="submitting" :aria-label="question">
          <el-radio v-for="option in options" :key="option" :value="option" border>{{ option }}</el-radio>
          <el-radio :value="customChoice" border>自行填写</el-radio>
        </el-radio-group>
        <el-input
          v-model="text"
          type="textarea"
          :autosize="{ minRows: 2, maxRows: 6 }"
          :disabled="submitting"
          :maxlength="8000"
          :placeholder="options.length ? '也可以直接回答或补充说明' : '输入你的回答'"
          aria-label="回答问题" />
        <el-text v-if="draftAnswer.length > 8000" type="danger">回答（含选项）不能超过 8000 字</el-text>
      </template>
      <div class="questionActions">
        <el-button class="inkPrimaryButton" :loading="submitting" :disabled="(!toolSessionId && !directory) || (formRules.length ? !formApi : !draftAnswer || draftAnswer.length > 8000)" @click="submitAnswer(false)">
          提交回答
        </el-button>
        <el-button :disabled="(!toolSessionId && !directory) || submitting" @click="submitAnswer(true)">跳过</el-button>
      </div>
    </template>
    <p v-else-if="answer" class="answerText">{{ answer }}</p>
  </el-card>
</template>

<script lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import axios from "axios";
import formCreate, { type Api, type Options, type Rule } from "@form-create/element-ui";
import {
  ElCard, ElTag, ElButton, ElText,
  ElMessage, ElForm, ElFormItem, ElRow, ElCol,
  ElInput, ElInputNumber, ElSwitch, ElSelect,
  ElOption, ElCheckbox, ElCheckboxGroup, ElRadio, ElRadioGroup,
} from "element-plus";
import "element-plus/es/components/base/style/css";
import "element-plus/es/components/card/style/css";
import "element-plus/es/components/tag/style/css";
import "element-plus/es/components/button/style/css";
import "element-plus/es/components/text/style/css";
import "element-plus/es/components/form/style/css";
import "element-plus/es/components/form-item/style/css";
import "element-plus/es/components/row/style/css";
import "element-plus/es/components/col/style/css";
import "element-plus/es/components/input/style/css";
import "element-plus/es/components/input-number/style/css";
import "element-plus/es/components/switch/style/css";
import "element-plus/es/components/select/style/css";
import "element-plus/es/components/option/style/css";
import "element-plus/es/components/checkbox/style/css";
import "element-plus/es/components/checkbox-group/style/css";
import "element-plus/es/components/radio/style/css";
import "element-plus/es/components/radio-group/style/css";
import { IconMessageQuestion } from "@tabler/icons-vue";
import type { ToolCall } from "@coda/tools-scaffold/runtime";

for (const component of [
  ElForm, ElFormItem, ElRow, ElCol, ElInput, ElInputNumber, ElSwitch,
  ElSelect, ElOption, ElCheckbox, ElCheckboxGroup, ElRadio, ElRadioGroup,
]) formCreate.component(component);
</script>

<script setup lang="ts">
const props = defineProps<{ tool: ToolCall; directory?: string; toolSessionId?: string }>();
const customChoice = "__codaCustomAnswer__";
const title = computed(() => props.tool.question?.title || (typeof props.tool.args?.title === "string" ? props.tool.args.title.trim() : "") || "请确认");
const selected = ref("");
const selectedMultiple = ref<string[]>([]);
const text = ref("");
const submitting = ref(false);
const submittedAnswer = ref("");
const submittedSkipped = ref(false);
const formApi = shallowRef<Api>();
const formValues = ref<Record<string, unknown>>({});
const formOptions = computed<Options>(() => ({ form: { labelPosition: "top", disabled: submitting.value }, submitBtn: false, resetBtn: false }));
const formRules = computed<Rule[]>(() => (props.tool.question?.fields ?? []).map(field => {
  const allowedOptions = new Set(field.options ?? []);
  const initialValue = field.type === "checkbox"
    ? (Array.isArray(field.defaultValue) ? field.defaultValue.filter((item): item is string => typeof item === "string" && allowedOptions.has(item)) : [])
    : field.type === "switch"
      ? (typeof field.defaultValue === "boolean" ? field.defaultValue : false)
      : field.type === "inputNumber"
        ? (typeof field.defaultValue === "number" ? field.defaultValue : undefined)
        : (typeof field.defaultValue === "string" && (!["radio", "select"].includes(field.type) || allowedOptions.has(field.defaultValue)) ? field.defaultValue : "");
  return {
    type: field.type === "textarea" ? "input" : field.type,
    field: field.field,
    title: field.title,
    value: initialValue,
    props: {
      placeholder: field.placeholder,
      ...(field.type === "textarea" ? { type: "textarea", autosize: { minRows: 2, maxRows: 6 } } : {}),
      ...(["input", "textarea"].includes(field.type) ? { maxlength: 8000 } : {}),
      ...(field.type === "select" ? { clearable: true } : {}),
    },
    options: field.options?.map(value => ({ label: value, value })),
    validate: field.required ? [{
      required: true,
      type: field.type === "checkbox" ? "array" : field.type === "inputNumber" ? "number" : field.type === "switch" ? "boolean" : "string",
      message: `请填写${field.title}`,
      ...(field.type === "checkbox" ? { min: 1 } : {}),
      ...(["input", "textarea"].includes(field.type) ? { whitespace: true } : {}),
    }] : [],
  };
}));
const question = computed(() => props.tool.question?.question ?? (typeof props.tool.args?.question === "string" ? props.tool.args.question : ""));
const isMultiple = computed(() => Boolean(props.tool.question?.multiple ?? props.tool.args?.multiple));
const options = computed(() => {
  const values = props.tool.question?.options ?? props.tool.args?.options;
  return Array.isArray(values) ? [...new Set(values.filter((value): value is string => typeof value === "string" && value.trim().length > 0))] : [];
});
watch([() => props.tool.question?.callId, options, isMultiple], () => {
  if (!isMultiple.value) {
    selected.value = "";
    return;
  }
  const rawDefaults = props.tool.question?.defaultValue ?? props.tool.args?.defaultValue;
  const allowed = new Set(options.value);
  selectedMultiple.value = Array.isArray(rawDefaults)
    ? [...new Set(rawDefaults.filter((value): value is string => typeof value === "string" && allowed.has(value)))]
    : [];
}, { immediate: true });
const toolResult = computed(() => {
  if (props.tool.status !== "success" || !props.tool.result) return;
  try {
    return JSON.parse(props.tool.result) as { answer?: unknown; skipped?: boolean };
  } catch { return; }
});
const skipped = computed(() => submittedSkipped.value || toolResult.value?.skipped === true);
const answer = computed(() => {
  if (submittedAnswer.value) return submittedAnswer.value;
  if (props.tool.status !== "success") return "";
  return typeof toolResult.value?.answer === "string" ? toolResult.value.answer : props.tool.result ?? "";
});
const waiting = computed(() => props.tool.status === "running" && !!props.tool.question?.callId && !answer.value);
const choiceAnswer = computed(() => isMultiple.value ? selectedMultiple.value.join("、") : (selected.value === customChoice ? "" : selected.value));
const draftAnswer = computed(() => [choiceAnswer.value, text.value.trim()].filter(Boolean).join("\n"));
const statusText = computed(() => {
  if (props.tool.status === "error") return "待重新生成";
  if (skipped.value) return "已跳过";
  if (answer.value) return "已回答";
  if (props.tool.status === "interrupted") return "已停止";
  return waiting.value ? "等待回答" : "提问记录";
});

async function submitAnswer(skip: boolean) {
  const callId = props.tool.question?.callId;
  const value = draftAnswer.value;
  if (!waiting.value || submitting.value || (!props.toolSessionId && !props.directory) || !callId) return;
  if (!skip && !formRules.value.length && (!value || value.length > 8000)) return;
  submitting.value = true;
  try {
    if (!skip && formRules.value.length && !(await formApi.value?.validate().catch(() => false))) return;
    const response = await axios.post(props.toolSessionId ? "/api/singleAgent/answer" : "/api/agent/answer", {
      ...(props.toolSessionId ? { sessionId: props.toolSessionId } : { directory: props.directory }),
      callId,
      ...(skip ? { skipped: true } : formRules.value.length ? { values: formApi.value!.formData() } : { answer: value }),
    }, { headers: { "x-coda-workspace": "1" } });
    if (response.data.code !== 200) throw new Error(response.data.message || "提交回答失败");
    submittedAnswer.value = response.data.data.answer;
    submittedSkipped.value = response.data.data.skipped === true;
  } catch (error) {
    const message = axios.isAxiosError(error) ? error.response?.data?.message : undefined;
    ElMessage.error(message || (error instanceof Error ? error.message : "提交回答失败"));
  } finally {
    submitting.value = false;
  }
}
</script>

<style scoped lang="scss">
.questionCard {
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

  .questionHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    .questionTitle {
      min-width: 0;
      color: var(--uiTextPrimary);
      font-weight: 600;
      overflow-wrap: anywhere;
    }

    .el-tag {
      margin-left: auto;
      flex-shrink: 0;
    }
  }

  .questionText,
  .answerText,
  .errorText {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .errorDetails {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);

    summary {
      cursor: pointer;
      border-radius: var(--uiRadiusSm);

      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);
      }
    }

    .errorText {
      max-height: 240px;
      margin-bottom: 0;
      overflow: auto;
      font-family: var(--uiFontMono);
    }
  }

  .questionOptions {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: var(--uiSpace8);
    margin-bottom: var(--uiSpace12);

    .el-radio,
    .el-checkbox {
      width: 100%;
      height: auto;
      margin: 0;
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusSm);

      :deep(.el-radio__label),
      :deep(.el-checkbox__label) {
        white-space: normal;
        overflow-wrap: anywhere;
      }
    }
  }

  .questionActions {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    margin-top: var(--uiSpace12);

    .el-button {
      margin: 0;
      border-radius: var(--uiRadiusFull);
    }

    .inkPrimaryButton.el-button {
      border: 0 !important;
      background: var(--uiInkFill) !important;
      color: var(--uiTextOnInk) !important;
      box-shadow: none !important;

      &:hover:not(.is-disabled) {
        background: var(--uiInkFillHover) !important;
        color: var(--uiTextOnInk) !important;
      }

      &:active:not(.is-disabled),
      &:focus-visible:not(.is-disabled) {
        outline: none;
        background: var(--uiInkFillPressed) !important;
        color: var(--uiTextOnInk) !important;
      }
    }
  }
}
</style>

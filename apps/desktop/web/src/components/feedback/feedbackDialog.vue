<template>
  <el-dialog
    v-model="visible"
    class="feedbackDialog"
    :class="{ isSending: sending }"
    width="420px"
    alignCenter
    appendToBody
    :closeOnClickModal="false"
    :closeOnPressEscape="!sending"
    :showClose="!sending"
    @closed="closeFeedback">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-message-report aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ error ? "报告给开发者" : "反馈" }}</span>
      <span class="dialogSubtitle">{{ error ? "说说刚才发生了什么，开发者会照着去修" : "遇到问题或有想法，都可以告诉开发者" }}</span>
    </template>
    <el-form labelPosition="top" :disabled="sending" @submit.prevent="submit">
      <p v-if="error" class="attachedError" :title="`${error.name}: ${error.message}`">
        <icon-bug :size="14" aria-hidden="true" />
        <span>已附上刚才的错误：{{ error.name }}: {{ error.message }}</span>
      </p>
      <el-form-item label="发生了什么" required>
        <el-input
          v-model="description"
          type="textarea"
          autofocus
          :autosize="{ minRows: 3, maxRows: 8 }"
          :maxlength="maxLength"
          placeholder="比如：点了运行之后画布卡住，一直没有输出" />
      </el-form-item>
      <el-form-item label="怎么触发的（选填）">
        <el-input
          v-model="steps"
          type="textarea"
          :autosize="{ minRows: 2, maxRows: 6 }"
          :maxlength="maxLength"
          placeholder="按顺序写下操作步骤，开发者能更快复现" />
      </el-form-item>
      <el-checkbox v-model="includeLogs">附带运行日志</el-checkbox>
      <details class="preview" @toggle="togglePreview">
        <summary>查看将发送的内容</summary>
        <pre v-if="preview">{{ JSON.stringify(preview, null, 2) }}</pre>
      </details>
      <p class="privacyNote">反馈不含账号信息；日志里的本机路径、链接参数和密钥已隐藏。</p>
      <el-alert v-if="failure" :title="failure" type="error" :closable="false" showIcon />
    </el-form>
    <!-- 提交时弹窗缩成卡片后显出的卡面；整个弹窗缩小一半，所以卡面用大一档的尺寸。 -->
    <div ref="face" class="sendFace" aria-hidden="true">
      <span class="faceIcon">
        <icon-circle-check v-if="sent" :size="48" />
        <icon-send v-else :size="48" />
      </span>
      <span class="faceText">{{ sent ? "已送达" : "正在发送…" }}</span>
    </div>
    <template #footer>
      <el-button :disabled="sending" @click="visible = false">取消</el-button>
      <el-button type="primary" :loading="sending" :aria-busy="sending" :disabled="!description.trim()" @click="submit">提交反馈</el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { ref, shallowRef, useTemplateRef, watch } from "vue";
import { ElMessage } from "element-plus";
import { IconBug, IconCircleCheck, IconMessageReport, IconSend } from "@tabler/icons-vue";
import { buildFeedbackReport, closeFeedback, submitFeedback, type FeedbackError, type FeedbackReport } from "@/lib/feedback";
import { foldIntoCard } from "./sendMotion";

// 反馈弹窗：从报错通知进入时附带那次错误，从用户菜单进入时不带。提交时弹窗缩成卡片，发送成功后滑出屏幕底部再关闭。
const { error } = defineProps<{ error?: FeedbackError }>();
const maxLength = 4000;

const visible = ref(true);
const description = ref("");
const steps = ref("");
const includeLogs = ref(true);
const sending = ref(false);
const sent = ref(false);
const failure = ref("");
const face = useTemplateRef<HTMLElement>("face");

const build = () => buildFeedbackReport({ description: description.value, steps: steps.value, includeLogs: includeLogs.value, error });
// 展开预览时取一份快照，提交时发送的就是这份；之后新产生的日志不会悄悄混进去。表单改动时快照跟着刷新。
const preview = shallowRef<FeedbackReport>();

function togglePreview(event: Event) {
  preview.value = (event.target as HTMLDetailsElement).open ? build() : undefined;
}

watch([description, steps, includeLogs], () => {
  if (preview.value) preview.value = build();
});

async function submit() {
  if (sending.value || !description.value.trim()) return;
  sending.value = true;
  failure.value = "";
  const report = preview.value ?? build();
  const motion = foldIntoCard(face.value?.closest<HTMLElement>(".el-dialog"), face.value);
  try {
    const [result] = await Promise.allSettled([submitFeedback(report), motion?.folded]);
    if (result.status === "rejected") {
      await motion?.unfold();
      failure.value = result.reason instanceof Error ? result.reason.message : "反馈没有发出，请稍后重试";
      return;
    }
    sent.value = true;
    await motion?.slideOut();
    visible.value = false;
    ElMessage.success("反馈已送达，谢谢你！");
  } finally {
    sending.value = false;
  }
}
</script>

<style scoped lang="scss">
.attachedError {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  margin: 0 0 var(--uiSpace16);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  > svg { flex-shrink: 0; color: var(--uiDangerIcon); }
  > span { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
}

.preview {
  margin-top: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  summary {
    width: fit-content;
    border-radius: var(--uiRadiusSm);
    cursor: pointer;

    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
  }

  pre {
    max-height: 200px;
    margin: var(--uiSpace8) 0 0;
    padding: var(--uiSpace12);
    overflow: auto;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
}

.privacyNote {
  margin: var(--uiSpace12) 0 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.el-alert { margin-top: var(--uiSpace12); }

// 卡面盖住整个弹窗（定位到 .el-dialog），平时透明且不响应指针，由 sendMotion 淡入。
.sendFace {
  position: absolute;
  inset: 0;
  z-index: 2;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace24);
  border-radius: var(--uiRadiusLg);
  background: var(--uiBgElevated);
  opacity: 0;
  pointer-events: none;

  .faceIcon {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 112px;
    height: 112px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandTint);
    color: var(--uiBrandFill);
  }

  .faceText {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontDisplay);
    font-weight: 600;
    line-height: var(--uiLineDisplay);
  }
}
</style>

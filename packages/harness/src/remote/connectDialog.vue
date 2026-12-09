<template>
  <modalDialog
    :modelValue="Boolean(flow)"
    :title="title"
    width="460px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => { if (!value) emit('close'); }">
    <p v-if="goalLabel && flow?.kind !== 'error'" class="dialogText">
      正在经跳板连接 <strong>{{ goalLabel }}</strong>：下面是途经的跳板主机，处理完后自动继续。
    </p>
    <template v-if="flow?.kind === 'trust'">
      <p class="dialogText">首次连接 <strong>{{ hostLabel }}</strong>，请核对服务器主机公钥指纹后再信任。</p>
      <dl class="keyFacts">
        <dt>密钥类型</dt>
        <dd>{{ flow.keyType }}</dd>
        <dt>SHA256 指纹</dt>
        <dd class="fingerprint" dir="ltr">{{ flow.fingerprint }}</dd>
      </dl>
      <p v-if="flow.knownHosts === 'match'" class="verdict ok" role="status">与本机 known_hosts 一致</p>
      <p v-else class="verdict muted">本机 known_hosts 中没有该主机的记录，无法交叉核对。</p>
    </template>

    <template v-else-if="flow?.kind === 'prompt'">
      <p class="dialogText">服务器 <strong>{{ hostLabel }}</strong> 要求补充认证信息。以下文字由服务器提供，请只在确认是登录该服务器时填写；答案只用于本次登录，不会保存。</p>
      <p v-if="flow.name" class="serverText">{{ flow.name }}</p>
      <p v-if="flow.instructions" class="serverText">{{ flow.instructions }}</p>
      <form id="remotePromptForm" class="promptForm" @submit.prevent="submitAnswers">
        <label v-for="(prompt, index) in flow.prompts" :key="index" class="fieldRow">
          <span class="fieldLabel serverText">{{ prompt.text }}</span>
          <input
            v-model="answers[index]"
            class="fieldInput"
            :type="prompt.echo ? 'text' : 'password'"
            autocomplete="off"
            spellcheck="false"
            :aria-label="prompt.text || `回答 ${index + 1}`" />
        </label>
      </form>
    </template>

    <template v-else-if="flow?.kind === 'changed'">
      <p class="verdict danger" role="alert">
        服务器主机公钥与已记录的指纹不一致，连接已被阻止。这可能是服务器重装，也可能是中间人攻击。
      </p>
      <p class="dialogText">{{ flow.message }}</p>
      <p v-if="canForget" class="dialogText">只有确认 <strong>{{ hostLabel }}</strong> 确实重装过，才可忘记它的旧指纹并重新核对。</p>
    </template>

    <template v-else-if="flow?.kind === 'error'">
      <p class="verdict danger" role="alert">{{ flow.message }}</p>
    </template>

    <template #footer>
      <actionButton variant="ghost" size="small" @click="emit('close')">{{ flow?.kind === "error" ? "关闭" : "取消" }}</actionButton>
      <actionButton v-if="flow?.kind === 'trust'" variant="ink" size="small" :loading="busy" @click="emit('trust', flow.fingerprint)">
        {{ goalLabel ? "信任并继续" : "信任并连接" }}
      </actionButton>
      <actionButton
        v-else-if="flow?.kind === 'prompt'"
        variant="ink"
        size="small"
        :loading="busy"
        @click="submitAnswers">
        提交
      </actionButton>
      <actionButton v-else-if="flow?.kind === 'changed' && canForget" variant="danger" size="small" :loading="busy" @click="emit('forget')">
        忘记旧指纹并重新连接
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useHost } from "../host";
import type { ConnectFlowState } from "./connectFlow";

const { components: { modalDialog, actionButton } } = useHost();

// canForget：该主机在 Coda 中有已确认指纹时才可「忘记旧指纹」；本机 known_hosts 不一致需用户自行更新该文件。
// goalLabel：正在确认、作答或指纹已变化的是跳板链上的一跳时，用户要连的主机；直连时为空串。
const props = defineProps<{ flow: ConnectFlowState | null; busy: boolean; hostLabel: string; goalLabel?: string; canForget: boolean }>();
const emit = defineEmits<{ close: []; trust: [fingerprint: string]; answer: [answers: string[]]; forget: [] }>();

const answers = ref<string[]>([]);
const titles: Record<ConnectFlowState["kind"], string> = {
  trust: "确认服务器指纹",
  prompt: "服务器认证",
  changed: "主机指纹已变化",
  error: "连接失败",
};
const title = computed(() => (props.flow ? titles[props.flow.kind] : ""));

// 每一轮提示都从空白答案开始，旧答案不复用。
watch(() => props.flow, flow => {
  answers.value = flow?.kind === "prompt" ? flow.prompts.map(() => "") : [];
});

function submitAnswers() {
  emit("answer", [...answers.value]);
  answers.value = answers.value.map(() => "");
}
</script>

<style lang="scss" scoped>
.dialogText {
  margin: 0 0 var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.keyFacts {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: var(--uiSpace4) var(--uiSpace12);
  margin: 0 0 var(--uiSpace8);
  font-size: var(--uiFontBodySm);

  dt {
    color: var(--uiTextTertiary);
  }

  dd {
    min-width: 0;
    margin: 0;
    color: var(--uiTextPrimary);
  }

  .fingerprint {
    font-family: var(--uiFontMono);
    overflow-wrap: anywhere;
    user-select: all;
  }
}

.verdict {
  margin: 0 0 var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  &.ok {
    background: var(--uiSuccessTint);
    color: var(--uiSuccessText);
  }

  &.danger {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }

  &.muted {
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
  }
}

.serverText {
  margin: 0 0 var(--uiSpace6);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  white-space: pre-wrap;
}

.promptForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.fieldRow {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
}

.fieldInput {
  box-sizing: border-box;
  height: 30px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);

  &:focus {
    outline: none;
    background: var(--uiInputFocusBg);
    box-shadow: none;
  }
}
</style>

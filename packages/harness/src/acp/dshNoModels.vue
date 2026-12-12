<template>
  <!-- 模型路由插件还在连接：Coda 模型马上会出来，只给一行中性提示，不当作缺模型报警 -->
  <div v-if="connecting" class="dshNoModelsPending" :class="{ isInline: inline }" role="status" data-quote-skip="1">
    <component :is="spinnerIcon" :size="14" />
    <span>正在连接 Coda 模型路由…</span>
  </div>

  <!-- 没有可用模型：会话里没有模型选项，或只剩不可用的 Coda 分区。按原因给出能自己解决的入口 -->
  <div v-else class="dshNoModels" :class="{ isInline: inline }" role="region" aria-label="没有可用模型" data-quote-skip="1">
    <strong>暂无可用模型</strong>
    <p v-if="hints.pluginReason" class="dshNoModelsPlugin">{{ hints.pluginReason }}</p>
    <div class="dshNoModelsActions">
      <actionButton v-if="hints.login" size="small" variant="ink" @click="emit('openSettings', 'account')">登录 Coda 账号</actionButton>
      <actionButton v-if="hints.providers" size="small" variant="secondary" @click="emit('openSettings', 'providers')">添加供应商</actionButton>
      <actionButton size="small" variant="ghost" @click="emit('recheck')">重新检测</actionButton>
    </div>
    <details>
      <summary>使用 DeepSeek 账号</summary>
      <p>在终端运行 <code>dsh web</code>，登录后新建会话。</p>
      <p>网页版的自定义供应商仅在网页生效。在这里使用时，请在 Coda 添加供应商，或配置 dsh 的 <code>acp</code> 档位。</p>
    </details>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { AcpRouterStatus } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { noModelHints } from "./acpModelChoices";

const props = defineProps<{
  router?: AcpRouterStatus;
  /** 嵌在消息流里：宽度跟随消息列、与上一条消息隔开；默认居中（空会话欢迎态）。 */
  inline?: boolean;
}>();

const emit = defineEmits<{
  /** 去设置的对应分类：`account`（登录 Coda 账号）或 `providers`（添加自定义供应商）。 */
  openSettings: [panel: "account" | "providers"];
  recheck: [];
}>();

const {
  components: { actionButton, spinnerIcon },
} = useHost();

// 插件还在连接、又没有任何模型：不是「没有模型」，稍后 Coda 模型就会出现。
const connecting = computed(() => props.router?.state === "pending");
const hints = computed(() => noModelHints(props.router));
</script>

<style lang="scss" scoped>
.dshNoModelsPending {
  display: flex;
  align-items: center;
  align-self: center;
  gap: var(--uiSpace8);
  font-size: 13px;
  line-height: 1.5;
  color: var(--uiTextTertiary);

  &.isInline {
    align-self: stretch;
    margin-top: var(--uiSpace12);
  }
}

.dshNoModels {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace10);
  text-align: center;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  &.isInline { margin-top: var(--uiSpace12); }

  .dshNoModelsPlugin {
    margin: 0;
    color: var(--uiWarningText);
    overflow-wrap: anywhere;
  }

  .dshNoModelsActions {
    display: flex;
    justify-content: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  details {
    color: var(--uiTextSecondary);

    summary { cursor: pointer; }
    p { margin: var(--uiSpace8) 0 0; text-align: left; }
    code { font-family: var(--uiFontMono); }
  }
}
</style>

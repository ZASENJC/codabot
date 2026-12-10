<template>
  <!-- 没有可用模型：会话里没有模型选项，或只剩不可用的 Coda 分区。按原因给出能自己解决的入口 -->
  <div class="dshNoModels" role="region" aria-label="没有可用模型" data-quote-skip="1">
    <div class="dshNoModelsHead">
      <icon-alert-circle :size="16" aria-hidden="true" />
      <h3>还没有可用的模型</h3>
    </div>
    <p class="dshNoModelsDesc">DeepSeek Harness 至少要有一个模型才能回答，可以用下面任一种方式：</p>
    <p v-if="hints.pluginReason" class="dshNoModelsPlugin">{{ hints.pluginReason }}</p>
    <ul class="dshNoModelsList">
      <li v-if="hints.login">
        <span>使用 Coda 账号里的模型</span>
        <actionButton size="small" variant="ink" @click="emit('openSettings', 'account')">登录 Coda 账号</actionButton>
      </li>
      <li v-if="hints.providers">
        <span>使用你在 Coda 里配置的自定义模型</span>
        <actionButton size="small" @click="emit('openSettings', 'providers')">去设置添加供应商</actionButton>
      </li>
      <li>
        <span>使用 DeepSeek 官方模型：在终端运行 <code>dsh web</code>，按提示登录 DeepSeek，再新建对话</span>
      </li>
    </ul>
    <p class="dshNoModelsNote">
      在 <code>dsh web</code> 的「设置 → 模型」里添加的自建供应商只对 dsh 的 Web 界面生效；要在 Coda 里使用，需要写进 <code>acp</code> profile 的配置，Coda 不会代写。
    </p>
    <div class="dshNoModelsActions">
      <actionButton size="small" @click="emit('recheck')">重新检查</actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconAlertCircle } from "@tabler/icons-vue";
import type { AcpRouterStatus } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { noModelHints } from "./acpModelChoices";

const props = defineProps<{
  router?: AcpRouterStatus;
}>();

const emit = defineEmits<{
  /** 去设置的对应分类：`account`（登录 Coda 账号）或 `providers`（添加自定义供应商）。 */
  openSettings: [panel: "account" | "providers"];
  recheck: [];
}>();

const {
  components: { actionButton },
} = useHost();

const hints = computed(() => noModelHints(props.router));
</script>

<style lang="scss" scoped>
.dshNoModels {
  box-sizing: border-box;
  align-self: center;
  width: 100%;
  max-width: 480px;
  padding: var(--uiSpace16) var(--uiSpace20);
  border-radius: var(--uiRadiusMd);
  border: 1px solid var(--uiBorderDefault);
  background: var(--uiFillSubtle);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  text-align: left;

  .dshNoModelsHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiWarningIcon);

    h3 {
      margin: 0;
      font-size: 15px;
      font-weight: 600;
      color: var(--uiTextPrimary);
    }
  }

  .dshNoModelsDesc,
  .dshNoModelsPlugin,
  .dshNoModelsNote {
    margin: 0;
    font-size: 13px;
    line-height: 1.6;
    color: var(--uiTextSecondary);
  }

  .dshNoModelsPlugin {
    color: var(--uiWarningText);
  }

  .dshNoModelsNote {
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    color: var(--uiTextTertiary);
  }

  .dshNoModelsList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    margin: 0;
    padding: 0;
    list-style: none;

    li {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);
      font-size: 13px;
      line-height: 1.5;
      color: var(--uiTextPrimary);

      > span {
        flex: 1;
        min-width: 0;
      }
    }
  }

  code {
    font-family: var(--uiFontMono);
    font-size: 12px;
  }

  .dshNoModelsActions {
    display: flex;
    gap: var(--uiSpace8);
  }
}
</style>

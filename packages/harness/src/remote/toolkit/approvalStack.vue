<template>
  <!-- 挂到 body：Work 收起 Harness 覆盖层（v-show）或整个 Work 退到后台时，页面仍挂载、事件流仍在，后端照常把卡片交给它；
       留在页面里会被藏进 display: none / inert 的容器，主人看不到也点不了。 -->
  <Teleport to="body">
    <section v-if="owner && approvals.length" class="approvalStack" aria-label="外部 Agent 待授权操作" aria-live="polite">
      <article
        v-for="item in visible"
        :key="item.approvalId"
        class="approvalCard"
        role="alertdialog"
        :aria-labelledby="`toolkitApproval-${item.approvalId}`">
        <header class="cardHead">
          <icon-shield-check :size="16" aria-hidden="true" />
          <strong :id="`toolkitApproval-${item.approvalId}`">{{ item.title }}</strong>
          <span class="cardSource" :title="item.source">{{ item.source }}</span>
        </header>
        <p class="cardQuestion">{{ item.question }}</p>
        <button type="button" class="argsToggle" :aria-expanded="Boolean(expanded[item.approvalId])" @click="toggle(item.approvalId)">
          <icon-chevron-right :size="13" class="chevron" :class="{ open: expanded[item.approvalId] }" aria-hidden="true" />
          工具参数
        </button>
        <pre v-if="expanded[item.approvalId]" class="argsBody" dir="ltr">{{ formatArgs(item.toolArgs) }}</pre>
        <p v-if="errors[item.approvalId]" class="cardError" role="alert">{{ errors[item.approvalId] }}</p>
        <div class="cardActions">
          <actionButton
            v-for="(option, index) in item.options"
            :key="option"
            size="small"
            :variant="index === 0 ? 'ink' : 'secondary'"
            :disabled="Boolean(answering[item.approvalId])"
            @click="answer(item.approvalId, option)">
            {{ option }}
          </actionButton>
        </div>
      </article>
      <p v-if="hidden" class="moreNote">还有 {{ hidden }} 项待处理，先处理上面的</p>
    </section>
  </Teleport>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref } from "vue";
import { IconChevronRight, IconShieldCheck } from "@tabler/icons-vue";
import { useHost } from "../../host";
import { useToolkitStore } from "./toolkitStore";

// 外部授权收件箱（设计 harnessRemoteToolkitDesign §4、T-D3）：agy 会话与对外 MCP 授权的主人授权卡只在 Coda 桌面弹出。
// 同一时刻可能有主页面与工作台嵌入页各挂一份，只让最后挂载的那份显示，避免同一张卡出现两次。
const { components: { actionButton } } = useHost();
const { approvals, answering, errors, answer } = useToolkitStore();

const maxVisible = 3;
const visible = computed(() => approvals.value.slice(0, maxVisible));
const hidden = computed(() => Math.max(0, approvals.value.length - maxVisible));
const expanded = reactive<Record<string, boolean>>({});

const token = Symbol("approvalStack");
mounted.value = [...mounted.value, token];
const owner = computed(() => mounted.value.at(-1) === token);
onBeforeUnmount(() => {
  mounted.value = mounted.value.filter(item => item !== token);
});

function toggle(approvalId: string) {
  expanded[approvalId] = !expanded[approvalId];
}

function formatArgs(args: unknown) {
  if (typeof args === "string") return args;
  try {
    return JSON.stringify(args, null, 2);
  } catch {
    return String(args);
  }
}
</script>

<script lang="ts">
const mounted = ref<symbol[]>([]);
</script>

<style scoped lang="scss">
.approvalStack {
  position: fixed;
  right: var(--uiSpace16);
  bottom: var(--uiSpace16);
  // 在 body 下要压过 Coda 页、模块切换与 Work 悬浮 Agent 这些模式层。
  z-index: calc(var(--uiZModeOverlay) + 1);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  width: min(380px, calc(100vw - 32px));
  max-height: calc(100vh - 96px);
  overflow-y: auto;
}

.approvalCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border: 1px solid var(--uiBorderDefault);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
}

.cardHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  font-size: var(--uiFontLabel);

  svg {
    flex-shrink: 0;
    color: var(--uiBrandText);
  }

  strong {
    flex-shrink: 0;
  }
}

.cardSource {
  margin-left: auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
}

.cardQuestion {
  margin: 0;
  font-size: var(--uiFontBodySm);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.argsToggle {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  align-self: flex-start;
  padding: 0;
  border: 0;
  background: none;
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover {
    color: var(--uiTextPrimary);
  }

  .chevron {
    transition: transform var(--uiDurationFast) var(--uiEaseStandard);

    &.open {
      transform: rotate(90deg);
    }
  }
}

.argsBody {
  margin: 0;
  max-height: 220px;
  overflow: auto;
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgSurface);
  font-family: var(--uiFontMono);
  font-size: 11.5px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.cardError {
  margin: 0;
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
}

.cardActions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.moreNote {
  margin: 0;
  padding: 0 var(--uiSpace4);
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);
}
</style>

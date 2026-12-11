<template>
  <!-- 模型弹层内容：按来源分区（Coda 账号模型 / Coda 自定义模型 / DeepSeek Harness 自带），Coda 分区不可用时置灰并写原因；分区在内部滚动，页脚固定在底部 -->
  <div class="acpOptionMenu acpModelMenu">
    <div class="acpModelScroll" role="radiogroup" :aria-label="ariaLabel">
      <section v-for="(section, index) in sections" :key="section.key" class="acpModelSection" :class="{ isBlocked: Boolean(section.block) }">
        <span v-if="showTitle(index)" class="acpOptionCaption acpModelTitle">{{ section.title }}</span>
        <span v-if="section.caption && section.caption !== section.title" class="acpModelCaption">{{ section.caption }}</span>
        <button
          v-for="row in section.rows"
          :key="row.choice.value"
          type="button"
          role="radio"
          class="acpOptionRow"
          :class="{ isStale: row.stale }"
          :aria-checked="row.choice.value === option.currentValue"
          :aria-disabled="row.stale || Boolean(section.block) || undefined"
          @click="pick(row, section)">
          <component :is="modelIcon" v-if="modelIcon" :model="modelIconName(row.choice.value)" :size="15" class="acpOptionLeadIcon" />
          <span class="acpOptionText">
            <strong>{{ row.choice.name }}</strong>
            <span v-if="row.stale" class="acpModelStale">不可用，请重选</span>
            <span v-else-if="row.choice.description">{{ row.choice.description }}</span>
          </span>
          <icon-check v-if="row.choice.value === option.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
        </button>
        <p v-if="section.block" class="acpModelBlock">
          <span>{{ section.block.reason }}</span>
          <button
            v-if="section.block.action === 'loginCodex'"
            type="button"
            class="acpModelLink"
            @click="emit('loginCodex')">
            使用 ChatGPT 登录
          </button>
          <button
            v-else-if="section.block.action"
            type="button"
            class="acpModelLink"
            @click="emit('openSettings', section.block.action === 'login' ? 'account' : 'providers')">
            {{ section.block.action === "login" ? "登录 Coda 账号" : "去设置添加" }}
          </button>
        </p>
      </section>
    </div>
    <p class="acpOptionFoot acpModelFoot">{{ refreshing ? "正在更新模型目录…" : footText }}</p>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconCheck } from "@tabler/icons-vue";
import type { AcpConfigOption, AcpRouterStatus, AcpVendor } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { groupModelChoices, modelIconName, type ModelRow, type ModelSection } from "./acpModelChoices";

const props = defineProps<{
  option: AcpConfigOption;
  router?: AcpRouterStatus;
  vendor?: AcpVendor;
  /** Codex 原生账号未登录时显示快捷登录引导。 */
  codexLoginNeeded?: boolean;
  /** 正在让后端重算模型目录。 */
  refreshing?: boolean;
  ariaLabel: string;
  footText: string;
}>();

const emit = defineEmits<{
  pick: [value: string];
  /** 去设置的对应分类：`account`（登录 Coda 账号）或 `providers`（添加自定义供应商）。 */
  openSettings: [panel: "account" | "providers"];
  loginCodex: [];
}>();

const {
  components: { modelIcon },
} = useHost();

const sections = computed(() =>
  groupModelChoices(props.option, props.router, props.vendor ?? "dsh", Boolean(props.codexLoginNeeded)),
);

// 自带模型按 `dsh` 的分组名分成几个分区，共用一个「DeepSeek Harness 自带」标题，只在第一个分区前显示。
function showTitle(index: number): boolean {
  return index === 0 || sections.value[index - 1]?.title !== sections.value[index]?.title;
}

function pick(row: ModelRow, section: ModelSection) {
  if (row.stale || section.block) return;
  emit("pick", row.choice.value);
}
</script>

<style lang="scss" scoped>
// 三个来源分区同时出现时，通用选项菜单的 320px 上限放不下：这里单独放大，分区在内部滚动，页脚固定可见。
.acpModelMenu {
  max-height: min(60vh, 440px);
  overflow: hidden;

  .acpModelScroll {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-height: 0;
    overflow-y: auto;
  }

  .acpModelFoot {
    flex: none;
    text-wrap: balance;
  }
}

.acpModelSection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  & + .acpModelSection {
    margin-top: var(--uiSpace6);
  }

  // 层级：来源分区标题（Coda 账号模型 / DeepSeek Harness 自带）比 dsh 自己的小分组名（DeepSeek 官方）更重更深。
  .acpModelTitle {
    font-size: var(--uiFontLabel);
    font-weight: 600;
    color: var(--uiTextSecondary);
  }

  .acpModelCaption {
    padding: 0 var(--uiSpace8) var(--uiSpace2);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    color: var(--uiTextTertiary);
    user-select: none;
  }

  .acpModelStale {
    color: var(--uiWarningText);
  }

  .acpOptionRow.isStale {
    cursor: default;
  }

  // 不可用的 Coda 分区：标题与（仅剩的）所选模型行置灰，不可点选；原因与入口保持清晰。
  &.isBlocked {
    .acpModelTitle,
    .acpOptionRow {
      opacity: 0.55;
    }

    .acpOptionRow {
      cursor: default;
    }
  }

  .acpModelBlock {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--uiSpace2) var(--uiSpace8);
    margin: 0;
    padding: var(--uiSpace2) var(--uiSpace8) var(--uiSpace4);
    font-size: 11.5px;
    line-height: 1.4;
    color: var(--uiTextTertiary);
  }

  .acpModelLink {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--uiBrandText);
    font: inherit;
    cursor: pointer;

    &:hover {
      text-decoration: underline;
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      border-radius: var(--uiRadiusSm);
    }
  }
}
</style>

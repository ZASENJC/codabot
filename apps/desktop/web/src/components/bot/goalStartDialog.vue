<template>
  <modalDialog v-model="visible" class="workDialog goalStartDialog" width="440px" alignCenter destroyOnClose>
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-target aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">设为会话目标</span>
    </template>
    <div class="goalStartBody">
      <p class="goalStartDesc">
        确认后 Coda 会在本会话最多自动续跑 {{ clampedRounds }} 轮，含首次输入共计最多 {{ defaultMaxGoalRequests }} 次主会话生成尝试（不含摘要、子代理、工具内部调用与传输重试），可随时停止{{ isProject ? "；离开页面或切换工程时会自动暂停" : "" }}。
      </p>
      <div class="goalStartObjective">{{ objective }}</div>
      <div class="goalStartLimitRow">
        <div class="goalStartLimitText">
          <span class="goalStartLimitTitle">最多续跑轮数</span>
          <span class="goalStartLimitHint">范围 1–30 轮，缺省 {{ defaultMaxGoalRounds }} 轮</span>
        </div>
        <numberInput
          v-model="maxRounds"
          :min="1"
          :max="30"
          :step="1"
          :precision="0"
          size="medium"
          aria-label="最多续跑轮数" />
      </div>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="visible = false">取消</actionButton>
      <actionButton variant="ink" size="medium" compactTouch :disabled="disabled" @click="onConfirm">确认并开始</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { IconTarget } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import numberInput from "@/components/ui/numberInput.vue";
import { clampGoalRounds, defaultMaxGoalRequests, defaultMaxGoalRounds } from "./goalDisplay";

const visible = defineModel<boolean>({ required: true });

defineProps<{
  objective: string;
  isProject?: boolean;
  disabled?: boolean;
}>();

const emit = defineEmits<{
  confirm: [maxGoalRounds: number];
}>();

const maxRounds = ref(defaultMaxGoalRounds);

watch(visible, open => {
  if (open) maxRounds.value = defaultMaxGoalRounds;
});

const clampedRounds = computed(() => clampGoalRounds(maxRounds.value));

function onConfirm() {
  emit("confirm", clampedRounds.value);
}
</script>

<style scoped lang="scss">
.goalStartBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .goalStartDesc {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    font-variant-numeric: tabular-nums;
  }

  .goalStartObjective {
    max-height: 120px;
    overflow-y: auto;
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .goalStartLimitRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .goalStartLimitText {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 0;

      .goalStartLimitTitle {
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 500;
        line-height: var(--uiLineBodySm);
      }

      .goalStartLimitHint {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-variant-numeric: tabular-nums;
      }
    }
  }
}
</style>

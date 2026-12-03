<template>
  <div v-show="hasVisibleChild" class="selectGroup" role="group" :aria-label="label">
    <div class="selectGroupTitle" aria-hidden="true">{{ label }}</div>
    <div class="selectGroupList">
      <slot />
    </div>
  </div>
</template>

<script lang="ts">
import type { InjectionKey, Ref } from "vue";

export type SelectGroupContext = {
  disabled: Ref<boolean>;
  registerChild: (id: string, visible: boolean) => void;
  updateChildVisibility: (id: string, visible: boolean) => void;
  unregisterChild: (id: string) => void;
};

export const selectGroupContextKey: InjectionKey<SelectGroupContext> = Symbol("selectGroup");
</script>

<script setup lang="ts">
import { computed, provide, ref } from "vue";

const props = withDefaults(
  defineProps<{
    label: string;
    disabled?: boolean;
  }>(),
  {
    disabled: false,
  },
);

const childVisibility = ref<Record<string, boolean>>({});
const groupDisabled = computed(() => Boolean(props.disabled));
const hasVisibleChild = computed(() => Object.values(childVisibility.value).some(Boolean));

function registerChild(id: string, visible: boolean) {
  childVisibility.value = { ...childVisibility.value, [id]: visible };
}

function updateChildVisibility(id: string, visible: boolean) {
  if (childVisibility.value[id] === visible) return;
  childVisibility.value = { ...childVisibility.value, [id]: visible };
}

function unregisterChild(id: string) {
  if (!(id in childVisibility.value)) return;
  const next = { ...childVisibility.value };
  delete next[id];
  childVisibility.value = next;
}

provide(selectGroupContextKey, {
  disabled: groupDisabled,
  registerChild,
  updateChildVisibility,
  unregisterChild,
});
</script>

<style scoped lang="scss">
.selectGroup {
  position: relative;
  display: flex;
  flex-direction: column;

  &:not(:last-of-type) {
    // 叠加 .selectList 的 2px gap 后：上方 6px + 分割线 1px + 下方 4px + 2px = 精确 6·1·6 净距。
    padding-bottom: 11px;

    &::after {
      content: "";
      position: absolute;
      left: var(--uiMenuItemPaddingX);
      right: var(--uiMenuItemPaddingX);
      bottom: var(--uiSpace4);
      height: 1px;
      background: var(--uiBorderSubtle);
      pointer-events: none;
    }
  }
}

.selectGroupTitle {
  display: flex;
  align-items: center;
  height: 28px;
  padding-inline: var(--uiMenuItemPaddingX);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-weight: 500;
  line-height: var(--uiLineCaption);
  overflow-x: auto;
  overflow-y: hidden;
  white-space: nowrap;
  text-overflow: clip;
  scrollbar-width: none;
  -webkit-user-select: none;
  user-select: none;

  &::-webkit-scrollbar {
    display: none;
  }
}

.selectGroupList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}
</style>

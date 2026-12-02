<template>
  <collabModal :modelValue="visible" title="选择打开方式" width="460px" @close="cancel">
    <template #badge>
      <span class="dialogIconBadge" aria-hidden="true">
        <icon-file :size="16" />
      </span>
    </template>
    <div class="openWithBody">
      <p class="resourceName" :title="resourceName">{{ resourceName }}</p>
      <div class="extensionOptions" role="radiogroup" aria-label="文件扩展">
        <button
          v-for="option in options"
          :key="option.id"
          type="button"
          role="radio"
          class="extensionOption"
          :class="{ isChecked: selectedId === option.id }"
          :aria-checked="selectedId === option.id"
          @click="selectedId = option.id">
          <span class="radioIndicator" aria-hidden="true">
            <icon-check v-if="selectedId === option.id" :size="12" stroke="3" />
          </span>
          <span class="optionInfo">
            <span class="optionName">{{ option.displayName }}</span>
            <span class="optionDetails">{{ option.id }}<span v-if="option.version"> · v{{ option.version }}</span></span>
          </span>
        </button>
      </div>
      <button
        type="button"
        role="checkbox"
        class="defaultOptionToggle"
        :aria-checked="makeDefault"
        @click="makeDefault = !makeDefault">
        <span class="checkIndicator" :class="{ isChecked: makeDefault }" aria-hidden="true">
          <icon-check v-if="makeDefault" :size="12" stroke="3" />
        </span>
        <span>对此类文件设为默认</span>
      </button>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="cancel">取消</actionButton>
      <actionButton variant="ink" size="medium" compactTouch :disabled="!selectedId" @click="confirm">打开</actionButton>
    </template>
  </collabModal>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, shallowRef } from "vue";
import { IconCheck, IconFile } from "@tabler/icons-vue";
import collabModal from "../../../../collab/collabModal.vue";
import { useHost } from "../../../../host";

const { components: { actionButton } } = useHost();

type ExtensionOption = { id: string; displayName: string; version: string };
type ExtensionChoice = { id: string; makeDefault: boolean };
const visible = ref(false);
const resourceName = ref("");
const options = shallowRef<ExtensionOption[]>([]);
const selectedId = ref<string>();
const makeDefault = ref(true);
let resolveChoice: ((choice: ExtensionChoice | undefined) => void) | undefined;

function choose(resourceLabel: string, candidates: ExtensionOption[], defaultId?: string): Promise<ExtensionChoice | undefined> {
  resolveChoice?.(undefined);
  resourceName.value = resourceLabel;
  options.value = candidates;
  selectedId.value = candidates.some(option => option.id === defaultId) ? defaultId : undefined;
  makeDefault.value = true;
  visible.value = true;
  return new Promise(resolve => { resolveChoice = resolve; });
}

function finish(choice?: ExtensionChoice) {
  visible.value = false;
  const resolve = resolveChoice;
  resolveChoice = undefined;
  resolve?.(choice);
}

function cancel() { finish(); }
function confirm() {
  if (selectedId.value && options.value.some(option => option.id === selectedId.value)) finish({ id: selectedId.value, makeDefault: makeDefault.value });
}
onBeforeUnmount(cancel);
defineExpose({ choose });
</script>

<style scoped lang="scss">
.dialogIconBadge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  width: 28px;
  height: 28px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiInfoTint);
  color: var(--uiInfoIcon);
}

.openWithBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .resourceName {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;
  }

  .extensionOptions {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    max-height: 360px;
    overflow: auto;

    .extensionOption {
      display: flex;
      align-items: center;
      gap: var(--uiSpace10);
      width: 100%;
      padding: var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
      font: inherit;
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      .radioIndicator {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        width: 18px;
        height: 18px;
        border: 1.5px solid var(--uiBorderControl);
        border-radius: var(--uiRadiusFull);
        color: var(--uiTextOnBrand);
      }

      &:hover {
        background: var(--uiFillDefault);
      }

      &.isChecked {
        background: var(--uiBrandTint);
        box-shadow: var(--uiSurfaceRim);

        .radioIndicator {
          border-color: var(--uiBrandFill);
          background: var(--uiBrandFill);
        }
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFillDefault);
      }

      &.isChecked:focus-visible {
        background: var(--uiBrandTintStrong);
      }

      .optionInfo {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: 2px;
        min-width: 0;
        overflow-wrap: anywhere;

        .optionName {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 500;
          line-height: var(--uiLineBodySm);
        }

        .optionDetails {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
        }
      }
    }
  }

  .defaultOptionToggle {
    display: inline-flex;
    align-items: center;
    align-self: flex-start;
    gap: var(--uiSpace8);
    padding: var(--uiSpace4) var(--uiSpace8);
    margin-left: calc(var(--uiSpace8) * -1);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--uiFillSubtle);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFillDefault);
    }

    .checkIndicator {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      flex-shrink: 0;
      width: 16px;
      height: 16px;
      border: 1.5px solid var(--uiBorderControl);
      border-radius: 5px;
      color: var(--uiTextOnBrand);

      &.isChecked {
        border-color: var(--uiBrandFill);
        background: var(--uiBrandFill);
      }
    }
  }
}
</style>

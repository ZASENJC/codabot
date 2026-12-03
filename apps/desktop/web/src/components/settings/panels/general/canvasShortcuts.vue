<template>
  <section class="canvasShortcuts" :class="{ isEmbedded: hideTitle }" :aria-labelledby="hideTitle ? undefined : 'canvasShortcutsTitle'" :aria-label="hideTitle ? '工作台快捷键' : undefined">
    <div class="shortcutHeader">
      <span v-if="!hideTitle" id="canvasShortcutsTitle" class="settingSubTitle">工作台快捷键</span>
      <span v-else class="shortcutHint">点击按键录制或切换手动填写，留空取消绑定。</span>
      <div class="shortcutActions">
        <dropdownMenu trigger="click" @command="changeBindMode" @visibleChange="bindModeVisible = $event">
          <actionButton size="medium" compactTouch aria-label="快捷键绑定方式">
            {{ bindMode === 'listen' ? '按键录制' : '手动填写' }}
            <component :is="bindModeVisible ? IconChevronUp : IconChevronDown" :size="14" aria-hidden="true" />
          </actionButton>
          <template #dropdown>
            <dropdownItem command="listen" :icon="IconKeyboard">按键录制</dropdownItem>
            <dropdownItem command="input" :icon="IconEdit">手动填写</dropdownItem>
          </template>
        </dropdownMenu>
        <actionButton size="medium" compactTouch @click="resetShortcuts"><icon-restore :size="14" aria-hidden="true" />恢复默认</actionButton>
      </div>
    </div>
    <p v-if="bindMode === 'input'" class="description">使用按键代号，如 Ctrl+KeyG / Alt+KeyG；None 表示无需按键，可写 None / Space；留空取消绑定，回车或移开焦点保存。</p>
    <div class="shortcutGroups">
      <div v-for="group in shortcutGroups" :key="group.id" class="shortcutGroup">
        <div class="settingSubTitle groupTitle">{{ group.label }}</div>
        <div class="shortcutList">
          <div v-for="field in group.fields" :key="`${field.id}:${resetKey}`" class="settingRow">
            <div class="settingRowText">
              <span class="settingRowTitle">{{ field.label }}</span>
              <span v-if="field.hold && shortcutDescriptions[field.id]" class="settingRowDesc">{{ shortcutDescriptions[field.id] }}</span>
              <span v-if="issues[field.id]" class="shortcutError" role="alert">{{ issues[field.id] }}</span>
            </div>
            <div class="settingRowControl">
              <keyInput
                :code="generalSettings.canvasShortcuts[field.id]"
                :mode="bindMode"
                :label="`${field.label}快捷键`"
                :hold="field.hold"
                :allowNone="field.allowNone"
                @change="setShortcut(field.id, $event)" />
            </div>
          </div>
        </div>
      </div>

      <div class="shortcutGroup">
        <div class="settingSubTitle groupTitle">手势与鼠标</div>
        <div class="shortcutList">
          <div class="settingRow">
            <div class="settingRowText">
              <span class="settingRowTitle">触摸板缩放</span>
            </div>
            <div class="settingRowControl">
              <span class="settingTag gestureValue"><icon-hand-two-fingers :size="14" aria-hidden="true" />双指捏合</span>
            </div>
          </div>

          <div class="settingRow">
            <div class="settingRowText">
              <span class="settingRowTitle">触摸板双指滑动</span>
            </div>
            <div class="settingRowControl">
              <span class="settingTag gestureValue"><icon-hand-two-fingers :size="14" aria-hidden="true" />跟随滚轮配置</span>
            </div>
          </div>

          <div class="settingRow">
            <div class="settingRowText">
              <span class="settingRowTitle">鼠标平移</span>
            </div>
            <div class="settingRowControl">
              <span class="settingTag gestureValue"><icon-mouse :size="14" aria-hidden="true" />中键拖动</span>
            </div>
          </div>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { translate } from "@coda/i18n/vue";
import { IconRestore, IconChevronDown, IconChevronUp, IconKeyboard, IconEdit, IconHandTwoFingers, IconMouse } from "@tabler/icons-vue";
import { generalSettings, updateGeneralSettings } from "@/stores/settings";
import { canvasShortcutFields, defaultCanvasShortcuts, getShortcutBindings, isShortcutAllowed, normalizeShortcut, type CanvasShortcutAction } from "@coda/contracts/canvasShortcuts";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import keyInput from "./keyInput.vue";

const { hideTitle = false } = defineProps<{ hideTitle?: boolean }>();

type ShortcutField = (typeof canvasShortcutFields)[number];
const fieldById = new Map<CanvasShortcutAction, ShortcutField>(canvasShortcutFields.map(field => [field.id, field]));
const groupedShortcutDefs: { id: string; label: string; actions: CanvasShortcutAction[] }[] = [
  {
    id: "edit",
    label: "常用编辑",
    actions: ["addNode", "undo", "redo", "copy", "paste", "delete", "copyOnDrag", "duplicateOnDrag", "search", "arrange"],
  },
  {
    id: "groupSelection",
    label: "分组与选择",
    actions: ["group", "mergeGroup", "ungroup", "selection", "multiSelection"],
  },
  {
    id: "viewTools",
    label: "工具与视图",
    actions: ["moveTool", "handTool", "pan", "zoom", "zoomIn", "zoomOut", "fitView"],
  },
];
const categorizedIds = new Set<CanvasShortcutAction>(groupedShortcutDefs.flatMap(group => group.actions));
const uncategorizedFields = canvasShortcutFields.filter(field => !categorizedIds.has(field.id));
const shortcutGroups = [
  ...groupedShortcutDefs
    .map(group => ({
      id: group.id,
      label: group.label,
      fields: group.actions.map(action => fieldById.get(action)).filter((field): field is ShortcutField => Boolean(field)),
    }))
    .filter(group => group.fields.length > 0),
  ...(uncategorizedFields.length ? [{ id: "other", label: "其他", fields: uncategorizedFields }] : []),
];

const bindMode = ref<"listen" | "input">("listen");
const bindModeVisible = ref(false);
const resetKey = ref(0);
const issues = ref<Partial<Record<CanvasShortcutAction, string>>>({});
const shortcutDescriptions: Partial<Record<CanvasShortcutAction, string>> = {
  copyOnDrag: "按住并拖动节点",
  duplicateOnDrag: "按住并拖动节点",
  zoom: "按配置滚动鼠标滚轮",
  pan: "无需按键时，仅平移空白处",
  selection: "左键拖动空白处框选",
  multiSelection: "左键点击追加或取消选择",
};

function changeBindMode(mode: "listen" | "input") {
  bindMode.value = mode;
  issues.value = {};
}

function setShortcut(action: CanvasShortcutAction, value: string) {
  const binding = normalizeShortcut(value);
  const field = canvasShortcutFields.find(field => field.id === action)!;
  if (binding === undefined || !isShortcutAllowed(field, binding)) {
    issues.value[action] = binding === undefined ? "请输入有效按键，例如 Ctrl+KeyG / Alt+KeyG。"
      : field.gesture === "drag" ? "拖拽操作只绑定修饰键，例如 Alt 或 Ctrl+Alt。"
      : field.gesture === "click" ? translate("追加选择只绑定修饰键，例如 Ctrl 或 Meta。") : "此操作需要普通按键，例如 KeyP 或 Ctrl+KeyZ。";
    return;
  }
  const bindings = getShortcutBindings(binding);
  const conflict = canvasShortcutFields.find(other => other.id !== action && other.gesture === field.gesture
    && getShortcutBindings(generalSettings.value.canvasShortcuts[other.id]).some(value => bindings.includes(value)));
  if (conflict) {
    issues.value[action] = `与「${conflict.label}」重复，请换一个快捷键。`;
    return;
  }
  delete issues.value[action];
  updateGeneralSettings({ canvasShortcuts: { ...generalSettings.value.canvasShortcuts, [action]: binding } });
}

function resetShortcuts() {
  issues.value = {};
  resetKey.value++;
  updateGeneralSettings({ canvasShortcuts: { ...defaultCanvasShortcuts } });
}
</script>

<style lang="scss" scoped>
.canvasShortcuts {
  min-width: 0;
  margin-top: var(--uiSpace24);

  &.isEmbedded {
    margin-top: var(--uiSpace4);
  }

  .shortcutHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    flex-wrap: wrap;

    .settingSubTitle {
      flex: 1;
      margin: 0;
    }

    .shortcutHint {
      flex: 1;
      min-width: 180px;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }

    .shortcutActions {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
    }
  }

  .description {
    margin: var(--uiSpace8) 0 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .shortcutGroups {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    margin-top: var(--uiSpace12);
    min-width: 0;

    .shortcutGroup {
      min-width: 0;

      .groupTitle {
        margin: 0 0 var(--uiSpace4);
      }
    }
  }

  .shortcutList {
    display: flex;
    flex-direction: column;
    min-width: 0;

    .shortcutError {
      color: var(--uiDangerText);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      overflow-wrap: anywhere;
    }

    // 右侧留出与快捷键行尾按钮相同的 4 + 28，让这几行与上面的按键帽右边缘对齐。
    .gestureValue {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      padding-right: 32px;
    }
  }
}
</style>

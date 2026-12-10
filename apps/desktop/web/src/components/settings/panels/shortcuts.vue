<template>
  <div class="shortcuts">
    <div class="shortcutHeader">
      <span class="shortcutHint">默认键位对齐 Claude Desktop。点击按键录制（Esc 取消），留空即不绑定；模块快捷键只在该模块页面生效。{{ isDesktop ? "" : "浏览器会占用 Ctrl+N、Ctrl+数字等按键，这里只列出在浏览器里可用的。" }}</span>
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
        <actionButton size="medium" compactTouch @click="resetAll"><icon-restore :size="14" aria-hidden="true" />恢复默认</actionButton>
      </div>
    </div>
    <p v-if="bindMode === 'input'" class="description">使用按键代号，如 {{ example }}；多个按键用 / 隔开，留空取消绑定，回车或移开焦点保存。</p>

    <div v-for="group in groups" :key="group.id" class="settingBlock shortcutGroup">
      <div class="settingSubTitle groupHeading">{{ group.label }}</div>
      <div v-for="item in group.items" :key="`${item.id}:${resetKey}`" class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">{{ item.label }}</span>
          <span v-if="item.description" class="settingRowDesc">{{ item.description }}</span>
          <span v-if="issues[item.id]" class="shortcutError" role="alert">{{ issues[item.id] }}</span>
        </div>
        <div class="settingRowControl">
          <keyInput
            :code="appShortcutBindings[item.id]"
            :mode="bindMode"
            :label="`${item.label}快捷键`"
            layoutKeys
            @change="setShortcut(item.id, $event)" />
        </div>
      </div>
    </div>

    <p v-if="!groups.length && !workbenchAvailable" class="description">当前没有可自定义的快捷键。</p>

    <div v-if="workbenchAvailable" class="settingBlock shortcutGroup">
      <div class="settingSubTitle groupHeading">Coda for Work · 工作台画布</div>
      <canvasShortcuts ref="canvasShortcutsRef" :mode="bindMode" />
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconChevronDown, IconChevronUp, IconEdit, IconKeyboard, IconRestore } from "@tabler/icons-vue";
import { appShortcuts, validateAppShortcut, type AppShortcutId, type AppShortcutSpec } from "@coda/contracts/appShortcuts";
import { productModuleList } from "@coda/contracts/productModules";
import { appShortcutBindings, appShortcutConflict, isAppShortcutAvailable, resetAppShortcuts, setAppShortcut } from "@/lib/appShortcuts";
import { isModuleAvailable, primaryEntries, workbenchAvailable } from "@/lib/appMode";
import { isDesktop, isMacWindow } from "@/lib/platform";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import canvasShortcuts from "./general/canvasShortcuts.vue";
import keyInput from "./general/keyInput.vue";

type ShortcutItem = { id: AppShortcutId; label: string; description?: string };

const specs = appShortcuts as readonly (AppShortcutSpec & { id: AppShortcutId })[];
const example = isMacWindow ? "Meta+KeyK、Shift+Meta+BracketRight / Ctrl+Tab" : "Ctrl+KeyK、Ctrl+Shift+BracketRight / Ctrl+Tab";
const bindMode = ref<"listen" | "input">("listen");
const canvasShortcutsRef = ref<{ reset: () => void }>();
const bindModeVisible = ref(false);
const resetKey = ref(0);
const issues = ref<Partial<Record<AppShortcutId, string>>>({});

// 「切换到第 N 个一级入口」按当前入口栏顺序写出入口名。
function itemLabel(spec: AppShortcutSpec) {
  const entry = /^switchEntry(\d)$/.exec(spec.id);
  const target = entry ? primaryEntries.value[Number(entry[1]) - 1] : undefined;
  return target ? `切换到 ${target.label}` : spec.label;
}

// 通用一组 + 当前已安装且启用的各模块（按一级入口顺序），没有专属命令的模块不单列；
// 只列用得上的命令（与冲突检查同一判断），入口栏没有的第 N 个入口、没有模块时的入口互切与浏览器不支持的不列。
const groups = computed(() => [
  { id: "global", label: "通用" },
  ...productModuleList.filter(module => isModuleAvailable(module.id)).map(module => ({ id: module.id, label: module.displayName })),
].map(group => ({
  ...group,
  items: specs
    .filter(spec => spec.scope === group.id && isAppShortcutAvailable(spec, false))
    .map((spec): ShortcutItem => ({ id: spec.id, label: itemLabel(spec), description: spec.id === "switchEntry1" ? undefined : spec.description })),
})).filter(group => group.items.length));

function changeBindMode(mode: "listen" | "input") {
  bindMode.value = mode;
  issues.value = {};
}

function setShortcut(id: AppShortcutId, value: string) {
  const result = validateAppShortcut(value);
  if ("error" in result) {
    issues.value[id] = result.error;
    return;
  }
  const conflict = appShortcutConflict(id, result.binding);
  if (conflict) {
    const owner = conflict.scope === "global" ? "" : `${productModuleList.find(module => module.id === conflict.scope)?.entryLabel ?? ""} · `;
    issues.value[id] = `与「${owner}${itemLabel(conflict)}」重复，请换一个快捷键。`;
    return;
  }
  delete issues.value[id];
  setAppShortcut(id, result.binding);
}

// 恢复默认连同 Work 画布快捷键一起（Work 未启用时画布键位不显示，也不动）。
function resetAll() {
  issues.value = {};
  resetKey.value++;
  resetAppShortcuts(specs.map(spec => spec.id));
  canvasShortcutsRef.value?.reset();
}
</script>

<style lang="scss" scoped>
.shortcuts {
  min-width: 0;

  .shortcutHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    flex-wrap: wrap;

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

  .shortcutGroup {
    min-width: 0;

    // 模块分组标题比画布内的小分组更醒目，层级一眼可分。
    .groupHeading {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      font-weight: 600;
      line-height: var(--uiLineBody);
    }

    .shortcutError {
      color: var(--uiDangerText);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      overflow-wrap: anywhere;
    }
  }
}
</style>

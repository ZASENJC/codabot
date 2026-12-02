<template>
  <collabModal v-model="visible" title="默认打开方式" width="560px">
    <template #badge>
      <span class="dialogIconBadge" aria-hidden="true">
        <icon-settings :size="16" />
      </span>
    </template>
    <div class="extensionAssociations" :aria-busy="loading">
      <div v-if="error" class="errorBanner" role="alert">
        <icon-alert-circle :size="16" aria-hidden="true" />
        <span>{{ error }}</span>
      </div>

      <div v-if="loading" class="stateMessage" role="status" aria-live="polite">
        <icon-loader-2 class="spinIcon" :size="16" aria-hidden="true" />
        <span>正在读取文件扩展…</span>
      </div>

      <p v-else-if="!rows.length" class="stateMessage">暂无已安装的文件扩展或默认关联</p>

      <div v-else class="associationList" role="list" aria-label="文件类型默认关联">
        <div v-for="row in rows" :key="row.suffix" class="associationRow" role="listitem">
          <div class="associationType">
            <span class="typeLabel" :class="{ isMono: row.suffix !== 'canvasNode' }">
              {{ row.suffix === "canvasNode" ? "工作台节点" : `.${row.suffix}` }}
            </span>
            <span v-if="row.unavailable" class="unavailableNote">当前默认扩展不可用</span>
          </div>
          <div class="associationControl">
            <dropdownMenu
              placement="bottom-end"
              :menuLabel="`${row.suffix} 默认扩展`"
              @command="(cmd: unknown) => save(row.suffix, typeof cmd === 'string' ? cmd : '')">
              <button
                type="button"
                class="associationSelect"
                :class="{ isPlaceholder: !extensionAssociations[row.suffix] }"
                :disabled="saving"
                :aria-label="`${row.suffix} 默认扩展`">
                <span class="selectLabel">{{ selectedLabel(row) }}</span>
                <icon-chevron-down :size="14" class="selectCaret" aria-hidden="true" />
              </button>
              <template #dropdown>
                <dropdownItem command="" :selected="!extensionAssociations[row.suffix]">
                  自动选择 / 每次询问
                </dropdownItem>
                <dropdownItem v-if="row.unavailable" :command="row.unavailable" disabled selected>
                  {{ row.unavailable }}（不可用）
                </dropdownItem>
                <dropdownItem
                  v-for="extension in row.candidates"
                  :key="extension.id"
                  :command="extension.id"
                  :selected="extensionAssociations[row.suffix] === extension.id">
                  {{ extension.displayName }} · {{ extension.id }}
                </dropdownItem>
              </template>
            </dropdownMenu>
          </div>
        </div>
      </div>
    </div>
  </collabModal>
</template>

<script setup lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import { IconAlertCircle, IconChevronDown, IconLoader2, IconSettings } from "@tabler/icons-vue";
import { useHost } from "./host";
import collabModal from "./collab/collabModal.vue";
import { extensionAssociations, listExtensions, setExtensionAssociation, type InstalledExtension } from "./workspace/panels/document/extensions";

const { toast, components: { dropdownItem, dropdownMenu } } = useHost();

const visible = defineModel<boolean>({ required: true });
const extensions = shallowRef<InstalledExtension[]>([]);
const loading = ref(false);
const saving = ref(false);
const error = ref("");
const rows = computed(() => {
  const available = extensions.value.filter(extension => extension.enabled && !extension.loadError);
  const suffixes = new Set([...Object.keys(extensionAssociations.value), ...available.flatMap(extension => extension.resourceKind === "canvasNode" ? ["canvasNode"] : extension.extensions)]);
  return [...suffixes].sort().map(suffix => {
    const candidates = available.filter(extension => suffix === "canvasNode" ? extension.resourceKind === "canvasNode" : extension.resourceKind === "file" && extension.extensions.includes(suffix));
    const selected = extensionAssociations.value[suffix];
    return { suffix, candidates, unavailable: selected && !candidates.some(extension => extension.id === selected) ? selected : undefined };
  });
});

function selectedLabel(row: { suffix: string; candidates: InstalledExtension[]; unavailable?: string }) {
  const selectedId = extensionAssociations.value[row.suffix];
  if (!selectedId) return "自动选择 / 每次询问";
  if (row.unavailable) return `${row.unavailable}（不可用）`;
  const matched = row.candidates.find(extension => extension.id === selectedId);
  return matched ? `${matched.displayName} · ${matched.id}` : selectedId;
}

watch(visible, async value => {
  if (!value) return;
  loading.value = true;
  error.value = "";
  try { extensions.value = await listExtensions(); }
  catch (cause) { error.value = cause instanceof Error ? cause.message : "读取文件扩展失败"; }
  finally { loading.value = false; }
}, { immediate: true });

async function save(suffix: string, id: string) {
  saving.value = true;
  try { await setExtensionAssociation(suffix, id || undefined); }
  catch (cause) { toast.error(cause instanceof Error ? cause.message : "保存默认打开方式失败"); }
  finally { saving.value = false; }
}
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

.extensionAssociations {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;

  .errorBanner {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    padding: var(--uiSpace10) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);

    svg {
      flex-shrink: 0;
      margin-top: 2px;
      color: var(--uiDangerIcon);
    }
  }

  .stateMessage {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    margin: 0;
    padding: var(--uiSpace24) 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .spinIcon {
    animation: assocSpin 1s linear infinite;
  }

  .associationList {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .associationRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8) var(--uiSpace16);
    min-height: 48px;
    padding: var(--uiSpace10) 0;

    & + .associationRow {
      border-top: 1px solid var(--uiBorderSubtle);
    }
  }

  .associationType {
    display: flex;
    flex: 1 1 120px;
    flex-direction: column;
    gap: 2px;
    min-width: 0;

    .typeLabel {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);

      &.isMono {
        font-family: var(--uiFontMono);
      }
    }

    .unavailableNote {
      color: var(--uiWarningText);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }

  .associationControl {
    flex: 0 1 280px;
    min-width: 180px;
    max-width: 100%;
  }

  .associationSelect {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    box-sizing: border-box;
    width: 100%;
    min-height: 32px;
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-align: left;
    cursor: pointer;
    touch-action: manipulation;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &.isPlaceholder {
      color: var(--uiTextSecondary);
    }

    .selectLabel {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .selectCaret {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
    }

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFillStrong);
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  @media (max-width: 640px) {
    .associationControl {
      flex-basis: 100%;
      width: 100%;
    }

    .associationSelect {
      min-height: 40px;
    }
  }
}

@keyframes assocSpin {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .extensionAssociations .spinIcon {
    animation: none;
  }
}
</style>

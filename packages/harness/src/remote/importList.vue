<template>
  <div class="importList">
    <p v-if="importer.loading.value" class="hint" role="status">正在读取 ~/.ssh/config …</p>
    <template v-else>
      <p v-if="importer.message.value" class="error" role="alert">
        <icon-alert-circle :size="14" aria-hidden="true" />{{ importer.message.value }}
      </p>
      <section v-if="importer.failures.value.length" class="note danger" role="alert" aria-label="未成功的条目">
        <span class="noteTitle"><icon-alert-circle :size="14" aria-hidden="true" />以下条目未成功</span>
        <ul>
          <li v-for="(item, index) in importer.failures.value" :key="index">{{ item }}</li>
        </ul>
      </section>
      <template v-if="importer.preview.value">
        <p v-if="!importer.entries.value.length" class="hint">~/.ssh/config 里没有可导入的主机。</p>
        <template v-else>
          <div class="listBar">
            <span class="listSummary">{{ summary }}</span>
            <actionButton
              variant="ghost"
              size="compact"
              :disabled="importer.selected.value.length === importer.selectable.value.length"
              @click="importer.selectAll()">
              全选
            </actionButton>
            <actionButton variant="ghost" size="compact" :disabled="!importer.selected.value.length" @click="importer.clearAll()">
              取消全选
            </actionButton>
          </div>
          <ul class="entryList" aria-label="~/.ssh/config 中的主机">
            <li v-for="entry in importer.entries.value" :key="entry.alias">
              <checkBox
                class="entryRow"
                :modelValue="importer.selected.value.includes(entry.alias)"
                :disabled="!importer.selectable.value.includes(entry.alias)"
                @update:modelValue="(on: boolean) => importer.toggle(entry.alias, on)">
                <span class="entryHead">
                  <span class="entryAlias">{{ entry.alias }}</span>
                  <span class="entryTarget" dir="ltr">{{ targetOf(entry) }}</span>
                  <span v-if="tagOf(entry)" class="entryTag" :data-kind="rowKindOf(entry)" :title="tagOf(entry)?.title">{{ tagOf(entry)?.text }}</span>
                </span>
                <span v-if="rowKindOf(entry) === 'update'" class="changeList">
                  <span v-for="change in entry.changes" :key="change.field" class="changeItem">
                    <span class="changeField">{{ importFieldLabels[change.field] }}</span>
                    <span class="changeValue" dir="ltr">
                      {{ importValueText(change.field, change.from) }} → {{ importValueText(change.field, change.to) }}
                    </span>
                  </span>
                  <span v-if="isConnected(entry.alias)" class="changeWarn">
                    <icon-alert-triangle :size="13" aria-hidden="true" />已连接，更新后会断开当前连接（tmux 持久会话不受影响）
                  </span>
                </span>
              </checkBox>
            </li>
          </ul>
        </template>
        <!-- 只是知会，默认收起，避免挤占主机列表。 -->
        <details v-if="unsupported.length" class="note warning">
          <summary class="noteTitle">
            <icon-alert-triangle :size="14" aria-hidden="true" />
            <span class="noteText">{{ unsupported.length }} 项配置暂不支持，已忽略</span>
            <icon-chevron-down class="noteChevron" :size="14" aria-hidden="true" />
          </summary>
          <ul>
            <li v-for="(item, index) in unsupported" :key="index">{{ item }}</li>
          </ul>
        </details>
      </template>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconAlertCircle, IconAlertTriangle, IconChevronDown } from "@tabler/icons-vue";
import type { HarnessRemoteImportEntry } from "@coda/contracts/harnessRemote";
import { useHost } from "../host";
import { useRemoteSession } from "./remoteSession";
import { importFieldLabels, importValueText, rowKindOf, type SshImport } from "./sshImport";

const { components: { actionButton, checkBox } } = useHost();
const session = useRemoteSession();

const props = defineProps<{ importer: SshImport }>();

const unsupported = computed(() => props.importer.preview.value?.unsupported ?? []);

const summary = computed(() => {
  const { newCount, updateCount } = props.importer;
  const parts = [newCount.value && `可导入 ${newCount.value} 台`, updateCount.value && `可更新 ${updateCount.value} 台`].filter(Boolean);
  return parts.length ? parts.join(" · ") : "全部主机都已导入且与配置一致";
});

const tags = {
  update: { text: "可更新", title: "与 ~/.ssh/config 当前的设置不一致，勾选后按配置更新" },
  current: { text: "已存在", title: "已有同名主机，且与 ~/.ssh/config 一致" },
  noUser: { text: "缺少用户名", title: "配置没有写 User，也读不到本机用户名；请在配置里补上 User 后重新打开，或手动添加" },
};

function tagOf(entry: HarnessRemoteImportEntry) {
  const kind = rowKindOf(entry);
  if (kind !== "new") return tags[kind];
  return entry.proxyJump ? { text: "经跳板", title: `ProxyJump ${entry.proxyJump}` } : undefined;
}

function targetOf(entry: HarnessRemoteImportEntry) {
  const address = `${entry.host}:${entry.port}`;
  return entry.username ? `${entry.username}@${address}` : address;
}

function isConnected(alias: string) {
  const host = session.hosts.value.find(item => item.alias.toLowerCase() === alias.toLowerCase());
  return Boolean(host && session.hostStates.value[host.hostId]?.status === "connected");
}
</script>

<style lang="scss" scoped>
.importList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-height: 0;

  .hint,
  .error {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .error {
    display: flex;
    align-items: center;
    gap: var(--uiSpace4);
    color: var(--uiDangerText);
  }

  .listBar {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);

    .listSummary {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  .entryList {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-height: 0;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .entryRow {
    display: flex;
    align-items: flex-start;
    padding: var(--uiSpace6);
    border-radius: var(--uiRadiusSm);

    &:hover:not(.disabled) {
      background: var(--uiFillSubtle);
    }

    // 复选框与第一行文字（行高 20）垂直居中。
    :deep(.box) {
      margin-top: 2px;
    }

    :deep(.labelText) {
      display: flex;
      flex: 1;
      flex-direction: column;
      gap: var(--uiSpace2);
    }
  }

  .entryHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    .entryAlias {
      flex-shrink: 0;
      font-weight: 600;
    }

    .entryTarget {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextSecondary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .entryTag {
      flex-shrink: 0;
      padding: 0 var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      &[data-kind="update"] {
        background: var(--uiWarningTint);
        color: var(--uiWarningText);
      }
    }
  }

  .changeList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);

    .changeItem {
      display: flex;
      gap: var(--uiSpace8);
      min-width: 0;
    }

    .changeField {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
    }

    .changeValue {
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextSecondary);
      font-family: var(--uiFontMono);
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .changeWarn {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      color: var(--uiWarningText);
    }
  }

  .note {
    flex-shrink: 0;
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);

    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }

    &.danger {
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
    }

    .noteTitle {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      font-weight: 600;
    }

    // 条目再多也只占有限高度，主机列表始终可见。
    ul {
      max-height: 132px;
      margin: var(--uiSpace4) 0 0;
      padding-left: var(--uiSpace16);
      overflow-y: auto;
      overscroll-behavior: contain;
    }
  }

  details.note {
    summary {
      margin: calc(var(--uiSpace2) * -1) calc(var(--uiSpace4) * -1);
      padding: var(--uiSpace2) var(--uiSpace4);
      border-radius: var(--uiRadiusSm);
      cursor: pointer;
      list-style: none;

      &::-webkit-details-marker {
        display: none;
      }

      &:hover {
        background: var(--uiFillSubtle);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
      }
    }

    .noteText {
      flex: 1;
      min-width: 0;
    }

    .noteChevron {
      flex-shrink: 0;
      transition: transform var(--uiDurationFast) var(--uiEaseStandard);
    }

    &[open] .noteChevron {
      transform: rotate(180deg);
    }
  }
}
</style>

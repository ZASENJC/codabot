<template>
  <component
    :is="modalDialog"
    v-model="open"
    title="管理信源与 OPML"
    width="620px"
    alignCenter>
    <div class="sourceManagerBody">
      <section class="managerSection">
        <h3 class="sectionHeading">添加本地订阅源</h3>
        <div class="addFormGrid">
          <div class="urlField">
            <component
              :is="textInput"
              v-model="newUrl"
              type="url"
              size="small"
              placeholder="https://example.com/feed.xml"
              :error="addError || false"
              @keydown.enter="handleAddSource" />
          </div>
          <div class="nameField">
            <component
              :is="textInput"
              v-model="newName"
              size="small"
              placeholder="可选：显示名称" />
          </div>
          <div class="kindField">
            <component :is="selectBox" v-model="newKind" size="small" ariaLabel="订阅源格式">
              <component :is="selectOption" value="rss" label="RSS" />
              <component :is="selectOption" value="atom" label="Atom" />
              <component :is="selectOption" value="jsonFeed" label="JSON Feed" />
            </component>
          </div>
          <component
            :is="actionButton"
            variant="ink"
            size="small"
            :loading="adding"
            @click="handleAddSource">
            <icon-plus :size="14" aria-hidden="true" />
            <span>添加</span>
          </component>
        </div>
        <p class="securityHint">仅支持 HTTPS 公开地址，添加时将自动校验格式并阻断内网地址。</p>
      </section>

      <section class="managerSection">
        <div class="opmlHead">
          <h3 class="sectionHeading">OPML 批量导入 / 导出</h3>
          <div class="opmlButtons">
            <input
              ref="opmlFileInput"
              type="file"
              accept=".opml,.xml,text/xml,application/xml"
              hidden
              @change="handleOpmlFileChange" />
            <component :is="actionButton" variant="secondary" size="small" :loading="importingOpml" @click="triggerFilePicker">
              <icon-upload :size="14" aria-hidden="true" />
              <span>选择文件导入</span>
            </component>
            <component :is="actionButton" variant="secondary" size="small" :loading="exportingOpml" @click="handleExportOpml">
              <icon-download :size="14" aria-hidden="true" />
              <span>导出 OPML</span>
            </component>
            <component :is="actionButton" variant="secondary" size="small" @click="pasteMode = !pasteMode">
              <span>{{ pasteMode ? "收起文本框" : "粘贴 XML" }}</span>
            </component>
          </div>
        </div>
        <div v-if="pasteMode" class="opmlPasteBox">
          <component
            :is="textInput"
            v-model="opmlPasteText"
            type="textarea"
            :rows="3"
            placeholder="粘贴 OPML 2.0 XML 内容…" />
          <div class="pasteActions">
            <component
              :is="actionButton"
              variant="ink"
              size="small"
              :loading="importingOpml"
              :disabled="!opmlPasteText.trim()"
              @click="importOpmlString(opmlPasteText)">
              导入以上 XML
            </component>
          </div>
        </div>
      </section>

      <section class="managerSection">
        <div class="opmlHead">
          <h3 class="sectionHeading">已添加的订阅源（{{ sources.length }}）</h3>
          <component
            :is="actionButton"
            v-if="sources.length > 0"
            variant="secondary"
            size="small"
            :loading="refreshingAll"
            :disabled="Boolean(refreshingId) || store.state.refreshing"
            @click="handleRefreshAllLocal">
            <icon-refresh :size="14" aria-hidden="true" />
            <span>刷新本地信源</span>
          </component>
        </div>
        <div v-if="sources.length === 0" class="emptySources">
          还没有自定义订阅源，可在上方输入 RSS / Atom / JSON Feed 地址或导入 OPML。
        </div>
        <div v-else class="sourceList">
          <div v-for="source in sources" :key="source.id" class="sourceRow">
            <div class="sourceMain">
              <div class="sourceTitleLine">
                <span class="sourceName">{{ source.name }}</span>
                <span class="sourceKind">{{ source.kind }}</span>
                <span class="sourceCount">{{ source.itemCount }} 条</span>
              </div>
              <div class="sourceUrl">{{ source.url }}</div>
              <div v-if="source.failCount > 0 && source.lastError" class="sourceError" role="alert">
                拉取异常（连续 {{ source.failCount }} 次）：{{ source.lastError }}
              </div>
            </div>

            <div class="sourceControls">
              <component
                :is="actionButton"
                variant="secondary"
                size="compact"
                iconOnly
                :loading="refreshingId === source.id"
                :disabled="refreshingAll || store.state.refreshing"
                :aria-label="`刷新 ${source.name}`"
                :title="`刷新 ${source.name}`"
                @click="handleRefreshSource(source)">
                <icon-refresh :size="14" aria-hidden="true" />
              </component>
              <component
                :is="toggleSwitch"
                size="small"
                :modelValue="source.enabled"
                :aria-label="`启停 ${source.name}`"
                @change="(value: boolean) => store.toggleLocalSource(source, value)" />
              <component
                :is="actionButton"
                variant="danger"
                size="compact"
                iconOnly
                :loading="deletingId === source.id"
                :aria-label="`删除 ${source.name}`"
                @click="handleDeleteSource(source)">
                <icon-trash :size="14" aria-hidden="true" />
              </component>
            </div>
          </div>
        </div>
      </section>
    </div>

    <template #footer>
      <component :is="actionButton" variant="secondary" size="medium" @click="open = false">关闭</component>
    </template>
  </component>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconDownload, IconPlus, IconRefresh, IconTrash, IconUpload } from "@tabler/icons-vue";
import type { NewsSource, NewsSourceKind } from "@coda/contracts/news";
import { useNewsHost } from "../host";
import { useNewsStore } from "../store";

const open = defineModel<boolean>({ default: false });

const host = useNewsHost();
const store = useNewsStore();

const actionButton = host.components.actionButton;
const modalDialog = host.components.modalDialog;
const selectBox = host.components.selectBox;
const selectOption = host.components.selectOption;
const textInput = host.components.textInput;
const toggleSwitch = host.components.toggleSwitch;

const newUrl = ref("");
const newName = ref("");
const newKind = ref<NewsSourceKind>("rss");
const addError = ref("");
const adding = ref(false);
const refreshingAll = ref(false);
const refreshingId = ref("");
const deletingId = ref("");
const importingOpml = ref(false);
const exportingOpml = ref(false);
const pasteMode = ref(false);
const opmlPasteText = ref("");
const opmlFileInput = ref<HTMLInputElement>();

const sources = computed(() => store.state.sources);

async function handleAddSource() {
  const url = newUrl.value.trim();
  if (!url) {
    addError.value = "请输入订阅源 HTTPS 地址";
    return;
  }
  addError.value = "";
  adding.value = true;
  try {
    await store.addLocalSource({
      url,
      name: newName.value.trim() || undefined,
      kind: newKind.value,
      enabled: true,
    });
    newUrl.value = "";
    newName.value = "";
    host.toast.success("已添加本地订阅源");
  } catch (error) {
    addError.value = error instanceof Error ? error.message : "添加订阅源失败";
  } finally {
    adding.value = false;
  }
}

async function handleRefreshAllLocal() {
  if (refreshingAll.value || refreshingId.value || store.state.refreshing) return;
  refreshingAll.value = true;
  try {
    await store.refresh({ scope: "local", force: true });
  } finally {
    refreshingAll.value = false;
  }
}

async function handleRefreshSource(source: NewsSource) {
  if (refreshingAll.value || refreshingId.value || store.state.refreshing) return;
  refreshingId.value = source.id;
  try {
    await store.refresh({ scope: "local", sourceId: source.id, force: true });
  } finally {
    refreshingId.value = "";
  }
}

async function handleDeleteSource(source: NewsSource) {
  const confirmed = await host.confirmDialog.confirm(
    `删除「${source.name}」后，该订阅源及其本地抓取条目都会一并清理。`,
    "删除订阅源",
    { confirmButtonText: "删除", cancelButtonText: "取消", type: "warning", confirmVariant: "danger" },
  ).then(() => true, () => false);
  if (!confirmed) return;
  deletingId.value = source.id;
  try {
    await store.removeLocalSource(source.id);
    host.toast.success("已删除订阅源");
  } catch (error) {
    host.toast.error(error instanceof Error ? error.message : "删除订阅源失败");
  } finally {
    deletingId.value = "";
  }
}

function triggerFilePicker() {
  opmlFileInput.value?.click();
}

async function importOpmlString(xml: string) {
  const trimmed = xml.trim();
  if (!trimmed) return;
  importingOpml.value = true;
  try {
    const res = await store.importSourcesOpml(trimmed);
    opmlPasteText.value = "";
    pasteMode.value = false;
    if (res.failed.length > 0) {
      host.toast.warning(`导入完成：新增 ${res.imported} 个，跳过 ${res.skipped} 个，失败 ${res.failed.length} 个`);
    } else {
      host.toast.success(`已导入 ${res.imported} 个订阅源（跳过 ${res.skipped} 个重复项）`);
    }
  } catch (error) {
    host.toast.error(error instanceof Error ? error.message : "导入 OPML 失败");
  } finally {
    importingOpml.value = false;
  }
}

async function handleOpmlFileChange(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file) return;
  const content = await file.text();
  await importOpmlString(content);
}

async function handleExportOpml() {
  exportingOpml.value = true;
  try {
    const xml = await store.exportSourcesOpml();
    const blob = new Blob([xml], { type: "text/xml;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = "codaNewsSubscriptions.opml";
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
    host.toast.info("已触发 OPML 导出");
  } catch (error) {
    host.toast.error(error instanceof Error ? error.message : "导出 OPML 失败");
  } finally {
    exportingOpml.value = false;
  }
}
</script>

<style scoped lang="scss">
.sourceManagerBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace20);
  max-height: min(65vh, 520px);
  overflow-y: auto;
  padding-right: var(--uiSpace4);

  .managerSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
  }

  .sectionHeading {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);
    font-weight: 600;
  }

  .addFormGrid {
    display: grid;
    grid-template-columns: minmax(0, 1.8fr) minmax(0, 1fr) 110px auto;
    gap: var(--uiSpace8);
    align-items: start;
  }

  .securityHint {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .opmlHead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .opmlButtons {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
  }

  .opmlPasteBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
  }

  .pasteActions {
    display: flex;
    justify-content: flex-end;
  }

  .emptySources {
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    text-align: center;
  }

  .sourceList {
    display: flex;
    flex-direction: column;
  }

  .sourceRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    padding: var(--uiSpace10) 0;
    border-bottom: 1px solid var(--uiBorderSubtle);

    &:last-child {
      border-bottom: 0;
    }
  }

  .sourceMain {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;
    flex: 1;
  }

  .sourceTitleLine {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .sourceName {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sourceKind,
  .sourceCount {
    padding: 1px var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    font-variant-numeric: tabular-nums;
  }

  .sourceUrl {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sourceError {
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
  }

  .sourceControls {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace8);
    flex-shrink: 0;
  }
}

@media (max-width: 640px) {
  .sourceManagerBody .addFormGrid {
    grid-template-columns: 1fr;
  }
}
</style>

<template>
  <modalDialog
    v-model="visible"
    width="600px"
    alignCenter
    @open="onOpen">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="brand"><icon-book-upload aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">导入文献至工作区</span>
      <span class="dialogSubtitle">公开合规信源 · 本机 Zotero 只读同步 · 本地 PDF 与分页 OCR</span>
    </template>

    <div class="importModalBody">
      <div class="tabBar" role="tablist" aria-label="导入方式">
        <button
          v-for="tab in tabs"
          :key="tab.id"
          type="button"
          class="tabButton"
          role="tab"
          :aria-selected="activeTab === tab.id"
          @click="activeTab = tab.id">
          <component :is="tab.icon" :size="15" aria-hidden="true" />
          <span>{{ tab.label }}</span>
        </button>
      </div>

      <!-- 公共 OCR 引擎选择栏：默认快速解析（避免入库同步阻塞），按需选系统 OCR 或多模态精翻 -->
      <div class="ocrOptionBar">
        <selectBox
          v-model="ocrMode"
          size="small"
          class="ocrModeSelect"
          ariaLabel="选择入库解析方式">
          <selectOption value="textLayer" label="快速文本层解析（推荐·秒级）" />
          <selectOption value="system" label="System OCR（macOS 实况文本离线识别）" />
          <selectOption value="vision" label="多模态大模型分页精翻（较慢·含公式）" />
          <selectOption value="none" label="仅导入题录与 PDF" />
        </selectBox>
        <selectBox
          v-if="ocrMode === 'vision'"
          v-model="selectedVisionModel"
          size="small"
          filterable
          class="visionSelect"
          placeholder="选择视觉模型"
          ariaLabel="选择多模态 OCR 视觉模型">
          <selectOption
            v-for="m in visionModelCandidates"
            :key="m.id"
            :label="m.supportsVision ? `${m.label}（视觉）` : m.label"
            :value="m.id" />
        </selectBox>
      </div>

      <!-- Tab 1: 公开信源检索 -->
      <section v-if="activeTab === 'public'" class="tabSection" role="tabpanel" aria-label="公开信源检索">
        <div class="sourceToggleRow" role="group" aria-label="检索信源">
          <button
            v-for="src in literatureSourceOptions"
            :key="src.id"
            type="button"
            class="sourceChip"
            :aria-pressed="selectedSources.includes(src.id)"
            @click="toggleSource(src.id)">
            {{ src.label }}
          </button>
        </div>

        <div class="searchGrid">
          <textInput
            v-model="publicQuery"
            size="small"
            clearable
            placeholder="关键词、标题、作者或 DOI（支持引号精确匹配）…"
            aria-label="公开信源关键词"
            @keydown.enter.prevent="searchPublic" />
          <actionButton
            variant="ink"
            size="medium"
            compactTouch
            :loading="searchingPublic"
            :disabled="!publicQuery.trim() || !selectedSources.length"
            @click="searchPublic">
            <icon-search v-if="!searchingPublic" :size="15" aria-hidden="true" />
            <span>检索</span>
          </actionButton>
        </div>

        <div class="searchFilters">
          <textInput
            v-model="publicCategory"
            size="small"
            clearable
            placeholder="分类/期刊（如 cs.CL、Nature）"
            aria-label="分类或期刊" />
          <textInput
            v-model="publicYearFrom"
            size="small"
            placeholder="起始年份（如 2022）"
            aria-label="起始年份" />
          <label class="checkboxRow">
            <input v-model="openAccessOnly" type="checkbox" class="nativeCheck" />
            <span class="checkVisual" aria-hidden="true">
              <icon-check v-if="openAccessOnly" :size="12" aria-hidden="true" />
            </span>
            <span class="checkLabel">仅开放获取 (OA)</span>
          </label>
        </div>

        <div v-if="publicError" class="inlineError" role="alert">{{ publicError }}</div>
        <div v-else-if="!publicResults.length && !searchingPublic" class="tabEmptyHint">
          支持跨 arXiv、bioRxiv、medRxiv、PubMed 与 OpenAlex 检索；亦可直接输入 DOI 走 OpenAlex 题录与滚雪球补全。
        </div>

        <ul v-else class="resultList">
          <li v-for="item in publicResults" :key="item.id" class="resultItem">
            <div class="resultHead">
              <div class="resultBadges">
                <span class="tagInfo">{{ item.source }}</span>
                <span v-if="item.year" class="tagNeutral tabularNums">{{ item.year }}</span>
                <span v-if="item.citedByCount !== undefined" class="tagNeutral tabularNums">被引 {{ item.citedByCount }}</span>
                <span v-if="item.isOpenAccess" class="tagSuccess">OA 全文</span>
              </div>
              <div class="resultBtns">
                <actionButton
                  v-if="item.doi || item.openAlexId"
                  variant="ghost"
                  size="compact"
                  compactTouch
                  :disabled="searchingPublic"
                  @click="runSnowball(item, 'references')">
                  参考文献
                </actionButton>
                <actionButton
                  v-if="item.doi || item.openAlexId"
                  variant="ghost"
                  size="compact"
                  compactTouch
                  :disabled="searchingPublic"
                  @click="runSnowball(item, 'citedBy')">
                  施引文献
                </actionButton>
                <actionButton
                  variant="secondary"
                  size="compact"
                  compactTouch
                  :loading="importingPublicIds.has(item.id)"
                  :disabled="importedPublicIds.has(item.id)"
                  @click="importPublicItem(item)">
                  {{ importedPublicIds.has(item.id) ? "已入库" : runOcr ? "入库并 OCR" : "入库" }}
                </actionButton>
              </div>
            </div>
            <div class="resultTitle">{{ item.title }}</div>
            <div class="resultMeta">
              <span v-if="item.authors.length">{{ item.authors.slice(0, 4).join(", ") }}</span>
              <span v-if="item.venue">{{ item.venue }}</span>
              <span v-if="item.doi" class="monoTag">{{ item.doi }}</span>
            </div>
            <p v-if="item.abstractText" class="resultAbstract">{{ item.abstractText }}</p>
          </li>
        </ul>
      </section>

      <!-- Tab 2: 本机 Zotero 同步 -->
      <section v-else-if="activeTab === 'zotero'" class="tabSection" role="tabpanel" aria-label="本机 Zotero 同步">
        <div class="zoteroBar">
          <textInput
            v-model="zoteroDataDir"
            size="small"
            clearable
            placeholder="自动探测或手动指定 Zotero 目录…"
            aria-label="Zotero 数据目录" />
          <actionButton variant="secondary" size="medium" compactTouch @click="browseZoteroDir">浏览</actionButton>
          <actionButton variant="secondary" size="medium" compactTouch :loading="loadingZotero" @click="loadZotero">
            探测
          </actionButton>
        </div>

        <div v-if="zoteroStatus" class="zoteroStatusLine">
          <span class="statusDot" :class="{ ok: zoteroStatus.detected }" aria-hidden="true" />
          <span>
            {{ zoteroStatus.detected ? `已连接 ${zoteroStatus.dataDir || "Zotero"}` : (zoteroStatus.message || "未检测到 Zotero 目录") }}
          </span>
        </div>

        <div v-if="zoteroStatus?.detected" class="zoteroFilterBar">
          <selectBox
            v-model="zoteroCollectionKey"
            size="small"
            class="zoteroCollectionSelect"
            placeholder="全部分类"
            ariaLabel="Zotero 分类"
            @change="loadZoteroItems">
            <selectOption label="全部分类" value="" />
            <selectOption
              v-for="col in zoteroCollections"
              :key="col.key"
              :label="col.itemCount !== undefined ? `${col.name} (${col.itemCount})` : col.name"
              :value="col.key" />
          </selectBox>
          <textInput
            v-model="zoteroQuery"
            size="small"
            clearable
            placeholder="筛选题录…"
            aria-label="搜索 Zotero 题录"
            @keydown.enter.prevent="loadZoteroItems" />
        </div>

        <div v-if="zoteroError" class="inlineError" role="alert">{{ zoteroError }}</div>
        <div v-else-if="!zoteroItems.length && !loadingZotero" class="tabEmptyHint">
          {{ zoteroStatus?.detected ? "当前分类下暂无匹配题录。" : "请先确认 Zotero 数据目录（如 ~/Zotero），只读快照不会锁住 Zotero。" }}
        </div>

        <ul v-else class="resultList">
          <li
            v-for="item in zoteroItems"
            :key="item.key"
            class="resultItem selectable"
            :class="{ selected: selectedZoteroKeys.has(item.key) }"
            @click="toggleZoteroKey(item.key)">
            <div class="zoteroRow">
              <span class="checkVisual" :class="{ checked: selectedZoteroKeys.has(item.key) }" aria-hidden="true">
                <icon-check v-if="selectedZoteroKeys.has(item.key)" :size="12" aria-hidden="true" />
              </span>
              <div class="zoteroRowContent">
                <div class="resultHead">
                  <span class="resultTitle">{{ item.title }}</span>
                  <span :class="item.hasPdf ? 'tagSuccess' : 'tagNeutral'">
                    {{ item.hasPdf ? "已附带本地 PDF" : "仅题录" }}
                  </span>
                </div>
                <div class="resultMeta">
                  <span v-if="item.authors.length">{{ item.authors.slice(0, 3).join(", ") }}</span>
                  <span v-if="item.year" class="tabularNums">{{ item.year }}</span>
                  <span v-if="item.venue">{{ item.venue }}</span>
                </div>
              </div>
            </div>
          </li>
        </ul>
      </section>

      <!-- Tab 3: 导入本地 PDF -->
      <section v-else class="tabSection" role="tabpanel" aria-label="导入本地 PDF">
        <div class="localPdfBox">
          <p class="localPdfDesc">
            选择本机 PDF 文件复制入 `literature/&lt;slug&gt;/source.pdf`，后端将自动抽取内嵌 DOI 并经 Crossref / OpenAlex 补全题录与 BibTeX。
          </p>
          <div class="localPdfRow">
            <textInput
              v-model="localPdfPath"
              size="small"
              clearable
              placeholder="选择或输入本地 PDF 绝对路径…"
              aria-label="本地 PDF 文件路径" />
            <actionButton variant="secondary" size="medium" compactTouch :loading="pickingPdf" @click="pickLocalPdf">
              <icon-file-upload v-if="!pickingPdf" :size="15" aria-hidden="true" />
              <span>选择 PDF</span>
            </actionButton>
          </div>
          <div v-if="localPdfError" class="inlineError" role="alert">{{ localPdfError }}</div>
        </div>
      </section>
    </div>

    <template #footer>
      <actionButton
        v-if="activeTab === 'zotero'"
        variant="ink"
        size="medium"
        compactTouch
        :loading="syncingZotero"
        :disabled="!selectedZoteroKeys.size || syncingZotero"
        @click="syncSelectedZotero">
        同步所选至工作区 ({{ selectedZoteroKeys.size }})
      </actionButton>
      <actionButton
        v-else-if="activeTab === 'localPdf'"
        variant="ink"
        size="medium"
        compactTouch
        :loading="importingPdf"
        :disabled="!localPdfPath.trim() || importingPdf"
        @click="importLocalPdfFile">
        {{ runOcr ? "导入并执行分页 OCR" : "导入本地 PDF" }}
      </actionButton>
      <actionButton variant="secondary" size="medium" compactTouch @click="visible = false">
        关闭
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { IconBooks, IconBookUpload, IconCheck, IconFileTypePdf, IconFileUpload, IconSearch, IconWorld } from "@tabler/icons-vue";
import {
  scienceApi,
  scienceErrorMessage,
  type PublicLiteratureItem,
  type SciencePaper,
  type ZoteroCollection,
  type ZoteroItem,
  type ZoteroStatus,
} from "../../api";
import { useScienceHost } from "../../host";
import { literatureSourceOptions, type LiteratureSource } from "../../presets";

const {
  availableModels,
  defaultModelId,
  selectDirectory,
  selectPdfFile,
  toast,
  components: { actionButton, modalDialog, selectBox, selectOption, textInput },
} = useScienceHost();

const visible = defineModel<boolean>({ default: false });
const props = defineProps<{ directory: string }>();
const emit = defineEmits<{ imported: [paper?: SciencePaper] }>();

type TabId = "public" | "zotero" | "localPdf";
const tabs: readonly { id: TabId; label: string; icon: typeof IconWorld }[] = [
  { id: "public", label: "公开信源检索", icon: IconWorld },
  { id: "zotero", label: "本机 Zotero 同步", icon: IconBooks },
  { id: "localPdf", label: "导入本地 PDF", icon: IconFileTypePdf },
];

const activeTab = ref<TabId>("public");
const ocrMode = ref<"textLayer" | "system" | "vision" | "none">("textLayer");
const runOcr = computed(() => ocrMode.value === "system" || ocrMode.value === "vision");
const selectedVisionModel = ref("");

const visionModelCandidates = computed(() => {
  const list = [...availableModels.value];
  return list.sort((a, b) => Number(Boolean(b.supportsVision)) - Number(Boolean(a.supportsVision)));
});

// 公开信源检索状态
const selectedSources = ref<LiteratureSource[]>(["arxiv", "openalex", "pubmed"]);
const publicQuery = ref("");
const publicCategory = ref("");
const publicYearFrom = ref("");
const openAccessOnly = ref(false);
const searchingPublic = ref(false);
const publicError = ref("");
const publicResults = ref<PublicLiteratureItem[]>([]);
const importingPublicIds = ref(new Set<string>());
const importedPublicIds = ref(new Set<string>());

// Zotero 状态
const zoteroDataDir = ref("");
const zoteroStatus = ref<ZoteroStatus | null>(null);
const zoteroCollections = ref<ZoteroCollection[]>([]);
const zoteroCollectionKey = ref("");
const zoteroQuery = ref("");
const zoteroItems = ref<ZoteroItem[]>([]);
const selectedZoteroKeys = ref(new Set<string>());
const loadingZotero = ref(false);
const syncingZotero = ref(false);
const zoteroError = ref("");

// 本地 PDF 状态
const localPdfPath = ref("");
const pickingPdf = ref(false);
const importingPdf = ref(false);
const localPdfError = ref("");

let lifetime = new AbortController();

onBeforeUnmount(() => lifetime.abort());

function onOpen() {
  if (!selectedVisionModel.value) {
    const firstVision = visionModelCandidates.value.find(item => item.supportsVision)
      ?? visionModelCandidates.value.find(item => item.id === defaultModelId.value)
      ?? visionModelCandidates.value[0];
    selectedVisionModel.value = firstVision?.id ?? "";
  }
  if (!zoteroStatus.value) {
    void loadZotero();
  }
}

function toggleSource(id: LiteratureSource) {
  if (selectedSources.value.includes(id)) {
    selectedSources.value = selectedSources.value.filter(item => item !== id);
  } else {
    selectedSources.value = [...selectedSources.value, id];
  }
}

async function searchPublic() {
  if (!publicQuery.value.trim() || !selectedSources.value.length || searchingPublic.value) return;
  searchingPublic.value = true;
  publicError.value = "";
  try {
    const yearFromNum = Number.parseInt(publicYearFrom.value.trim(), 10);
    const res = await scienceApi.searchLiterature(
      {
        sources: selectedSources.value,
        query: publicQuery.value.trim(),
        category: publicCategory.value.trim() || undefined,
        yearFrom: Number.isFinite(yearFromNum) ? yearFromNum : undefined,
        openAccessOnly: openAccessOnly.value || undefined,
        limit: 25,
      },
      lifetime.signal,
    );
    publicResults.value = res.items;
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") return;
    publicError.value = scienceErrorMessage(error, "检索公开信源失败");
  } finally {
    searchingPublic.value = false;
  }
}

async function runSnowball(item: PublicLiteratureItem, direction: "citedBy" | "references") {
  if (searchingPublic.value) return;
  searchingPublic.value = true;
  publicError.value = "";
  try {
    const res = await scienceApi.snowballLiterature(
      {
        doi: item.doi,
        openAlexId: item.openAlexId,
        direction,
      },
      lifetime.signal,
    );
    publicResults.value = res.items;
    toast.info(`已展开「${item.title.slice(0, 20)}…」的${direction === "citedBy" ? "施引文献" : "参考文献"}`);
  } catch (error) {
    publicError.value = scienceErrorMessage(error, "引文滚雪球查询失败");
  } finally {
    searchingPublic.value = false;
  }
}

async function importPublicItem(item: PublicLiteratureItem) {
  if (importingPublicIds.value.has(item.id)) return;
  importingPublicIds.value.add(item.id);
  try {
    const res = await scienceApi.importLiterature({
      directory: props.directory,
      source: "public",
      item,
      ocrMode: ocrMode.value,
      runOcr: ocrMode.value === "vision" && Boolean(selectedVisionModel.value),
      visionModelId: ocrMode.value === "vision" ? selectedVisionModel.value || undefined : undefined,
    });
    importedPublicIds.value.add(item.id);
    toast.success(ocrMode.value === "system" ? "文献已通过系统 OCR 快速入库" : ocrMode.value === "vision" ? "文献已入库并完成多模态 OCR" : "文献已入库");
    emit("imported", res.paper);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "文献入库失败"));
  } finally {
    importingPublicIds.value.delete(item.id);
  }
}

async function browseZoteroDir() {
  const dir = await selectDirectory();
  if (!dir) return;
  zoteroDataDir.value = dir;
  await loadZotero();
}

async function loadZotero() {
  loadingZotero.value = true;
  zoteroError.value = "";
  selectedZoteroKeys.value.clear();
  try {
    const dir = zoteroDataDir.value.trim() || undefined;
    const status = await scienceApi.getZoteroStatus(dir, lifetime.signal);
    zoteroStatus.value = status;
    if (status.dataDir && !dir) zoteroDataDir.value = status.dataDir;
    if (!status.detected) {
      zoteroCollections.value = [];
      zoteroItems.value = [];
      return;
    }
    const [cols, items] = await Promise.all([
      scienceApi.getZoteroCollections(zoteroDataDir.value.trim() || undefined, lifetime.signal),
      scienceApi.getZoteroItems(
        {
          dataDir: zoteroDataDir.value.trim() || undefined,
          collectionKey: zoteroCollectionKey.value || undefined,
          query: zoteroQuery.value.trim() || undefined,
        },
        lifetime.signal,
      ),
    ]);
    zoteroCollections.value = cols;
    zoteroItems.value = items;
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") return;
    zoteroError.value = scienceErrorMessage(error, "读取 Zotero 数据失败");
  } finally {
    loadingZotero.value = false;
  }
}

async function loadZoteroItems() {
  if (!zoteroStatus.value?.detected) return;
  loadingZotero.value = true;
  zoteroError.value = "";
  try {
    zoteroItems.value = await scienceApi.getZoteroItems(
      {
        dataDir: zoteroDataDir.value.trim() || undefined,
        collectionKey: zoteroCollectionKey.value || undefined,
        query: zoteroQuery.value.trim() || undefined,
      },
      lifetime.signal,
    );
  } catch (error) {
    zoteroError.value = scienceErrorMessage(error, "筛选 Zotero 题录失败");
  } finally {
    loadingZotero.value = false;
  }
}

function toggleZoteroKey(key: string) {
  if (selectedZoteroKeys.value.has(key)) selectedZoteroKeys.value.delete(key);
  else selectedZoteroKeys.value.add(key);
}

async function syncSelectedZotero() {
  if (!selectedZoteroKeys.value.size || syncingZotero.value) return;
  syncingZotero.value = true;
  try {
    const res = await scienceApi.syncZoteroItems({
      directory: props.directory,
      dataDir: zoteroDataDir.value.trim() || undefined,
      itemKeys: [...selectedZoteroKeys.value],
      runOcr: runOcr.value && Boolean(selectedVisionModel.value),
      visionModelId: runOcr.value ? selectedVisionModel.value || undefined : undefined,
    });
    toast.success(`已同步 ${res.imported.length} 篇 Zotero 文献`);
    selectedZoteroKeys.value.clear();
    emit("imported", res.imported[0]);
    visible.value = false;
  } catch (error) {
    toast.error(scienceErrorMessage(error, "同步 Zotero 文献失败"));
  } finally {
    syncingZotero.value = false;
  }
}

async function pickLocalPdf() {
  if (pickingPdf.value) return;
  localPdfError.value = "";
  if (!selectPdfFile) {
    toast.info("当前宿主未注册文件选择对话框，请直接填写 PDF 本地绝对路径");
    return;
  }
  pickingPdf.value = true;
  try {
    const file = await selectPdfFile();
    if (file) localPdfPath.value = file;
  } catch (error) {
    localPdfError.value = scienceErrorMessage(error, "选择本地 PDF 失败");
  } finally {
    pickingPdf.value = false;
  }
}

async function importLocalPdfFile() {
  if (!localPdfPath.value.trim() || importingPdf.value) return;
  importingPdf.value = true;
  localPdfError.value = "";
  try {
    const res = await scienceApi.importLiterature({
      directory: props.directory,
      source: "localPdf",
      localPdfPath: localPdfPath.value.trim(),
      ocrMode: ocrMode.value,
      runOcr: ocrMode.value === "vision" && Boolean(selectedVisionModel.value),
      visionModelId: ocrMode.value === "vision" ? selectedVisionModel.value || undefined : undefined,
    });
    toast.success(ocrMode.value === "system" ? "本地 PDF 已通过系统 OCR 快速导入" : ocrMode.value === "vision" ? "本地 PDF 已导入并完成多模态 OCR" : "本地 PDF 已导入");
    localPdfPath.value = "";
    emit("imported", res.paper);
    visible.value = false;
  } catch (error) {
    localPdfError.value = scienceErrorMessage(error, "导入本地 PDF 失败");
  } finally {
    importingPdf.value = false;
  }
}
</script>

<style scoped lang="scss">
.importModalBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  text-align: left;

  .tabBar {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);

    .tabButton {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace6);
      height: 30px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
      &[aria-selected="true"] {
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
        color: var(--uiTextPrimary);
      }
    }
  }

  .ocrOptionBar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .visionSelect {
      width: 200px;
    }
  }

  .checkboxRow {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    cursor: pointer;
    user-select: none;

    .nativeCheck {
      position: absolute;
      width: 1px;
      height: 1px;
      margin: -1px;
      padding: 0;
      overflow: hidden;
      clip: rect(0 0 0 0);
      white-space: nowrap;
      border: 0;

      &:focus-visible + .checkVisual { background: var(--uiBrandTintStrong); }
      &:checked + .checkVisual {
        background: var(--uiBrand);
        box-shadow: none;
        color: var(--uiTextOnBrand);
      }
    }
  }

  .checkVisual {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 16px;
    height: 16px;
    border-radius: 4px;
    background: transparent;
    box-shadow: inset 0 0 0 1.5px var(--uiBorderControl);
    transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);

    &.checked {
      background: var(--uiBrand);
      box-shadow: none;
      color: var(--uiTextOnBrand);
    }
  }

  .tabSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .sourceToggleRow {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);

    .sourceChip {
      height: 28px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 500;
      cursor: pointer;

      &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      &[aria-pressed="true"] {
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }
    }
  }

  .searchGrid,
  .zoteroBar,
  .localPdfRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .searchFilters {
    display: grid;
    grid-template-columns: 1fr 140px auto;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .zoteroFilterBar {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    .zoteroCollectionSelect {
      width: 190px;
      flex-shrink: 0;
    }
  }

  .zoteroStatusLine {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);

    .statusDot {
      width: 7px;
      height: 7px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningIcon);
      &.ok { background: var(--uiSuccessIcon); }
    }
  }

  .inlineError {
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
  }

  .tabEmptyHint {
    padding: var(--uiSpace24) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-align: center;
  }

  .resultList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    max-height: 300px;
    overflow-y: auto;
    margin: 0;
    padding: var(--uiSpace2);
    list-style: none;

    .resultItem {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgNode);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

      &.selectable { cursor: pointer; }
      &.selectable:hover { background: var(--uiFillSubtle); }
      &.selected { background: var(--uiBrandTint); }

      .zoteroRow {
        display: flex;
        align-items: flex-start;
        gap: var(--uiSpace12);
      }

      .zoteroRowContent {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);
        flex: 1;
        min-width: 0;
      }

      .resultHead {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace6);
      }

      .resultBadges,
      .resultBtns {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: var(--uiSpace6);
      }

      .tagInfo,
      .tagNeutral,
      .tagSuccess {
        padding: var(--uiSpace2) var(--uiSpace8);
        border-radius: var(--uiRadiusFull);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }

      .tagInfo { background: var(--uiInfoTint); color: var(--uiInfoText); }
      .tagNeutral { background: var(--uiFillDefault); color: var(--uiTextSecondary); }
      .tagSuccess { background: var(--uiSuccessTint); color: var(--uiSuccessText); }

      .resultTitle {
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        font-weight: 600;
      }

      .resultMeta {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace8);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }

      .monoTag { font-family: var(--uiFontMono); font-variant-numeric: tabular-nums slashed-zero; color: var(--uiTextTertiary); }
      .tabularNums { font-variant-numeric: tabular-nums; }

      .resultAbstract {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        display: -webkit-box;
        -webkit-line-clamp: 2;
        -webkit-box-orient: vertical;
        overflow: hidden;
      }
    }
  }

  .localPdfBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .localPdfDesc {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }
  }
}
</style>

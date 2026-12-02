<template>
  <modalDialog
    v-model="visible"
    width="560px"
    alignCenter
    @open="loadConfig">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="info"><icon-radar aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">本课题文献雷达</span>
      <span class="dialogSubtitle">围绕当前论文工作区配置关注词与信源，增量拉取未读新稿并防撞车</span>
    </template>

    <div class="radarBody" :aria-busy="loadingConfig || refreshing">
      <div class="radarSection">
        <span class="sectionLabel">监听信源</span>
        <div class="sourceChips">
          <button
            v-for="src in literatureSourceOptions"
            :key="src.id"
            type="button"
            class="sourceChip"
            :aria-pressed="sources.includes(src.id)"
            @click="toggleSource(src.id)">
            {{ src.label }}
          </button>
        </div>
      </div>

      <div class="radarSection">
        <span class="sectionLabel">关注关键词</span>
        <div class="keywordInputRow">
          <textInput
            v-model="newKeyword"
            size="small"
            clearable
            placeholder="输入关注词后按 Enter 添加，如 urban heat island"
            aria-label="新增课题关注词"
            @keydown.enter.prevent="addKeyword" />
          <actionButton variant="secondary" size="medium" compactTouch :disabled="!newKeyword.trim()" @click="addKeyword">
            添加
          </actionButton>
        </div>
        <div v-if="keywords.length" class="tagList">
          <span v-for="kw in keywords" :key="kw" class="kwTag">
            <span>{{ kw }}</span>
            <button type="button" class="kwRemove" :aria-label="`移除关键词 ${kw}`" @click="removeKeyword(kw)">
              <icon-x :size="12" aria-hidden="true" />
            </button>
          </span>
        </div>
      </div>

      <div class="radarSection">
        <label class="sectionLabel" for="radarCategoriesInput">分类 / 期刊范围（逗号分隔，可选）</label>
        <textInput
          id="radarCategoriesInput"
          v-model="categoriesText"
          size="small"
          clearable
          placeholder="如 cs.CL, econ.EM, bioinformatics" />
      </div>

      <div class="radarActions">
        <actionButton variant="secondary" size="medium" compactTouch :loading="saving" @click="saveConfig">
          保存雷达规则
        </actionButton>
        <actionButton variant="ink" size="medium" compactTouch :loading="refreshing" @click="refreshNow">
          <icon-refresh v-if="!refreshing" :size="15" aria-hidden="true" />
          <span>保存并拉取未读新稿</span>
        </actionButton>
      </div>

      <div v-if="errorMsg" class="errorBanner" role="alert">{{ errorMsg }}</div>

      <div v-if="newPapers.length" class="newPapersBlock">
        <div class="newPapersHeader">
          <span>增量新稿 ({{ newPapers.length }})</span>
        </div>
        <ul class="newPapersList">
          <li v-for="item in newPapers" :key="item.id" class="newPaperCard">
            <div class="paperRowTop">
              <span class="sourceTag">{{ item.source }}</span>
              <span v-if="item.publishedAt || item.year" class="dateText">{{ item.publishedAt || item.year }}</span>
              <actionButton
                variant="secondary"
                size="compact"
                compactTouch
                class="importBtn"
                :loading="importingIds.has(item.id)"
                :disabled="importedIds.has(item.id)"
                @click="importPaper(item)">
                {{ importedIds.has(item.id) ? "已入库" : "一键入库" }}
              </actionButton>
            </div>
            <div class="paperTitle">{{ item.title }}</div>
            <div v-if="item.authors.length" class="paperAuthors">{{ item.authors.slice(0, 3).join(", ") }}</div>
          </li>
        </ul>
      </div>
      <div v-else-if="hasRefreshed && !refreshing && !errorMsg" class="emptyHint">
        暂未发现未读增量新稿。
      </div>
    </div>

    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="visible = false">关闭</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { IconRadar, IconRefresh, IconX } from "@tabler/icons-vue";
import { scienceApi, scienceErrorMessage, type PublicLiteratureItem, type SciencePaper } from "../../api";
import { useScienceHost } from "../../host";
import { literatureSourceOptions, type LiteratureSource } from "../../presets";

const {
  toast,
  components: { actionButton, modalDialog, textInput },
} = useScienceHost();

const visible = defineModel<boolean>({ default: false });
const props = defineProps<{ directory: string }>();
const emit = defineEmits<{ imported: [paper?: SciencePaper] }>();

const sources = ref<LiteratureSource[]>(["arxiv", "openalex"]);
const keywords = ref<string[]>([]);
const newKeyword = ref("");
const categoriesText = ref("");
const loadingConfig = ref(false);
const saving = ref(false);
const refreshing = ref(false);
const hasRefreshed = ref(false);
const errorMsg = ref("");
const newPapers = ref<PublicLiteratureItem[]>([]);
const importingIds = ref(new Set<string>());
const importedIds = ref(new Set<string>());
let lifetime = new AbortController();

onBeforeUnmount(() => lifetime.abort());

async function loadConfig() {
  loadingConfig.value = true;
  errorMsg.value = "";
  try {
    const cfg = await scienceApi.getRadarConfig(props.directory, lifetime.signal);
    if (cfg.sources?.length) sources.value = cfg.sources;
    keywords.value = cfg.keywords ?? [];
    categoriesText.value = (cfg.categories ?? []).join(", ");
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") return;
    // 新工作区可能尚无雷达配置文件，保留默认值
  } finally {
    loadingConfig.value = false;
  }
}

function toggleSource(id: LiteratureSource) {
  if (sources.value.includes(id)) sources.value = sources.value.filter(item => item !== id);
  else sources.value = [...sources.value, id];
}

function addKeyword() {
  const kw = newKeyword.value.trim();
  if (!kw) return;
  if (!keywords.value.includes(kw)) keywords.value = [...keywords.value, kw];
  newKeyword.value = "";
}

function removeKeyword(kw: string) {
  keywords.value = keywords.value.filter(item => item !== kw);
}

async function persistConfig() {
  const categories = categoriesText.value
    .split(/[,，]/)
    .map(item => item.trim())
    .filter(Boolean);
  await scienceApi.saveRadarConfig(
    {
      directory: props.directory,
      keywords: keywords.value,
      sources: sources.value,
      categories,
    },
    lifetime.signal,
  );
}

async function saveConfig() {
  if (saving.value) return;
  saving.value = true;
  errorMsg.value = "";
  try {
    await persistConfig();
    toast.success("文献雷达配置已保存");
  } catch (error) {
    errorMsg.value = scienceErrorMessage(error, "保存雷达配置失败");
  } finally {
    saving.value = false;
  }
}

async function refreshNow() {
  if (refreshing.value) return;
  refreshing.value = true;
  errorMsg.value = "";
  hasRefreshed.value = true;
  try {
    await persistConfig();
    const res = await scienceApi.refreshRadar(props.directory, lifetime.signal);
    newPapers.value = res.items;
  } catch (error) {
    if ((error as { name?: string })?.name === "AbortError") return;
    errorMsg.value = scienceErrorMessage(error, "拉取增量新稿失败");
  } finally {
    refreshing.value = false;
  }
}

async function importPaper(item: PublicLiteratureItem) {
  if (importingIds.value.has(item.id)) return;
  importingIds.value.add(item.id);
  try {
    const res = await scienceApi.importLiterature({
      directory: props.directory,
      source: "public",
      item,
      runOcr: false,
    });
    importedIds.value.add(item.id);
    toast.success("已入库当前论文工作区");
    emit("imported", res.paper);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "入库失败"));
  } finally {
    importingIds.value.delete(item.id);
  }
}
</script>

<style scoped lang="scss">
.radarBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  text-align: left;

  .radarSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .sectionLabel {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 500;
    }

    .sourceChips,
    .tagList {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace6);
    }

    .sourceChip {
      height: 28px;
      padding: 0 var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-weight: 500;
      cursor: pointer;

      &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      &[aria-pressed="true"] { background: var(--uiBrandTint); color: var(--uiBrandText); }
    }

    .keywordInputRow {
      display: flex;
      gap: var(--uiSpace8);
      align-items: center;
    }

    .kwTag {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      padding: var(--uiSpace2) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontLabel);

      .kwRemove {
        display: inline-grid;
        place-items: center;
        width: 16px;
        height: 16px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;
        &:hover { color: var(--uiDangerText); background: var(--uiDangerTint); }
        &:focus-visible { outline: none; color: var(--uiDangerText); background: var(--uiDangerTintHover); }
      }
    }
  }

  .radarActions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--uiSpace8);
  }

  .errorBanner {
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
  }

  .emptyHint {
    padding: var(--uiSpace20);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    text-align: center;
  }

  .newPapersBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);

    .newPapersHeader {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-weight: 600;
    }

    .newPapersList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);
      max-height: 240px;
      overflow-y: auto;
      margin: 0;
      padding: var(--uiSpace2);
      list-style: none;

      .newPaperCard {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);
        padding: var(--uiSpace12);
        border-radius: var(--uiRadiusMd);
        background: var(--uiBgNode);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

        .paperRowTop {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);

          .sourceTag {
            padding: var(--uiSpace2) var(--uiSpace8);
            border-radius: var(--uiRadiusFull);
            background: var(--uiInfoTint);
            color: var(--uiInfoText);
            font-size: var(--uiFontCaption);
          }

          .dateText {
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            font-variant-numeric: tabular-nums;
          }

          .importBtn {
            margin-left: auto;
          }
        }

        .paperTitle {
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          font-weight: 600;
        }

        .paperAuthors {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
        }
      }
    }
  }
}
</style>

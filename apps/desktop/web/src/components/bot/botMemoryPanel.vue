<template>
  <div class="botMemoryPanel">
    <div class="memoryHeaderBar">
      <span class="consolidateMeta">
        {{ view.consolidatedAt ? `整理于 ${formatTime(view.consolidatedAt)}` : "尚未整理" }}
      </span>
      <div class="headerButtons">
        <actionButton
          variant="secondary"
          size="small"
          compactTouch
          :loading="consolidating"
          :disabled="loading"
          aria-label="立即整理本会话记忆"
          @click="consolidateSession">
          <icon-sparkles v-if="!consolidating" :size="14" aria-hidden="true" />
          <span>整理</span>
        </actionButton>
        <actionButton
          variant="secondary"
          size="small"
          compactTouch
          :disabled="loading || !view.loaded"
          aria-label="编辑会话记忆档案"
          @click="openEditor">
          <icon-edit :size="14" aria-hidden="true" />
          <span>档案</span>
        </actionButton>
      </div>
    </div>

    <inlineAlert v-if="errorText" :title="errorText" type="error" showIcon />

    <div v-if="loading && !view.loaded" class="panelEmpty" role="status" aria-busy="true">正在读取记忆档案…</div>
    <template v-else>
      <article v-if="view.l0Abstract" class="abstractCard">
        <span class="abstractLabel">L0 摘要</span>
        <p class="abstractText">{{ view.l0Abstract }}</p>
      </article>

      <section v-if="view.entries.length" class="cardSection" aria-label="高熵记忆卡片">
        <div class="sectionHead">
          <span class="sectionLabel">高熵记忆</span>
          <span class="sectionCount">{{ view.entries.length }}</span>
        </div>
        <div class="memoryGrid">
          <article
            v-for="item in view.entries"
            :key="item.id"
            class="memoryCard"
            :class="{ explicitCard: item.tier === 'S', editingCard: cardEdit.id === item.id }"
            :role="cardEdit.id === item.id ? undefined : 'button'"
            :tabindex="cardEdit.id === item.id ? undefined : 0"
            :aria-label="cardEdit.id === item.id ? undefined : `编辑记忆：${item.content}`"
            @click="cardEdit.id !== item.id && startEditHigh(item)"
            @keydown.enter.self.prevent="cardEdit.id !== item.id && startEditHigh(item)"
            @keydown.space.self.prevent="cardEdit.id !== item.id && startEditHigh(item)"
            @keydown.esc.stop="cardEdit.id === item.id && cancelCardEdit()">
            <div class="cardTop">
              <div class="cardBadges">
                <statusTag :tone="(cardEdit.id === item.id ? cardEdit.tier : item.tier) === 'S' ? 'success' : 'info'" size="small">
                  {{ (cardEdit.id === item.id ? cardEdit.tier : item.tier) === "S" ? "S · 锁定" : "A · 长期" }}
                </statusTag>
                <span class="kindText">{{ kindLabel(item.kind) }}</span>
              </div>
              <div class="cardActions">
                <actionButton
                  variant="ghost"
                  size="small"
                  iconOnly
                  compactTouch
                  :loading="actingId === item.id"
                  :title="(cardEdit.id === item.id ? cardEdit.tier : item.tier) === 'S' ? '取消锁定（转为 A 级）' : '锁定为最高熵（删会话时保留）'"
                  :aria-label="(cardEdit.id === item.id ? cardEdit.tier : item.tier) === 'S' ? '取消锁定（转为 A 级）' : '锁定为最高熵（删会话时保留）'"
                  @click.stop="cardEdit.id === item.id ? toggleEditingTier() : toggleStar(item)">
                  <icon-star-filled v-if="(cardEdit.id === item.id ? cardEdit.tier : item.tier) === 'S'" :size="14" class="starOn" aria-hidden="true" />
                  <icon-star v-else :size="14" aria-hidden="true" />
                </actionButton>
                <actionButton
                  variant="ghost"
                  size="small"
                  iconOnly
                  compactTouch
                  :disabled="actingId === item.id || cardEdit.saving"
                  title="移除记忆"
                  aria-label="移除记忆"
                  @click.stop="deleteItem(item.id)">
                  <icon-trash :size="14" aria-hidden="true" />
                </actionButton>
              </div>
            </div>
            <div v-if="cardEdit.id === item.id" class="cardInlineEditor" @click.stop>
              <textInput
                v-model="cardEdit.content"
                type="textarea"
                autofocus
                :autosize="{ minRows: 2, maxRows: 6 }"
                :maxlength="500"
                resize="none"
                placeholder="输入记忆内容"
                aria-label="编辑记忆内容"
                @keydown.esc.stop.prevent="cancelCardEdit"
                @keydown.meta.enter.prevent="saveCardEdit"
                @keydown.ctrl.enter.prevent="saveCardEdit" />
              <textInput
                v-model="cardEdit.why"
                size="small"
                :maxlength="200"
                placeholder="依据说明（可选）"
                aria-label="编辑记忆依据"
                @keydown.esc.stop.prevent="cancelCardEdit"
                @keydown.meta.enter.prevent="saveCardEdit"
                @keydown.ctrl.enter.prevent="saveCardEdit" />
              <div class="cardEditActions">
                <actionButton variant="ghost" size="small" compactTouch :disabled="cardEdit.saving" @click="cancelCardEdit">
                  取消
                </actionButton>
                <actionButton
                  variant="ink"
                  size="small"
                  compactTouch
                  :loading="cardEdit.saving"
                  :disabled="!cardEdit.content.trim()"
                  @click="saveCardEdit">
                  保存
                </actionButton>
              </div>
            </div>
            <template v-else>
              <p class="cardContent">{{ item.content }}</p>
              <p v-if="item.why" class="cardWhy">依据：{{ item.why }}</p>
            </template>
          </article>
        </div>
      </section>
      <p v-else class="panelEmpty">本会话还没有沉淀高熵记忆。</p>

      <section v-if="view.skills.length" class="cardSection" aria-label="沉淀流程技能">
        <div class="sectionHead">
          <span class="sectionLabel">沉淀技能（SKILL.md）</span>
          <span class="sectionCount">{{ view.skills.length }}</span>
        </div>
        <div class="memoryGrid">
          <article v-for="skill in view.skills" :key="skill.slug" class="skillCard">
            <div class="skillTop">
              <button
                type="button"
                class="skillToggle"
                :aria-expanded="expandedSkill === skill.slug"
                @click="expandedSkill = expandedSkill === skill.slug ? '' : skill.slug">
                <span class="skillTitleRow">
                  <icon-book-2 class="skillIcon" :size="15" aria-hidden="true" />
                  <strong class="skillName">{{ skill.name }}</strong>
                </span>
                <span class="skillDesc">{{ skill.description || skill.relativePath }}</span>
              </button>
              <actionButton
                variant="secondary"
                size="small"
                compactTouch
                :loading="copyingSlug === skill.slug"
                aria-label="复制到全局共享技能"
                @click="copySkillGlobal(skill.slug)">
                <icon-share-3 :size="13" aria-hidden="true" />
                <span>全局</span>
              </actionButton>
            </div>
            <pre v-if="expandedSkill === skill.slug" class="skillPreview">{{ skill.content }}</pre>
          </article>
        </div>
      </section>

      <disclosureSection
        v-if="view.ephemeralEntries.length"
        :title="`临时低熵记忆（${view.ephemeralEntries.length}）`"
        borderless>
        <div class="memoryGrid ephemeralGrid">
          <article
            v-for="eph in view.ephemeralEntries"
            :key="eph.id"
            class="memoryCard ephemeralCard"
            :class="{ editingCard: cardEdit.id === eph.id }"
            :role="cardEdit.id === eph.id ? undefined : 'button'"
            :tabindex="cardEdit.id === eph.id ? undefined : 0"
            :aria-label="cardEdit.id === eph.id ? undefined : `编辑临时记忆：${eph.content}`"
            @click="cardEdit.id !== eph.id && startEditEphemeral(eph)"
            @keydown.enter.self.prevent="cardEdit.id !== eph.id && startEditEphemeral(eph)"
            @keydown.space.self.prevent="cardEdit.id !== eph.id && startEditEphemeral(eph)"
            @keydown.esc.stop="cardEdit.id === eph.id && cancelCardEdit()">
            <div class="cardTop">
              <span class="ephMeta">留存 {{ retentionPercent(eph.retention) }}% · 命中 {{ eph.hitCount }} 次</span>
              <div class="cardActions">
                <actionButton
                  variant="ghost"
                  size="small"
                  iconOnly
                  compactTouch
                  :loading="actingId === eph.id"
                  title="提拔为最高熵记忆"
                  aria-label="提拔为最高熵记忆"
                  @click.stop="promoteEphemeral(eph.id)">
                  <icon-star :size="14" aria-hidden="true" />
                </actionButton>
                <actionButton
                  variant="ghost"
                  size="small"
                  iconOnly
                  compactTouch
                  :disabled="actingId === eph.id || cardEdit.saving"
                  title="删除临时记忆"
                  aria-label="删除临时记忆"
                  @click.stop="deleteItem(eph.id)">
                  <icon-trash :size="14" aria-hidden="true" />
                </actionButton>
              </div>
            </div>
            <div class="retentionTrack" aria-hidden="true">
              <span class="retentionFill" :style="{ width: `${retentionPercent(eph.retention)}%` }" />
            </div>
            <div v-if="cardEdit.id === eph.id" class="cardInlineEditor" @click.stop>
              <textInput
                v-model="cardEdit.content"
                type="textarea"
                autofocus
                :autosize="{ minRows: 2, maxRows: 5 }"
                :maxlength="500"
                resize="none"
                placeholder="输入临时记忆内容"
                aria-label="编辑临时记忆内容"
                @keydown.esc.stop.prevent="cancelCardEdit"
                @keydown.meta.enter.prevent="saveCardEdit"
                @keydown.ctrl.enter.prevent="saveCardEdit" />
              <div class="cardEditActions">
                <actionButton variant="ghost" size="small" compactTouch :disabled="cardEdit.saving" @click="cancelCardEdit">
                  取消
                </actionButton>
                <actionButton
                  variant="ink"
                  size="small"
                  compactTouch
                  :loading="cardEdit.saving"
                  :disabled="!cardEdit.content.trim()"
                  @click="saveCardEdit">
                  保存
                </actionButton>
              </div>
            </div>
            <p v-else class="cardContent">{{ eph.content }}</p>
          </article>
        </div>
      </disclosureSection>
    </template>

    <modalDialog v-model="editor.visible" class="workDialog" width="600px" alignCenter>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-edit aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">编辑会话记忆档案（MEMORY.md）</span>
      </template>
      <div class="archiveEditorBody">
        <inlineAlert v-if="editor.error" :title="editor.error" type="error" showIcon />
        <textInput
          v-model="editor.content"
          type="textarea"
          :autosize="{ minRows: 12, maxRows: 18 }"
          :maxlength="40000"
          resize="none"
          aria-label="会话记忆档案 Markdown 内容" />
        <span class="archiveHint">可直接增删列表项或调整 L0 摘要，保存后自动与本地向量记忆库同步。</span>
      </div>
      <template #footer>
        <actionButton variant="secondary" size="medium" compactTouch :disabled="editor.saving" @click="editor.visible = false">
          取消
        </actionButton>
        <actionButton
          variant="ink"
          size="medium"
          compactTouch
          :loading="editor.saving"
          :disabled="!editor.content.trim()"
          @click="saveArchive">
          <icon-device-floppy v-if="!editor.saving" :size="16" aria-hidden="true" />
          <span>保存档案</span>
        </actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import axios from "axios";
import { reactive, ref, watch } from "vue";
import {
  IconBook2,
  IconDeviceFloppy,
  IconEdit,
  IconShare3,
  IconSparkles,
  IconStar,
  IconStarFilled,
  IconTrash,
} from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import disclosureSection from "@/components/ui/disclosureSection.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import statusTag from "@/components/ui/statusTag.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import { botRequest, errorMessage, type BotSummary } from "./botState";

type SessionMemoryEntry = {
  id: string;
  tier: string;
  kind: string;
  content: string;
  why?: string | null;
};
type SessionEphemeralEntry = {
  id: string;
  content: string;
  hitCount: number;
  retention: number;
};
type SessionSkillItem = {
  slug: string;
  name: string;
  description: string;
  relativePath: string;
  absolutePath: string;
  content: string;
};
type SessionMemoryPayload = {
  botFile: string;
  content: string;
  revision: string;
  filePath: string;
  l0Abstract: string;
  consolidatedAt: string | null;
  entries: SessionMemoryEntry[];
  ephemeralEntries: SessionEphemeralEntry[];
  skills: SessionSkillItem[];
};

const props = defineProps<{ bot: BotSummary }>();
const headers = { "x-coda-workspace": "1" };

const loading = ref(false);
const consolidating = ref(false);
const actingId = ref("");
const copyingSlug = ref("");
const expandedSkill = ref("");
const errorText = ref("");

const cardEdit = reactive<{
  id: string;
  ephemeral: boolean;
  tier: "S" | "A";
  content: string;
  why: string;
  saving: boolean;
}>({
  id: "",
  ephemeral: false,
  tier: "A",
  content: "",
  why: "",
  saving: false,
});

const view = reactive<SessionMemoryPayload & { loaded: boolean }>({
  loaded: false,
  botFile: "",
  content: "",
  revision: "",
  filePath: "",
  l0Abstract: "",
  consolidatedAt: null,
  entries: [],
  ephemeralEntries: [],
  skills: [],
});

const editor = reactive({
  visible: false,
  content: "",
  revision: "",
  saving: false,
  error: "",
});

function kindLabel(kind: string) {
  const map: Record<string, string> = {
    rule: "规则",
    preference: "偏好",
    fact: "事实",
    procedure: "流程",
  };
  return map[kind] ?? kind;
}

function retentionPercent(retention: number) {
  return Math.round(Math.min(1, Math.max(0, retention / 0.4)) * 100);
}

function formatTime(iso: string) {
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  const mm = String(dt.getMonth() + 1).padStart(2, "0");
  const dd = String(dt.getDate()).padStart(2, "0");
  const hh = String(dt.getHours()).padStart(2, "0");
  const min = String(dt.getMinutes()).padStart(2, "0");
  return `${mm}-${dd} ${hh}:${min}`;
}

function startEditHigh(item: SessionMemoryEntry) {
  if (cardEdit.saving) return;
  cardEdit.id = item.id;
  cardEdit.ephemeral = false;
  cardEdit.tier = item.tier === "S" ? "S" : "A";
  cardEdit.content = item.content;
  cardEdit.why = item.why ?? "";
}

function startEditEphemeral(item: SessionEphemeralEntry) {
  if (cardEdit.saving) return;
  cardEdit.id = item.id;
  cardEdit.ephemeral = true;
  cardEdit.tier = "A";
  cardEdit.content = item.content;
  cardEdit.why = "";
}

function toggleEditingTier() {
  if (cardEdit.saving) return;
  cardEdit.tier = cardEdit.tier === "S" ? "A" : "S";
}

function cancelCardEdit() {
  if (cardEdit.saving) return;
  cardEdit.id = "";
  cardEdit.ephemeral = false;
  cardEdit.content = "";
  cardEdit.why = "";
}

async function saveCardEdit() {
  const id = cardEdit.id;
  const content = cardEdit.content.trim();
  if (!id || !content || cardEdit.saving) return;
  cardEdit.saving = true;
  try {
    const payload: Record<string, unknown> = { action: "edit", id, content };
    if (!cardEdit.ephemeral) {
      payload.tier = cardEdit.tier;
      const why = cardEdit.why.trim();
      if (why) payload.why = why;
    }
    await axios.post("/api/settings/memory/promote", payload, { headers });
    cardEdit.saving = false;
    cancelCardEdit();
    toast.success("记忆已更新");
    await loadMemory();
  } catch (err) {
    cardEdit.saving = false;
    toast.error(errorMessage(err, "保存记忆失败"));
  }
}

async function loadMemory() {
  const file = props.bot.file;
  if (!file || props.bot.members) return;
  loading.value = true;
  errorText.value = "";
  try {
    const res = await botRequest<SessionMemoryPayload>("get", "/api/bot/memory", { file });
    if (props.bot.file !== file) return;
    Object.assign(view, res, { loaded: true });
  } catch (err) {
    if (props.bot.file === file) errorText.value = errorMessage(err, "读取会话记忆失败");
  } finally {
    if (props.bot.file === file) loading.value = false;
  }
}

async function consolidateSession() {
  if (consolidating.value) return;
  consolidating.value = true;
  try {
    await axios.post("/api/settings/memory/consolidate", { botFile: props.bot.file }, { headers });
    toast.success("本会话记忆档案已更新");
    await loadMemory();
  } catch (err) {
    toast.error(errorMessage(err, "整理会话记忆失败"));
  } finally {
    consolidating.value = false;
  }
}

function openEditor() {
  editor.content = view.content;
  editor.revision = view.revision;
  editor.error = "";
  editor.visible = true;
}

async function saveArchive() {
  if (editor.saving || !editor.content.trim()) return;
  editor.saving = true;
  editor.error = "";
  try {
    const { data } = await axios.put<{ code: number; data: SessionMemoryPayload }>(
      "/api/bot/memory",
      { file: props.bot.file, content: editor.content, revision: editor.revision },
      { headers },
    );
    Object.assign(view, data.data, { loaded: true });
    editor.visible = false;
    toast.success("会话记忆档案已保存");
  } catch (err) {
    editor.error = errorMessage(err, "保存记忆档案失败");
  } finally {
    editor.saving = false;
  }
}

async function toggleStar(item: SessionMemoryEntry) {
  if (actingId.value) return;
  actingId.value = item.id;
  const nextTier = item.tier === "S" ? "A" : "S";
  try {
    await axios.post("/api/settings/memory/promote", { action: "promote", id: item.id, tier: nextTier }, { headers });
    await loadMemory();
  } catch (err) {
    toast.error(errorMessage(err, "切换锁定状态失败"));
  } finally {
    actingId.value = "";
  }
}

async function promoteEphemeral(id: string) {
  if (actingId.value) return;
  actingId.value = id;
  try {
    await axios.post("/api/settings/memory/promote", { action: "promote", id, tier: "S" }, { headers });
    toast.success("已提拔为本会话核心高熵记忆");
    await loadMemory();
  } catch (err) {
    toast.error(errorMessage(err, "提拔记忆失败"));
  } finally {
    actingId.value = "";
  }
}

async function deleteItem(id: string) {
  if (actingId.value) return;
  actingId.value = id;
  try {
    await axios.post("/api/settings/memory/promote", { action: "delete", id }, { headers });
    if (cardEdit.id === id) cancelCardEdit();
    await loadMemory();
  } catch (err) {
    toast.error(errorMessage(err, "移除记忆失败"));
  } finally {
    actingId.value = "";
  }
}

async function copySkillGlobal(slug: string) {
  if (copyingSlug.value) return;
  copyingSlug.value = slug;
  try {
    const res = await botRequest<{ copied: number }>("post", "/api/bot/skill/copyGlobal", {
      file: props.bot.file,
      slug,
    });
    if (res.copied > 0) toast.success("已复制到全局共享技能库");
    else toast.info("全局技能库中已存在同名技能");
  } catch (err) {
    toast.error(errorMessage(err, "复制技能失败"));
  } finally {
    copyingSlug.value = "";
  }
}

watch(
  () => [props.bot.file, props.bot.modified] as const,
  ([file], prev) => {
    if (prev && prev[0] !== file) {
      view.loaded = false;
      view.entries = [];
      view.ephemeralEntries = [];
      view.skills = [];
      expandedSkill.value = "";
      cardEdit.saving = false;
      cancelCardEdit();
    }
    void loadMemory();
  },
  { immediate: true },
);
</script>

<style scoped lang="scss">
.botMemoryPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
  min-width: 0;

  .memoryHeaderBar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    min-width: 0;

    .consolidateMeta {
      overflow: hidden;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      font-variant-numeric: tabular-nums;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .headerButtons {
      display: flex;
      flex-shrink: 0;
      align-items: center;
      gap: var(--uiSpace4);
    }
  }

  .abstractCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBrandTint);
    box-shadow: var(--detailCardShadow, var(--uiSurfaceRim));

    .abstractLabel {
      color: var(--uiBrandText);
      font-size: var(--uiFontCaption);
      font-weight: 600;
      line-height: var(--uiLineCaption);
      -webkit-user-select: none;
      user-select: none;
    }

    .abstractText {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-wrap: pretty;
    }
  }

  .cardSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
    min-width: 0;

    .sectionHead {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      -webkit-user-select: none;
      user-select: none;

      .sectionLabel {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        font-weight: 500;
        line-height: var(--uiLineLabel);
      }

      .sectionCount {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-variant-numeric: tabular-nums;
      }
    }
  }

  // 右侧 340px 竖栏自动呈单列小卡片，宽度不足回落至 540px 弹窗时自动舒展为双列小卡片网格。
  .memoryGrid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: var(--uiSpace12);
    min-width: 0;
  }

  .ephemeralGrid {
    padding-top: var(--uiSpace6);
  }

  .memoryCard,
  .skillCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--detailCardBg, var(--uiFillSubtle));
    box-shadow: var(--detailCardShadow, var(--uiSurfaceRim));
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover {
      background: var(--detailCardBgHover, var(--uiFillDefault));
    }
  }

  .memoryCard {
    cursor: pointer;

    &:focus-visible {
      outline: none;
      background: var(--detailCardBgHover, var(--uiFillDefault));
    }

    &.editingCard {
      cursor: default;
      background: var(--detailCardBgHover, var(--uiFillDefault));
    }

    .cardTop {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace6);
      min-width: 0;

      .cardBadges {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;

        .kindText {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          -webkit-user-select: none;
          user-select: none;
        }
      }

      .ephMeta {
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-variant-numeric: tabular-nums;
      }

      .cardActions {
        display: flex;
        flex-shrink: 0;
        align-items: center;
        gap: var(--uiSpace2);
        opacity: 0.72;
        transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

        .starOn {
          color: var(--uiWarningIcon);
        }
      }
    }

    &:hover .cardTop .cardActions,
    &:focus-within .cardTop .cardActions {
      opacity: 1;
    }

    @media (hover: none) and (pointer: coarse) {
      .cardTop .cardActions {
        opacity: 1;
      }
    }

    .retentionTrack {
      height: 3px;
      overflow: hidden;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillStrong);

      .retentionFill {
        display: block;
        height: 100%;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
      }
    }

    .cardContent {
      display: -webkit-box;
      margin: 0;
      overflow: hidden;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      word-break: break-word;
      -webkit-line-clamp: 4;
      -webkit-box-orient: vertical;
    }

    .cardInlineEditor {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);

      :deep(textarea) {
        scrollbar-width: none;

        &::-webkit-scrollbar {
          display: none;
        }
      }

      .cardEditActions {
        display: flex;
        align-items: center;
        justify-content: flex-end;
        gap: var(--uiSpace6);
      }
    }

    .cardWhy {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      word-break: break-word;
    }
  }

  .skillCard {
    .skillTop {
      display: flex;
      align-items: flex-start;
      justify-content: space-between;
      gap: var(--uiSpace8);

      .skillToggle {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: var(--uiSpace4);
        min-width: 0;
        padding: 0;
        border: 0;
        background: transparent;
        color: inherit;
        text-align: left;
        cursor: pointer;

        &:focus-visible {
          outline: none;
          border-radius: var(--uiRadiusSm);
          background: var(--uiBrandTintStrong);
        }

        .skillTitleRow {
          display: flex;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;

          .skillIcon {
            flex-shrink: 0;
            color: var(--uiTextSecondary);
          }

          .skillName {
            overflow: hidden;
            color: var(--uiTextPrimary);
            font-size: var(--uiFontBodySm);
            font-weight: 600;
            line-height: var(--uiLineBodySm);
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .skillDesc {
          display: -webkit-box;
          overflow: hidden;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          -webkit-line-clamp: 2;
          -webkit-box-orient: vertical;
        }
      }
    }

    .skillPreview {
      max-height: 200px;
      margin: 0;
      padding: var(--uiSpace10);
      overflow: auto;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgCanvas);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: 1.55;
      white-space: pre-wrap;
      word-break: break-word;
      scrollbar-width: none;

      &::-webkit-scrollbar {
        display: none;
      }
    }
  }

  .panelEmpty {
    margin: 0;
    padding: var(--uiSpace24) var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    text-align: center;
  }
}

.archiveEditorBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  :deep(textarea) {
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }
  }

  .archiveHint {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
  }
}
</style>

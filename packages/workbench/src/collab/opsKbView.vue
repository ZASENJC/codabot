<template>
  <section class="opsKbView" aria-label="团队运维知识库">
    <header class="moduleHeader">
      <div class="headerStart">
        <slot name="headerLeading" />
        <h2 class="moduleTitle">运维知识库</h2>
        <div class="subTabs" role="tablist" aria-label="知识库视图">
          <button
            type="button"
            role="tab"
            class="subTabBtn"
            :class="{ active: activeTab === 'runbooks' }"
            :aria-selected="activeTab === 'runbooks'"
            @click="activeTab = 'runbooks'">
            <icon-book-2 :size="14" aria-hidden="true" />
            <span>已发布</span>
            <span v-if="runbooks.length > 0" class="pillCount">{{ runbooks.length }}</span>
          </button>
          <button
            type="button"
            role="tab"
            class="subTabBtn"
            :class="{ active: activeTab === 'proposals' }"
            :aria-selected="activeTab === 'proposals'"
            @click="activeTab = 'proposals'">
            <icon-inbox :size="14" aria-hidden="true" />
            <span>审稿箱</span>
            <span v-if="pendingProposalsCount > 0" class="pillCount alert">{{ pendingProposalsCount }}</span>
          </button>
        </div>
      </div>

      <div class="headerEnd">
        <actionButton v-if="canWrite" variant="ink" size="medium" @click="openProposeModal(null)">
          <icon-plus :size="15" aria-hidden="true" />
          <span>新建提案</span>
        </actionButton>
        <slot name="headerTrailing" />
      </div>
    </header>

    <!-- 子视图 1：已发布运维手册 -->
    <template v-if="activeTab === 'runbooks'">
      <form class="kbFilterWrap" @submit.prevent="loadRunbooks">
        <div class="kbFilterBar">
          <div class="searchInputWrap">
            <icon-search :size="14" class="searchIcon" aria-hidden="true" />
            <input
              v-model="searchQ"
              type="search"
              class="filterInput"
              placeholder="搜索故障现象、命令或排查词条…"
              aria-label="搜索运维知识库" />
          </div>
          <button
            type="button"
            class="filterToggleBtn"
            :class="{ active: showAdvancedFilters || activeAdvancedFilterCount > 0 }"
            :aria-expanded="showAdvancedFilters"
            @click="showAdvancedFilters = !showAdvancedFilters">
            <icon-filter :size="14" aria-hidden="true" />
            <span>筛选</span>
            <span v-if="activeAdvancedFilterCount > 0" class="filterCount">{{ activeAdvancedFilterCount }}</span>
          </button>
          <actionButton nativeType="submit" variant="secondary" size="medium">
            <icon-search :size="14" aria-hidden="true" />
            <span>检索</span>
          </actionButton>
          <actionButton
            v-if="searchQ.trim() || activeAdvancedFilterCount > 0"
            variant="ghost"
            size="small"
            @click="clearRunbookFilters">
            重置
          </actionButton>
        </div>

        <div v-if="showAdvancedFilters" class="advancedFilterRow">
          <input
            v-model="filterService"
            type="text"
            class="filterInput"
            placeholder="服务名（如 gateway）"
            aria-label="按服务名筛选" />
          <input
            v-model="filterEnv"
            type="text"
            class="filterInput"
            placeholder="环境（prod / staging）"
            aria-label="按环境筛选" />
          <input
            v-model="filterTag"
            type="text"
            class="filterInput"
            placeholder="标签"
            aria-label="按标签筛选" />
        </div>
      </form>

      <div class="kbSplit">
        <ul class="kbList" aria-label="已发布运维词条列表">
          <li v-if="!runbooks.length" class="kbListEmpty">暂无匹配的已发布运维手册</li>
          <li
            v-for="rb in runbooks"
            :key="rb.id"
            class="kbListItem"
            :class="{ active: selectedRunbook?.id === rb.id }"
            @click="selectRunbook(rb)">
            <div class="rbTitleRow">
              <span class="rbTitle">{{ rb.title }}</span>
              <span v-if="isStale(rb)" class="staleDot" title="超过 30 天未核验">待复核</span>
            </div>
            <div v-if="readServiceName(rb.meta) || rb.meta?.environment || rb.meta?.severity" class="rbMetaRow">
              <span v-if="readServiceName(rb.meta)">{{ readServiceName(rb.meta) }}</span>
              <span v-if="rb.meta?.environment">{{ rb.meta.environment }}</span>
              <span v-if="rb.meta?.severity">{{ rb.meta.severity }}</span>
            </div>
          </li>
        </ul>

        <article v-if="selectedRunbook" class="kbDetailCard">
          <header class="rbDetailHeader">
            <div class="rbHeading">
              <h3>{{ selectedRunbook.title }}</h3>
              <span class="revBadge">v{{ selectedRunbook.revision }}</span>
            </div>
            <div class="rbActions">
              <actionButton v-if="canWrite" variant="secondary" size="small" @click="openProposeModal(selectedRunbook)">
                <icon-edit :size="14" aria-hidden="true" />
                <span>修订提案</span>
              </actionButton>
              <actionButton
                v-if="canWrite"
                variant="ink"
                size="small"
                :loading="verifying"
                @click="markVerified(selectedRunbook)">
                <icon-shield-check :size="14" aria-hidden="true" />
                <span>标记已核验</span>
              </actionButton>
            </div>
          </header>

          <!-- 结构化运维元数据栏 -->
          <div class="metaGrid">
            <div class="metaCell">
              <span class="metaLabel">所属服务</span>
              <span class="metaValue">{{ readServiceName(selectedRunbook.meta) || "未标注" }}</span>
            </div>
            <div class="metaCell">
              <span class="metaLabel">适用环境</span>
              <span class="metaValue">{{ selectedRunbook.meta?.environment || "通用" }}</span>
            </div>
            <div class="metaCell">
              <span class="metaLabel">严重等级</span>
              <span class="metaValue">{{ selectedRunbook.meta?.severity || "标准" }}</span>
            </div>
            <div class="metaCell">
              <span class="metaLabel">维护人</span>
              <span class="metaValue">{{ selectedRunbook.meta?.maintainer || selectedRunbook.updatedBy || "团队" }}</span>
            </div>
            <div class="metaCell">
              <span class="metaLabel">最近核验</span>
              <span class="metaValue">{{ selectedRunbook.meta?.lastVerifiedAt ? formatDate(selectedRunbook.meta.lastVerifiedAt) : "尚未核验" }}</span>
            </div>
            <div class="metaCell">
              <span class="metaLabel">来源溯源</span>
              <span class="metaValue">{{ sourceKindLabel(selectedRunbook.meta?.sourceKind) }}{{ selectedRunbook.meta?.sourceDetail ? ` · ${selectedRunbook.meta.sourceDetail}` : "" }}</span>
            </div>
          </div>

          <div v-if="isStale(selectedRunbook)" class="staleAlert" role="status">
            <icon-alert-triangle :size="15" aria-hidden="true" />
            <span>该运维词条已超过 30 天未核验或尚未核验，请确认命令与拓扑参数仍然有效后点击「标记已核验」。</span>
          </div>

          <div class="proseBody">
            <template v-for="(seg, idx) in renderSegments(selectedRunbook.contentMd)" :key="idx">
              <div v-if="seg.kind === 'html'" class="proseHtml" v-html="seg.html" />
              <mermaidBlock v-else :code="seg.code" />
            </template>
          </div>
        </article>

        <div v-else class="kbEmptyDetail">
          <div class="emptyIconBox" aria-hidden="true">
            <icon-book-2 :size="36" stroke="1.25" />
          </div>
          <h3>运维知识库</h3>
          <p>选择左侧运维词条查看详情，或新建一条运维知识库提案（需经审稿箱审核后发布）。</p>
          <actionButton v-if="canWrite" variant="ink" size="medium" @click="openProposeModal(null)">
            <icon-plus :size="15" aria-hidden="true" />
            <span>新建运维词条提案</span>
          </actionButton>
        </div>
      </div>
    </template>

    <!-- 子视图 2：强制人工审稿箱 -->
    <template v-else>
      <div class="proposalFilterRow">
        <div class="statusSegmented" role="group" aria-label="提案状态筛选">
          <button
            v-for="st in proposalStatuses"
            :key="st.value"
            type="button"
            class="segBtn"
            :class="{ active: proposalStatusFilter === st.value }"
            @click="proposalStatusFilter = st.value">
            <span>{{ st.label }}</span>
          </button>
        </div>
        <actionButton variant="secondary" size="small" @click="loadProposals">
          <icon-refresh :size="14" aria-hidden="true" />
          <span>刷新</span>
        </actionButton>
      </div>

      <div class="kbSplit">
        <ul class="kbList" aria-label="审稿箱提案列表">
          <li v-if="!filteredProposals.length" class="kbListEmpty">暂无符合条件的提案</li>
          <li
            v-for="prop in filteredProposals"
            :key="prop.id"
            class="kbListItem"
            :class="{ active: selectedProposal?.id === prop.id }"
            @click="selectProposal(prop)">
            <div class="rbTitleRow">
              <span class="rbTitle">{{ prop.proposedTitle }}</span>
              <span v-if="prop.secretScanFlags.length" class="secretBadge">
                <icon-shield-lock :size="12" aria-hidden="true" />
                <span>{{ prop.secretScanFlags.length }}</span>
              </span>
            </div>
            <div class="rbMetaRow">
              <span class="sourceBadge">{{ sourceKindLabel(prop.sourceKind) }}</span>
              <span>{{ prop.targetDocId ? "修订" : "新建" }}</span>
              <span class="propStatus" :data-status="prop.status">{{ proposalStatusLabel(prop.status) }}</span>
            </div>
          </li>
        </ul>

        <article v-if="selectedProposal" class="kbDetailCard">
          <header class="rbDetailHeader">
            <div class="rbHeading">
              <h3>{{ selectedProposal.proposedTitle }}</h3>
              <span class="sourceBadge">{{ sourceKindLabel(selectedProposal.sourceKind) }}</span>
              <span class="propStatus" :data-status="selectedProposal.status">{{ proposalStatusLabel(selectedProposal.status) }}</span>
            </div>
            <span class="metaText">提交人：{{ selectedProposal.submittedBy || "Agent" }} · {{ formatTime(selectedProposal.createdAt) }}</span>
          </header>

          <!-- Secret Scanner 脱敏告警横幅 -->
          <div v-if="selectedProposal.secretScanFlags.length" class="secretBanner" role="alert">
            <div class="secretHead">
              <icon-shield-lock :size="17" aria-hidden="true" />
              <strong>Secret Scanner 检测到 {{ selectedProposal.secretScanFlags.length }} 处疑似敏感凭据，严禁未经脱敏直接发布</strong>
            </div>
            <ul class="secretList">
              <li v-for="(flag, idx) in selectedProposal.secretScanFlags" :key="idx">
                <span class="sevTag" :data-severity="flag.severity">{{ flag.severity.toUpperCase() }}</span>
                <span>第 {{ flag.line }} 行</span>
                <strong>{{ flag.rule }}</strong>
                <code>{{ flag.snippet }}</code>
              </li>
            </ul>
          </div>

          <!-- 基线变更告警（修订场景） -->
          <div v-if="revisionBaselineMismatch" class="staleAlert" role="alert">
            <icon-alert-triangle :size="15" aria-hidden="true" />
            <div class="mismatchBox">
              <span>原目标词条已更新至 v{{ targetDoc?.revision }}，高于此提案起草基线 v{{ selectedProposal.baseRevision ?? 0 }}。请核对 Diff 后决定是否覆写合入。</span>
              <label class="checkInline">
                <input v-model="overrideTargetRevision" type="checkbox" />
                <span>我已核对差异，允许覆写新基线 (overrideTargetRevision)</span>
              </label>
            </div>
          </div>

          <!-- 编辑润色态 -->
          <div v-if="editingProposal" class="polishBox">
            <div class="fieldGroup">
              <label class="fieldLabel">润色后标题</label>
              <input v-model="polishForm.title" type="text" class="textInput" />
            </div>
            <div class="polishMetaGrid">
              <input v-model="polishForm.service" type="text" class="textInput" placeholder="所属服务" />
              <input v-model="polishForm.environment" type="text" class="textInput" placeholder="适用环境" />
              <input v-model="polishForm.severity" type="text" class="textInput" placeholder="严重等级" />
              <input v-model="polishForm.maintainer" type="text" class="textInput" placeholder="维护人" />
            </div>
            <div class="fieldGroup">
              <label class="fieldLabel">润色正文 Markdown（请移除密钥后再发布）</label>
              <textarea v-model="polishForm.md" class="textareaInput" rows="11" />
            </div>
          </div>

          <!-- 修订 Diff 视图 或 新建带告警高亮视图 -->
          <div v-else-if="selectedProposal.targetDocId && targetDoc" class="diffSection">
            <div class="diffSectionTitle">与现行词条（v{{ targetDoc.revision }}）逐行对比</div>
            <div class="diffLines">
              <div
                v-for="(line, idx) in proposalDiffLines"
                :key="idx"
                class="diffRow"
                :class="[line.kind, { flagged: flaggedLineSet.has(line.newLine ?? -1) }]">
                <span class="lineNo">{{ line.newLine ?? line.oldLine ?? "" }}</span>
                <span class="linePrefix">{{ line.kind === "del" ? "-" : line.kind === "add" ? "+" : " " }}</span>
                <code>{{ line.text }}</code>
              </div>
            </div>
          </div>

          <div v-else class="diffLines">
            <div
              v-for="(line, idx) in selectedProposalLines"
              :key="idx"
              class="diffRow"
              :class="{ flagged: flaggedLineSet.has(idx + 1) }">
              <span class="lineNo">{{ idx + 1 }}</span>
              <span class="linePrefix">{{ flaggedLineSet.has(idx + 1) ? "!" : " " }}</span>
              <code>{{ line }}</code>
            </div>
          </div>

          <div v-if="selectedProposal.reviewNote" class="reviewNoteBox">
            <strong>审核备注：</strong>{{ selectedProposal.reviewNote }}
          </div>

          <!-- 审核操作栏 -->
          <footer v-if="canReview && selectedProposal.status === 'pending'" class="reviewFooter">
            <input
              v-model="reviewNote"
              type="text"
              class="textInput noteInput"
              placeholder="审核备注或驳回原因…" />
            <div class="reviewBtns">
              <actionButton variant="danger" size="medium" :disabled="reviewBusy" @click="submitReview('reject')">
                <icon-x :size="15" aria-hidden="true" />
                <span>驳回</span>
              </actionButton>
              <actionButton
                v-if="!editingProposal"
                variant="secondary"
                size="medium"
                :disabled="reviewBusy"
                @click="startPolish">
                <icon-edit :size="15" aria-hidden="true" />
                <span>润色后发布</span>
              </actionButton>
              <actionButton
                v-else
                variant="secondary"
                size="medium"
                :disabled="reviewBusy"
                @click="editingProposal = false">
                取消润色
              </actionButton>
              <actionButton variant="ink" size="medium" :loading="reviewBusy" @click="submitReview('approve')">
                <icon-check :size="15" aria-hidden="true" />
                <span>{{ editingProposal ? "保存润色并发布" : "通过并发布" }}</span>
              </actionButton>
            </div>
          </footer>
        </article>

        <div v-else class="kbEmptyDetail">
          <div class="emptyIconBox" aria-hidden="true">
            <icon-inbox :size="36" stroke="1.25" />
          </div>
          <h3>待审草稿箱</h3>
          <p>选择左侧待审提案，核查脱敏扫描结果与差异后进行人工审核发布。</p>
        </div>
      </div>
    </template>

    <!-- 新建 / 修订运维提案弹窗 -->
    <collabModal
      v-model="proposeVisible"
      :title="proposeForm.targetDocId ? '发起运维词条修订提案' : '提交新运维知识库提案'"
      width="660px">
      <form class="proposeForm" @submit.prevent="submitProposal">
        <div class="fieldGroup">
          <label class="fieldLabel">词条标题</label>
          <input v-model="proposeForm.title" type="text" class="textInput" required />
        </div>
        <div class="polishMetaGrid">
          <input v-model="proposeForm.service" type="text" class="textInput" placeholder="所属服务（如 gateway）" />
          <input v-model="proposeForm.environment" type="text" class="textInput" placeholder="适用环境（prod/staging）" />
          <input v-model="proposeForm.severity" type="text" class="textInput" placeholder="严重等级（P1/P2/常规）" />
          <input v-model="proposeForm.maintainer" type="text" class="textInput" placeholder="维护人" />
        </div>
        <div class="fieldGroup">
          <label class="fieldLabel">标签（逗号分隔）</label>
          <input v-model="proposeForm.tagsText" type="text" class="textInput" placeholder="例如：OOM, PostgreSQL, 紧急止血" />
        </div>
        <div class="fieldGroup">
          <label class="fieldLabel">正文 Markdown（提交后将经过 Secret Scanner 脱敏检查并进入审稿箱）</label>
          <textarea v-model="proposeForm.md" class="textareaInput" rows="10" required />
        </div>
        <div class="modalFooterRow">
          <actionButton variant="secondary" size="medium" @click="proposeVisible = false">取消</actionButton>
          <actionButton
            nativeType="submit"
            variant="ink"
            size="medium"
            :loading="proposeBusy"
            :disabled="!proposeForm.title.trim()">
            提交至审稿箱
          </actionButton>
        </div>
      </form>
    </collabModal>
  </section>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from "vue";
import DOMPurify from "dompurify";
import { marked } from "marked";
import {
  IconAlertTriangle,
  IconBook2,
  IconCheck,
  IconEdit,
  IconFilter,
  IconInbox,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconShieldCheck,
  IconShieldLock,
  IconX,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import collabModal from "./collabModal.vue";
import mermaidBlock from "./mermaidBlock.vue";
import { computeLineDiff } from "./diffUtils";
import {
  formatWorkspaceError,
  getDoc,
  kbListProposals,
  kbPropose,
  kbReview,
  kbSearch,
  verifyDoc,
  type KbProposal,
  type KbProposalSourceKind,
  type KbProposalStatus,
  type RunbookMeta,
  type WorkspaceDocument,
  type WorkspaceRole,
  type WorkspaceSpace,
} from "./api";

const props = defineProps<{
  workspaceId: string;
  spaces: WorkspaceSpace[];
  role: WorkspaceRole;
  readOnly: boolean;
  focusDocId?: string;
}>();

const emit = defineEmits<{
  proposalsUpdated: [pendingCount: number];
  docsUpdated: [];
}>();

const { confirmDialog, toast, components: { actionButton } } = useHost();

const activeTab = ref<"runbooks" | "proposals">("runbooks");
const runbooks = ref<WorkspaceDocument[]>([]);
const selectedRunbook = ref<WorkspaceDocument | null>(null);
const searchQ = ref("");
const filterService = ref("");
const filterEnv = ref("");
const filterTag = ref("");
const showAdvancedFilters = ref(false);
const verifying = ref(false);

const activeAdvancedFilterCount = computed(() =>
  [filterService.value, filterEnv.value, filterTag.value].filter(s => s.trim().length > 0).length,
);

function clearRunbookFilters() {
  searchQ.value = "";
  filterService.value = "";
  filterEnv.value = "";
  filterTag.value = "";
  void loadRunbooks();
}

const proposals = ref<KbProposal[]>([]);
const proposalStatusFilter = ref<KbProposalStatus | "all">("pending");
const selectedProposal = ref<KbProposal | null>(null);
const targetDoc = ref<WorkspaceDocument | null>(null);
const editingProposal = ref(false);
const overrideTargetRevision = ref(false);
const reviewNote = ref("");
const reviewBusy = ref(false);

const polishForm = reactive({
  title: "",
  md: "",
  service: "",
  environment: "",
  severity: "",
  maintainer: "",
});

const proposeVisible = ref(false);
const proposeBusy = ref(false);
const proposeForm = reactive({
  targetDocId: "" as string | null,
  baseRevision: null as number | null,
  title: "",
  md: "",
  service: "",
  environment: "",
  severity: "",
  maintainer: "",
  tagsText: "",
});

const proposalStatuses: { value: KbProposalStatus | "all"; label: string }[] = [
  { value: "pending", label: "待审核" },
  { value: "approved", label: "已通过" },
  { value: "rejected", label: "已驳回" },
  { value: "all", label: "全部" },
];

const canWrite = computed(() => !props.readOnly && props.role !== "viewer");
const canReview = computed(() => !props.readOnly && ["owner", "admin", "editor"].includes(props.role));
const pendingProposalsCount = computed(() => proposals.value.filter(p => p.status === "pending").length);

const filteredProposals = computed(() => {
  if (proposalStatusFilter.value === "all") return proposals.value;
  return proposals.value.filter(p => p.status === proposalStatusFilter.value);
});

const revisionBaselineMismatch = computed(() => {
  if (!selectedProposal.value?.targetDocId || !targetDoc.value) return false;
  return targetDoc.value.revision > (selectedProposal.value.baseRevision ?? 0);
});

const flaggedLineSet = computed(() => {
  const set = new Set<number>();
  for (const f of selectedProposal.value?.secretScanFlags ?? []) set.add(f.line);
  return set;
});

const selectedProposalLines = computed(() => {
  return (selectedProposal.value?.proposedMd || "").replaceAll("\r\n", "\n").split("\n");
});

const proposalDiffLines = computed(() => {
  if (!selectedProposal.value || !targetDoc.value) return [];
  return computeLineDiff(targetDoc.value.contentMd || "", selectedProposal.value.proposedMd || "");
});

async function loadRunbooks() {
  if (!props.workspaceId) return;
  try {
    const res = await kbSearch({
      workspaceId: props.workspaceId,
      ...(searchQ.value.trim() ? { q: searchQ.value.trim() } : {}),
      ...(filterService.value.trim() ? { serviceName: filterService.value.trim() } : {}),
      ...(filterEnv.value.trim() ? { environment: filterEnv.value.trim() } : {}),
      ...(filterTag.value.trim() ? { tag: filterTag.value.trim() } : {}),
    });
    runbooks.value = res.runbooks;
    if (props.focusDocId) {
      const matched = res.runbooks.find(r => r.id === props.focusDocId);
      if (matched) {
        selectedRunbook.value = matched;
        activeTab.value = "runbooks";
      }
    } else if (selectedRunbook.value) {
      selectedRunbook.value = res.runbooks.find(r => r.id === selectedRunbook.value!.id) ?? res.runbooks[0] ?? null;
    } else {
      selectedRunbook.value = res.runbooks[0] ?? null;
    }
  } catch (err) {
    toast.error(formatWorkspaceError(err, "加载运维知识库失败"));
  }
}

async function loadProposals() {
  if (!props.workspaceId) return;
  try {
    const res = await kbListProposals({ workspaceId: props.workspaceId });
    proposals.value = res.proposals;
    emit("proposalsUpdated", res.proposals.filter(p => p.status === "pending").length);
    if (selectedProposal.value) {
      const updated = res.proposals.find(p => p.id === selectedProposal.value!.id) ?? null;
      if (updated) await selectProposal(updated);
      else selectedProposal.value = null;
    } else if (filteredProposals.value.length) {
      await selectProposal(filteredProposals.value[0]!);
    }
  } catch (err) {
    toast.error(formatWorkspaceError(err, "加载审稿箱提案失败"));
  }
}

onMounted(() => {
  void loadRunbooks();
  void loadProposals();
});

watch(() => props.workspaceId, () => {
  selectedRunbook.value = null;
  selectedProposal.value = null;
  void loadRunbooks();
  void loadProposals();
});

watch(() => props.focusDocId, id => {
  if (!id) return;
  const matched = runbooks.value.find(r => r.id === id);
  if (matched) {
    selectedRunbook.value = matched;
    activeTab.value = "runbooks";
  }
});

async function selectRunbook(rb: WorkspaceDocument) {
  selectedRunbook.value = rb;
  try {
    const res = await getDoc({ workspaceId: props.workspaceId, docId: rb.id });
    selectedRunbook.value = res.doc;
  } catch {
    // 保留列表摘要副本。
  }
}

async function selectProposal(prop: KbProposal) {
  selectedProposal.value = prop;
  editingProposal.value = false;
  overrideTargetRevision.value = false;
  reviewNote.value = prop.reviewNote || "";
  targetDoc.value = null;
  if (prop.targetDocId) {
    try {
      const res = await getDoc({ workspaceId: props.workspaceId, docId: prop.targetDocId });
      targetDoc.value = res.doc;
    } catch {
      targetDoc.value = null;
    }
  }
}

function isStale(doc: WorkspaceDocument): boolean {
  const verified = doc.meta?.lastVerifiedAt;
  if (!verified) return true;
  return Date.now() - verified > 30 * 86_400_000;
}

async function markVerified(doc: WorkspaceDocument) {
  if (!canWrite.value || verifying.value) return;
  verifying.value = true;
  try {
    const res = await verifyDoc({ workspaceId: props.workspaceId, docId: doc.id });
    selectedRunbook.value = res.doc;
    const idx = runbooks.value.findIndex(r => r.id === res.doc.id);
    if (idx >= 0) runbooks.value.splice(idx, 1, res.doc);
    toast.success("已更新词条核验日期为今日");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "标记核验失败"));
  } finally {
    verifying.value = false;
  }
}

function readServiceName(meta?: RunbookMeta | null): string {
  return (meta as (RunbookMeta & { serviceName?: string }) | null | undefined)?.serviceName || meta?.service || "";
}

function startPolish() {
  if (!selectedProposal.value) return;
  polishForm.title = selectedProposal.value.proposedTitle;
  polishForm.md = selectedProposal.value.proposedMd;
  polishForm.service = readServiceName(selectedProposal.value.meta);
  polishForm.environment = selectedProposal.value.meta?.environment || "";
  polishForm.severity = selectedProposal.value.meta?.severity || "";
  polishForm.maintainer = selectedProposal.value.meta?.maintainer || "";
  editingProposal.value = true;
}

async function submitReview(action: "approve" | "reject") {
  if (!selectedProposal.value || !canReview.value || reviewBusy.value) return;
  const prop = selectedProposal.value;

  if (action === "reject" && !reviewNote.value.trim()) {
    toast.warning("请先填写驳回原因");
    return;
  }

  let confirmHighRiskSecrets = false;
  if (action === "approve") {
    const hasHighSecrets = prop.secretScanFlags.some(f => f.severity === "high");
    if (hasHighSecrets && !editingProposal.value) {
      const ok = await confirmDialog.confirm(
        `Secret Scanner 检测到 ${prop.secretScanFlags.length} 处疑似高危凭据（如 API Key 或私钥）。直接通过将把现有正文合入正式知识库，确定继续吗？建议优先使用「编辑润色后发布」清除敏感片段。`,
        "高危脱敏告警二次确认",
        { confirmButtonText: "确认无敏感信息并发布", cancelButtonText: "返回润色", type: "warning" },
      ).then(() => true, () => false);
      if (!ok) return;
      confirmHighRiskSecrets = true;
    } else if (prop.secretScanFlags.length > 0 && editingProposal.value) {
      confirmHighRiskSecrets = true;
    }
  }

  reviewBusy.value = true;
  try {
    await kbReview({
      workspaceId: props.workspaceId,
      proposalId: prop.id,
      action,
      ...(editingProposal.value
        ? {
            editedTitle: polishForm.title.trim(),
            editedMd: polishForm.md,
            editedMeta: {
              ...prop.meta,
              service: polishForm.service.trim() || undefined,
              serviceName: polishForm.service.trim() || undefined,
              environment: polishForm.environment.trim() || undefined,
              severity: polishForm.severity.trim() || undefined,
              maintainer: polishForm.maintainer.trim() || undefined,
            },
          }
        : {}),
      ...(reviewNote.value.trim() ? { reviewNote: reviewNote.value.trim() } : {}),
      ...(confirmHighRiskSecrets ? { confirmHighRiskSecrets: true } : {}),
      ...(overrideTargetRevision.value ? { overrideTargetRevision: true } : {}),
    });
    toast.success(action === "approve" ? "提案已审核通过并发布到知识库" : "已驳回该提案");
    editingProposal.value = false;
    await Promise.all([loadProposals(), loadRunbooks()]);
    emit("docsUpdated");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "审核操作失败"));
  } finally {
    reviewBusy.value = false;
  }
}

function openProposeModal(baseDoc: WorkspaceDocument | null) {
  proposeForm.targetDocId = baseDoc?.id ?? null;
  proposeForm.baseRevision = baseDoc?.revision ?? null;
  proposeForm.title = baseDoc?.title ?? "";
  proposeForm.md = baseDoc?.contentMd ?? "## 现象\n\n## 影响范围\n\n## 排查命令\n\n## 根因定位\n\n## 止血与修复\n\n## 后续预防\n";
  proposeForm.service = readServiceName(baseDoc?.meta);
  proposeForm.environment = baseDoc?.meta?.environment ?? "prod";
  proposeForm.severity = baseDoc?.meta?.severity ?? "P2";
  proposeForm.maintainer = baseDoc?.meta?.maintainer ?? "";
  proposeForm.tagsText = (baseDoc?.meta?.tags ?? []).join(", ");
  proposeVisible.value = true;
}

async function submitProposal() {
  if (proposeBusy.value || !proposeForm.title.trim()) return;
  proposeBusy.value = true;
  try {
    const opsSpace = props.spaces.find(s => s.kind === "opsKb") ?? props.spaces[0];
    const tags = proposeForm.tagsText.split(/[,，]/).map(s => s.trim()).filter(Boolean);
    const serviceVal = proposeForm.service.trim() || undefined;
    const { proposal } = await kbPropose({
      workspaceId: props.workspaceId,
      spaceId: opsSpace?.id,
      ...(proposeForm.targetDocId ? { targetDocId: proposeForm.targetDocId, baseRevision: proposeForm.baseRevision } : {}),
      proposedTitle: proposeForm.title.trim(),
      proposedMd: proposeForm.md,
      meta: {
        service: serviceVal,
        serviceName: serviceVal,
        environment: proposeForm.environment.trim() || undefined,
        severity: proposeForm.severity.trim() || undefined,
        maintainer: proposeForm.maintainer.trim() || undefined,
        tags,
        sourceKind: "manual",
      },
      sourceKind: "manual",
      sourceDetail: "Work 协作空间桌面端提交",
    });
    proposeVisible.value = false;
    activeTab.value = "proposals";
    await loadProposals();
    await selectProposal(proposal);
    toast.success("已提交至待审草稿箱，等待审核发布");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "提交提案失败"));
  } finally {
    proposeBusy.value = false;
  }
}

function renderSegments(md: string) {
  const segments: ({ kind: "html"; html: string } | { kind: "mermaid"; code: string })[] = [];
  const re = /```mermaid[ \t]*\r?\n([\s\S]*?)```/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = re.exec(md)) !== null) {
    const chunk = md.slice(lastIndex, match.index);
    if (chunk.trim()) {
      segments.push({ kind: "html", html: DOMPurify.sanitize(marked.parse(chunk, { async: false, gfm: true }) as string) });
    }
    segments.push({ kind: "mermaid", code: match[1]!.trim() });
    lastIndex = match.index + match[0].length;
  }
  const rest = md.slice(lastIndex);
  if (rest.trim() || !segments.length) {
    segments.push({ kind: "html", html: DOMPurify.sanitize(marked.parse(rest || "*暂无正文*", { async: false, gfm: true }) as string) });
  }
  return segments;
}

function sourceKindLabel(kind?: KbProposalSourceKind | string): string {
  if (kind === "codaBot") return "Coda Bot";
  if (kind === "localMcp") return "本机 MCP";
  if (kind === "remoteMcp") return "远端 MCP";
  return "手动提交";
}

function proposalStatusLabel(status: KbProposalStatus | string): string {
  if (status === "pending") return "待审核";
  if (status === "approved") return "已发布";
  return "已驳回";
}

function formatDate(ts: number): string {
  const d = new Date(ts);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function formatTime(ts: number): string {
  return new Date(ts).toLocaleString("zh-CN", { hour12: false });
}
</script>

<style scoped lang="scss">
.opsKbView {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  height: 100%;
  min-width: 0;
  min-height: 0;
}

.moduleHeader {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  min-height: 36px;
  padding-bottom: var(--uiSpace4);
  flex-shrink: 0;
}

.headerStart {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace12);
  min-width: 0;
}

.headerEnd {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  flex-shrink: 0;
}

.moduleTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-family: var(--uiFontDisplayFamily);
  font-size: var(--uiFontHeading);
  font-weight: 600;
  line-height: var(--uiLineHeading);
  letter-spacing: -0.018em;
}

.subTabs,
.statusSegmented {
  display: inline-flex;
  gap: var(--uiSpace2);
  padding: var(--uiSpace2);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
}

.subTabBtn,
.segBtn {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 28px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) {
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    font-weight: 600;
    box-shadow: none;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}

.pillCount {
  min-width: 18px;
  height: 18px;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  line-height: 18px;
  text-align: center;

  &.alert {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
  }
}

.kbFilterWrap {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  flex-shrink: 0;
}

.kbFilterBar,
.proposalFilterRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  flex-shrink: 0;
}

.searchInputWrap {
  position: relative;
  flex: 1 1 240px;
  max-width: 420px;
  min-width: 180px;

  .searchIcon {
    position: absolute;
    top: 50%;
    left: var(--uiSpace10);
    transform: translateY(-50%);
    color: var(--uiTextTertiary);
    pointer-events: none;
  }

  .filterInput {
    padding-left: 30px;
  }
}

.filterToggleBtn {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &.active {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .filterCount {
    min-width: 16px;
    height: 16px;
    padding: 0 var(--uiSpace4);
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    color: var(--uiBrandText);
    font-size: var(--uiFontCaption);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    line-height: 16px;
    text-align: center;
  }
}

.advancedFilterRow {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--uiSpace8);
  max-width: 680px;
}

.filterInput,
.textInput {
  box-sizing: border-box;
  width: 100%;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font: inherit;
  font-size: var(--uiFontBodySm);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationFast) var(--uiEaseStandard);

  &::placeholder {
    color: var(--uiTextTertiary);
  }

  &:hover:not(:focus) {
    background: var(--uiFillStrong);
  }

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: none;
  }
}

.kbSplit {
  display: grid;
  grid-template-columns: 268px minmax(0, 1fr);
  gap: var(--uiSpace12);
  flex: 1 1 auto;
  min-width: 0;
  min-height: 0;
}

.kbList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding: var(--uiSpace8);
  list-style: none;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgSurface);
  box-shadow: none;
  overflow-y: auto;
}

.kbListEmpty {
  padding: var(--uiSpace24) var(--uiSpace12);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  text-align: center;
}

.kbListItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  padding: var(--uiSpace10) var(--uiSpace10);
  border-radius: var(--uiRadiusMd);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(.active) { background: var(--uiFillSubtle); }
  &.active { background: var(--uiFillDefault); }
}

.rbTitleRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace6);
}

.rbTitle {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.staleDot {
  flex-shrink: 0;
  padding: 1px var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontCaption);
}

.secretBadge {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
}

.rbMetaRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace6);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.sourceBadge,
.propStatus,
.revBadge {
  padding: 1px var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

.revBadge {
  font-family: var(--uiFontMono);
}

.propStatus {
  &[data-status="pending"] { background: var(--uiWarningTint); color: var(--uiWarningText); }
  &[data-status="approved"] { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
  &[data-status="rejected"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
}

.kbDetailCard,
.kbEmptyDetail {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
  padding: var(--uiSpace24);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: none;
  overflow-y: auto;
}

.kbEmptyDetail {
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace12);
  background: var(--uiBgSurface);
  box-shadow: none;
  color: var(--uiTextSecondary);
  text-align: center;

  .emptyIconBox {
    display: grid;
    place-items: center;
    width: 60px;
    height: 60px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
  }

  h3 {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
  }

  p {
    max-width: 420px;
    margin: 0;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    text-wrap: pretty;
  }
}

.rbDetailHeader {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
}

.rbHeading {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;

  h3 {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    letter-spacing: -0.012em;
  }
}

.rbActions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace8);
}

.metaGrid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(140px, 1fr));
  gap: var(--uiSpace10);
  padding: var(--uiSpace12) var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
}

.metaCell {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  .metaLabel {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  .metaValue {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }
}

.staleAlert {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  svg {
    flex-shrink: 0;
    margin-top: 1px;
    color: var(--uiWarningIcon);
  }
}

.mismatchBox {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.checkInline {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  font-weight: 600;
  cursor: pointer;

  input { accent-color: var(--uiAccent); }
}

.secretBanner {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12) var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
  font-size: var(--uiFontLabel);

  .secretHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    svg {
      flex-shrink: 0;
      color: var(--uiDangerIcon);
    }
  }

  .secretList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin: 0;
    padding-left: var(--uiSpace20);

    li {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);
    }
  }

  .sevTag {
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    color: var(--uiDangerText);
    font-size: var(--uiFontCaption);
    font-weight: 600;
  }
}

.diffSection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.diffSectionTitle {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 600;
}

.diffLines {
  max-height: 360px;
  overflow: auto;
  padding: var(--uiSpace6) 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontMonoSize);
  font-variant-numeric: tabular-nums slashed-zero;
  line-height: var(--uiLineMono);
}

.diffRow {
  display: grid;
  grid-template-columns: 36px 16px 1fr;
  padding: 1px var(--uiSpace10);

  &.add {
    background: var(--uiDiffAddTint);
    color: var(--uiDiffAddText);
  }

  &.del {
    background: var(--uiDiffDelTint);
    color: var(--uiDiffDelText);
  }

  &.flagged {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-weight: 600;
  }
}

.lineNo {
  color: var(--uiTextTertiary);
  user-select: none;
}

.polishBox,
.proposeForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.polishMetaGrid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--uiSpace8);
}

.fieldGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.fieldLabel {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
}

.textareaInput {
  box-sizing: border-box;
  width: 100%;
  padding: var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: 1.6;
  resize: vertical;

  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: none;
  }
}

.proseBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  max-width: 780px;
}

.proseHtml {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontProse);
  line-height: var(--uiLineProse);
  text-wrap: pretty;

  :deep(h1), :deep(h2), :deep(h3) { margin: 1.1em 0 0.5em; font-weight: 600; }
  :deep(h1:first-child), :deep(h2:first-child), :deep(p:first-child) { margin-top: 0; }
  :deep(pre) {
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiTerminalBg);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontMonoSize);
    line-height: var(--uiLineMono);
    overflow-x: auto;
  }
}

.reviewNoteBox {
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.reviewFooter {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  margin-top: auto;
  padding-top: var(--uiSpace12);
}

.noteInput {
  width: 100%;
}

.reviewBtns,
.modalFooterRow {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--uiSpace8);
}

.metaText {
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
}

// 页面布局：不分屏时按视口，分屏时按所在分区宽度（容器查询，docs/moduleSplitDesign.md §4.3）；传送到 body 的弹窗仍按视口。
@media (max-width: 900px) {
  :where(:root:not(.moduleSplit)) {
    .kbSplit,
    .advancedFilterRow {
      grid-template-columns: 1fr;
    }
  }

  // 弹窗里也有一份 .polishMetaGrid，保持按视口。
  .polishMetaGrid {
    grid-template-columns: 1fr;
  }
}

@container codaPane (max-width: 900px) {
  .kbSplit,
  .polishMetaGrid,
  .advancedFilterRow {
    grid-template-columns: 1fr;
  }
}
</style>

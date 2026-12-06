<template>
  <section class="ocrWorkflowInspector" :aria-busy="running || loading">
    <header class="workflowHeader">
      <div class="headerTitleRow">
        <div class="titleMeta">
          <h3 class="panelTitle">OCR 审校与三审三校工作流</h3>
          <span v-if="capabilities?.systemOcr.supported" class="engineBadge ok">
            <icon-circle-check :size="12" aria-hidden="true" />
            <span>{{ capabilities.systemOcr.label }} 可用</span>
          </span>
          <span v-else-if="capabilities" class="engineBadge warn">
            <icon-alert-triangle :size="12" aria-hidden="true" />
            <span>系统 OCR 不可用</span>
          </span>
        </div>
        <div class="headerActions">
          <selectBox
            v-if="historyList.length"
            :modelValue="activeWorkflowId"
            size="small"
            class="historySelect"
            placeholder="历史审校记录"
            ariaLabel="切换历史 OCR 审校工作流"
            @update:modelValue="onSelectHistory">
            <selectOption value="" label="新建审校工作流" />
            <selectOption
              v-for="item in historyList"
              :key="item.workflowId"
              :value="item.workflowId"
              :label="`${item.title}（红${item.redCount}/黄${item.yellowCount}）`" />
          </selectBox>
          <actionButton
            variant="secondary"
            size="compact"
            compactTouch
            :disabled="running"
            @click="resetToNew">
            <icon-plus :size="13" aria-hidden="true" />
            <span>新建</span>
          </actionButton>
        </div>
      </div>
    </header>

    <div class="workflowScroll">
      <!-- 底本来源选择 -->
      <section class="cardBlock" aria-label="底本来源">
        <div class="blockHead">
          <span class="blockTitle">底本来源</span>
          <div class="sourceTabs" role="tablist" aria-label="底本来源类型">
            <button
              type="button"
              class="sourceTabBtn"
              role="tab"
              :aria-selected="sourceKind === 'paper'"
              :disabled="running"
              @click="setSourceKind('paper')">
              论文 PDF
            </button>
            <button
              type="button"
              class="sourceTabBtn"
              role="tab"
              :aria-selected="sourceKind === 'markdown'"
              :disabled="running"
              @click="setSourceKind('markdown')">
              已有文稿/笔记
            </button>
            <button
              type="button"
              class="sourceTabBtn"
              role="tab"
              :aria-selected="sourceKind === 'text'"
              :disabled="running"
              @click="setSourceKind('text')">
              粘贴底本
            </button>
          </div>
        </div>

        <div v-if="sourceKind === 'paper'" class="sourceFields">
          <selectBox
            v-model="selectedPaperSlug"
            size="small"
            filterable
            class="fullSelect"
            placeholder="选择工作区内论文"
            ariaLabel="选择目标论文"
            :disabled="running">
            <selectOption
              v-for="p in paperOptions"
              :key="p.slug"
              :value="p.slug"
              :label="p.title" />
          </selectBox>
          <div class="inlineParams">
            <label class="paramItem">
              <span>起始页</span>
              <input v-model.number="startPage" type="number" min="1" max="500" class="numInput" :disabled="running" />
            </label>
            <label class="paramItem">
              <span>结束页</span>
              <input v-model.number="endPage" type="number" min="1" max="500" class="numInput" :disabled="running" />
            </label>
          </div>
        </div>

        <div v-else-if="sourceKind === 'markdown'" class="sourceFields">
          <selectBox
            v-model="selectedMarkdownPath"
            size="small"
            filterable
            class="fullSelect"
            placeholder="选择工作区内文稿或知识卡片"
            ariaLabel="选择已有文稿或知识卡片"
            :disabled="running">
            <selectOption
              v-for="m in markdownOptions"
              :key="m.path"
              :value="m.path"
              :label="`${m.title || m.slug} (${m.path})`" />
          </selectBox>
        </div>

        <div v-else class="sourceFields">
          <textarea
            v-model="customBaseText"
            class="baseTextInput"
            rows="4"
            placeholder="直接粘贴待审校的中文初稿或 OCR 底本…"
            aria-label="粘贴审校底本正文"
            :disabled="running" />
        </div>
      </section>

      <!-- 三步可自由编排工作流 -->
      <section class="cardBlock" aria-label="可编排工作流步骤">
        <div class="blockHead">
          <span class="blockTitle">自由编排流水线（可勾选任意阶段组合）</span>
        </div>

        <!-- Step 1: 系统级快速 OCR -->
        <div class="stepCard" :class="{ enabled: runSystemOcr }">
          <label class="stepCheckRow">
            <input
              v-model="runSystemOcr"
              type="checkbox"
              :disabled="running || sourceKind !== 'paper'" />
            <span class="stepIndex">1</span>
            <span class="stepLabel">系统级快速识别（macOS 实况文本）</span>
            <span class="stepTag">{{ sourceKind === "paper" ? "离线极速" : "纯文本自动跳过" }}</span>
          </label>
          <transition name="sciPanelDown">
            <div v-if="runSystemOcr && sourceKind === 'paper'" class="stepBody">
              <div class="stepRow">
                <span class="fieldLabel">识别语言</span>
                <selectBox
                  v-model="language"
                  size="small"
                  class="compactSelect"
                  ariaLabel="系统 OCR 识别语言"
                  :disabled="running">
                  <selectOption value="auto" label="自动检测（中英混排）" />
                  <selectOption value="zh-Hans" label="简体中文" />
                  <selectOption value="zh-Hant" label="繁體中文" />
                  <selectOption value="en-US" label="English" />
                  <selectOption value="ja-JP" label="日本語" />
                  <selectOption value="ko-KR" label="한국어" />
                </selectBox>
              </div>
              <label class="subCheck">
                <input v-model="writePaperFulltext" type="checkbox" :disabled="running" />
                <span>同时将识别底本写入该论文 fulltext.md 并更新索引</span>
              </label>
            </div>
          </transition>
        </div>

        <!-- Step 2: 多模态模型中文标黄标红（基础流程） -->
        <div class="stepCard" :class="{ enabled: runMultimodalProofread }">
          <label class="stepCheckRow">
            <input v-model="runMultimodalProofread" type="checkbox" :disabled="running" />
            <span class="stepIndex">2</span>
            <span class="stepLabel">多模态中文标红标黄审校</span>
            <span class="stepTag base">基础流程</span>
          </label>
          <transition name="sciPanelDown">
            <div v-if="runMultimodalProofread" class="stepBody">
              <div class="stepRow">
                <span class="fieldLabel">多模态模型</span>
                <selectBox
                  v-model="visionModelId"
                  size="small"
                  filterable
                  clearable
                  class="compactSelect"
                  placeholder="未配置（将弹出提醒）"
                  ariaLabel="选择多模态审校模型"
                  :disabled="running">
                  <selectOption value="" label="未配置（测试提醒 / 仅保留底本）" />
                  <selectOption
                    v-for="m in availableModels"
                    :key="m.id"
                    :value="m.id"
                    :label="m.supportsVision ? `${m.label}（视觉）` : m.label" />
                </selectBox>
              </div>
              <transition name="sciPanelDown">
                <div v-if="!visionModelId" class="warnBox" role="status">
                  <icon-alert-triangle :size="14" aria-hidden="true" />
                  <span>尚未配置多模态模型：运行后将保留系统快速识别底本并提示提醒，不会阻断流程。选择视觉模型后即可对错别字标红、遣词造句不合理处标黄。</span>
                </div>
              </transition>
            </div>
          </transition>
        </div>

        <!-- Step 3: 三大模型三审三校一致表决（可选） -->
        <div class="stepCard" :class="{ enabled: runThreePassReview }">
          <label class="stepCheckRow">
            <input v-model="runThreePassReview" type="checkbox" :disabled="running" />
            <span class="stepIndex">3</span>
            <span class="stepLabel">三大模型三审三校一致表决</span>
            <span class="stepTag opt">可选高阶</span>
          </label>
          <transition name="sciPanelDown">
            <div v-if="runThreePassReview" class="stepBody">
              <div class="stepRow">
                <span class="fieldLabel">一致规则</span>
                <selectBox
                  v-model="consensusRule"
                  size="small"
                  class="compactSelect"
                  ariaLabel="三审三校一致规则"
                  :disabled="running">
                  <selectOption value="majority" label="多数一致 (≥2/3 票自动合入)" />
                  <selectOption value="unanimous" label="全票一致 (3/3 票自动合入)" />
                </selectBox>
              </div>
              <div class="seatList">
                <div v-for="(seat, idx) in threePassSeats" :key="seat.seatId" class="seatConfigRow">
                  <span class="seatName">{{ seat.role }}</span>
                  <selectBox
                    :modelValue="seat.modelId"
                    size="small"
                    filterable
                    class="seatModelSelect"
                    placeholder="选择大模型"
                    :ariaLabel="`选择${seat.role}模型`"
                    :disabled="running"
                    @update:modelValue="(val: unknown) => updateSeatModel(idx, val)">
                    <selectOption
                      v-for="m in availableModels"
                      :key="m.id"
                      :value="m.id"
                      :label="m.label" />
                  </selectBox>
                </div>
              </div>
            </div>
          </transition>
        </div>

        <!-- 操作按钮栏 -->
        <div class="runActionBar">
          <actionButton
            v-if="!running"
            variant="brand"
            size="medium"
            compactTouch
            :disabled="!canRun"
            @click="startWorkflow">
            <icon-player-play :size="14" aria-hidden="true" />
            <span>{{ workflow ? "按当前编排运行 / 续跑" : "运行 OCR 审校工作流" }}</span>
          </actionButton>
          <actionButton
            v-else
            variant="danger"
            size="medium"
            compactTouch
            @click="cancelWorkflow">
            <icon-player-stop :size="14" aria-hidden="true" />
            <span>停止运行</span>
          </actionButton>
          <span v-if="progressText" class="progressText">{{ progressText }}</span>
        </div>

        <div v-if="runError" class="errorBox" role="alert">
          <icon-alert-circle :size="14" aria-hidden="true" />
          <span>{{ runError }}</span>
        </div>
      </section>

      <!-- 运行提醒（如未配置多模态模型） -->
      <div
        v-for="(warn, idx) in activeWarnings"
        :key="`${warn.code}-${idx}`"
        class="warnBox prominent"
        role="alert">
        <icon-alert-triangle :size="15" aria-hidden="true" />
        <span>{{ warn.message }}</span>
      </div>

      <!-- 审校与三审三校结果展示区 -->
      <section v-if="workflow" class="cardBlock resultBlock" aria-label="审校与表决结果">
        <div class="resultTabs" role="tablist" aria-label="结果视图切换">
          <button
            type="button"
            class="resTabBtn"
            role="tab"
            :aria-selected="resultView === 'highlighted'"
            @click="resultView = 'highlighted'">
            <span>标红标黄底本</span>
            <span v-if="workflow.annotations.length" class="countPill">
              红{{ redCount }} · 黄{{ yellowCount }}
            </span>
          </button>
          <button
            type="button"
            class="resTabBtn"
            role="tab"
            :aria-selected="resultView === 'threePass'"
            @click="resultView = 'threePass'">
            <span>三审三校表决</span>
            <span v-if="workflow.threePass" class="countPill ok">
              一致{{ workflow.threePass.appliedCount }}/{{ workflow.threePass.totalProposals }}
            </span>
          </button>
          <button
            type="button"
            class="resTabBtn"
            role="tab"
            :aria-selected="resultView === 'final'"
            @click="resultView = 'final'">
            <span>定稿与导出</span>
          </button>
        </div>

        <!-- 视图 1：标红标黄底本与批注列表 -->
        <div v-if="resultView === 'highlighted'" class="resultPane">
          <div class="legendBar">
            <span class="legendItem"><span class="swatch red" />标红：错别字 / OCR 误识 / 语病（{{ redCount }}）</span>
            <span class="legendItem"><span class="swatch yellow" />标黄：遣词造句优化建议（{{ yellowCount }}）</span>
            <div v-if="workflow.annotations.length" class="batchBtns">
              <button type="button" class="miniActionBtn" @click="acceptAll(true)">全部采纳标红</button>
              <button type="button" class="miniActionBtn" @click="acceptAll(false)">全部采纳</button>
            </div>
          </div>

          <div class="annotatedCanvas" aria-label="标红标黄高亮正文">
            <template v-for="(seg, idx) in highlightedSegments" :key="idx">
              <mark
                v-if="seg.annotation"
                :class="[
                  seg.annotation.severity === 'red' ? 'ocrMarkRed' : 'ocrMarkYellow',
                  {
                    accepted: seg.annotation.status === 'accepted',
                    rejected: seg.annotation.status === 'rejected',
                    focused: focusedAnnotationId === seg.annotation.id,
                  },
                ]"
                :title="`${seg.annotation.reason} → 建议：${seg.annotation.suggestion}`"
                @click="focusedAnnotationId = seg.annotation.id">
                {{ seg.text }}
              </mark>
              <span v-else>{{ seg.text }}</span>
            </template>
          </div>

          <div v-if="workflow.annotations.length" class="annotationList">
            <article
              v-for="ann in workflow.annotations"
              :key="ann.id"
              class="annCard"
              :class="[ann.severity, ann.status, { focused: focusedAnnotationId === ann.id }]"
              @click="focusedAnnotationId = ann.id">
              <div class="annTop">
                <span class="sevBadge" :data-sev="ann.severity">
                  {{ ann.severity === "red" ? "标红·纠错" : "标黄·润色" }}
                </span>
                <span class="annPage">P{{ ann.page }} · {{ ann.category }}</span>
                <div class="annActions">
                  <button
                    type="button"
                    class="tinyBtn accept"
                    :class="{ active: ann.status === 'accepted' }"
                    @click.stop="setAnnotationStatus(ann.id, ann.status === 'accepted' ? 'pending' : 'accepted')">
                    {{ ann.status === "accepted" ? "已采纳" : "采纳" }}
                  </button>
                  <button
                    type="button"
                    class="tinyBtn reject"
                    :class="{ active: ann.status === 'rejected' }"
                    @click.stop="setAnnotationStatus(ann.id, ann.status === 'rejected' ? 'pending' : 'rejected')">
                    {{ ann.status === "rejected" ? "已忽略" : "忽略" }}
                  </button>
                </div>
              </div>
              <div class="annDiff">
                <span class="quoteOld">{{ ann.quote }}</span>
                <icon-arrow-right :size="12" aria-hidden="true" />
                <span class="quoteNew">{{ ann.suggestion }}</span>
              </div>
              <p class="annReason">{{ ann.reason }}</p>
            </article>
          </div>
          <p v-else class="emptySubHint">
            {{ workflow.proofreadStatus === "completed" ? "多模态审校未发现明显错漏或表达问题。" : "勾选「2. 多模态中文标红标黄审校」并选择视觉模型即可生成内联标红/标黄批注。" }}
          </p>
        </div>

        <!-- 视图 2：三大模型三审三校表决明细 -->
        <div v-else-if="resultView === 'threePass'" class="resultPane">
          <template v-if="workflow.threePass">
            <div class="voteStatsBar">
              <span class="statChip unanimous">全票一致 (3/3): {{ workflow.threePass.unanimousCount }}</span>
              <span class="statChip majority">多数一致 (2/3): {{ workflow.threePass.majorityCount }}</span>
              <span class="statChip contested">分歧保留 (≤1/3): {{ workflow.threePass.contestedCount }}</span>
              <span class="statChip applied">已合入定稿: {{ workflow.threePass.appliedCount }}</span>
            </div>

            <div v-if="workflow.threePass.proposals.length" class="proposalList">
              <article
                v-for="prop in workflow.threePass.proposals"
                :key="prop.id"
                class="proposalCard"
                :data-verdict="prop.verdict">
                <div class="propTop">
                  <span class="verdictTag" :data-verdict="prop.verdict">
                    {{ prop.verdict === "unanimous" ? "3/3 全票一致" : prop.verdict === "majority" ? "2/3 多数一致" : `${prop.approveCount}/3 存在分歧` }}
                  </span>
                  <span class="propBy">提案：{{ prop.proposedByRole }}</span>
                  <button
                    type="button"
                    class="tinyBtn accept"
                    :class="{ active: prop.applied }"
                    @click="toggleProposalApplied(prop.id, !prop.applied)">
                    {{ prop.applied ? "已合入定稿" : "未合入" }}
                  </button>
                </div>
                <div class="annDiff">
                  <span class="quoteOld">{{ prop.quote }}</span>
                  <icon-arrow-right :size="12" aria-hidden="true" />
                  <span class="quoteNew">{{ prop.proposed }}</span>
                </div>
                <p class="annReason">{{ prop.reason }}</p>
                <div class="votesGrid">
                  <div v-for="v in prop.votes" :key="`${prop.id}-${v.seatId}`" class="voteItem" :data-approve="v.approve">
                    <span class="voteMark" aria-hidden="true">
                      <icon-check v-if="v.approve" :size="12" />
                      <icon-x v-else :size="12" />
                    </span>
                    <span class="voteRole">{{ v.role }}</span>
                    <span class="voteReason">{{ v.reason }}</span>
                  </div>
                </div>
              </article>
            </div>
            <p v-else class="emptySubHint">三位大模型审校员均认为当前底本已达出版标准，无新增修订提案。</p>
          </template>
          <div v-else class="emptySubBox">
            <p class="emptySubHint">尚未执行三审三校。可在上方勾选「3. 三大模型三审三校一致表决」并配置 3 个模型，直接基于当前底本发起三审三校表决。</p>
            <actionButton
              variant="secondary"
              size="compact"
              compactTouch
              :disabled="running"
              @click="enableThreePassAndScroll">
              开启三审三校配置
            </actionButton>
          </div>
        </div>

        <!-- 视图 3：一致定稿预览与一键导出 -->
        <div v-else class="resultPane">
          <div class="exportControls">
            <selectBox v-model="exportVersion" size="small" class="compactSelect" ariaLabel="选择导出版本">
              <selectOption value="consensus" label="三审三校一致表决版" :disabled="!workflow.threePass" />
              <selectOption value="proofread" label="标红标黄修订版" />
              <selectOption value="base" label="系统 OCR 初识底本" />
            </selectBox>
            <selectBox v-model="exportTarget" size="small" class="compactSelect" ariaLabel="选择导出位置">
              <selectOption value="manuscript" label="保存为文稿 (manuscript/)" />
              <selectOption value="knowledge" label="沉淀为知识卡 (knowledge/)" />
              <selectOption value="paper" label="回写论文全文 (fulltext.md)" :disabled="!workflow.paperSlug" />
            </selectBox>
            <textInput
              v-if="exportTarget !== 'paper'"
              v-model="exportSlug"
              size="small"
              class="slugInput"
              placeholder="文件名（如 ocr-final）"
              aria-label="导出文件名" />
            <actionButton
              variant="ink"
              size="compact"
              compactTouch
              :loading="exporting"
              @click="exportResult">
              <icon-device-floppy v-if="!exporting" :size="13" aria-hidden="true" />
              <span>导出保存</span>
            </actionButton>
          </div>

          <pre class="finalPreview">{{ previewExportText }}</pre>
        </div>
      </section>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconArrowRight,
  IconCheck,
  IconCircleCheck,
  IconDeviceFloppy,
  IconPlayerPlay,
  IconPlayerStop,
  IconPlus,
  IconX,
} from "@tabler/icons-vue";
import {
  isAbortError,
  scienceApi,
  scienceErrorMessage,
  type OcrCapabilitiesResponse,
  type OcrWorkflowRecord,
  type OcrWorkflowSummary,
  type OcrWorkflowWarning,
  type ProofreadAnnotation,
  type ScienceWorkspaceTree,
  type ThreePassSeatConfig,
} from "../../api";
import { useScienceHost } from "../../host";

const {
  availableModels,
  defaultModelId,
  toast,
  components: { actionButton, selectBox, selectOption, textInput },
} = useScienceHost();

const props = defineProps<{
  directory: string;
  tree: ScienceWorkspaceTree | null;
  initialPaperSlug?: string | null;
  initialMarkdownPath?: string | null;
}>();

const emit = defineEmits<{
  treeRefresh: [];
}>();

const capabilities = ref<OcrCapabilitiesResponse | null>(null);
const historyList = ref<OcrWorkflowSummary[]>([]);
const activeWorkflowId = ref("");
const workflow = ref<OcrWorkflowRecord | null>(null);
const loading = ref(false);
const running = ref(false);
const exporting = ref(false);
const progressText = ref("");
const runError = ref("");
const liveWarnings = ref<OcrWorkflowWarning[]>([]);
const resultView = ref<"highlighted" | "threePass" | "final">("highlighted");
const focusedAnnotationId = ref("");

// 编排参数
const sourceKind = ref<"paper" | "markdown" | "text">("paper");
const selectedPaperSlug = ref("");
const selectedMarkdownPath = ref("");
const customBaseText = ref("");
const startPage = ref(1);
const endPage = ref(3);
const language = ref("auto");
const runSystemOcr = ref(true);
const writePaperFulltext = ref(false);
const runMultimodalProofread = ref(true);
const visionModelId = ref("");
const runThreePassReview = ref(false);
const consensusRule = ref<"majority" | "unanimous">("majority");
const threePassSeats = ref<ThreePassSeatConfig[]>([
  { seatId: "pass1", role: "一审·校勘忠实", modelId: "" },
  { seatId: "pass2", role: "二审·遣词逻辑", modelId: "" },
  { seatId: "pass3", role: "三审·终审统一", modelId: "" },
]);

// 导出参数
const exportVersion = ref<"base" | "proofread" | "consensus">("proofread");
const exportTarget = ref<"manuscript" | "knowledge" | "paper">("manuscript");
const exportSlug = ref("ocr-reviewed");

let runController: AbortController | undefined;

const paperOptions = computed(() => props.tree?.literature ?? []);
const markdownOptions = computed(() => [
  ...(props.tree?.manuscripts ?? []),
  ...(props.tree?.knowledge ?? []),
]);

const activeWarnings = computed<OcrWorkflowWarning[]>(() => {
  const fromRecord = workflow.value?.warnings ?? [];
  return liveWarnings.value.length ? liveWarnings.value : fromRecord;
});

const redCount = computed(() =>
  (workflow.value?.annotations ?? []).filter(a => a.severity === "red").length,
);
const yellowCount = computed(() =>
  (workflow.value?.annotations ?? []).filter(a => a.severity === "yellow").length,
);

const canRun = computed(() => {
  if (!props.directory) return false;
  if (workflow.value && !runSystemOcr.value) return true;
  if (sourceKind.value === "paper") return Boolean(selectedPaperSlug.value);
  if (sourceKind.value === "markdown") return Boolean(selectedMarkdownPath.value);
  return customBaseText.value.trim().length > 0;
});

const highlightedSegments = computed(() => {
  const text = workflow.value?.baseText ?? "";
  const annotations = workflow.value?.annotations ?? [];
  if (!text) return [];
  const spans: Array<{ start: number; end: number; ann: ProofreadAnnotation }> = [];
  for (const ann of annotations) {
    if (!ann.quote) continue;
    const idx = text.indexOf(ann.quote);
    if (idx >= 0) {
      spans.push({ start: idx, end: idx + ann.quote.length, ann });
    }
  }
  spans.sort((a, b) => a.start - b.start || a.end - b.end);
  const segs: Array<{ text: string; annotation?: ProofreadAnnotation }> = [];
  let cursor = 0;
  for (const span of spans) {
    if (span.start < cursor) continue;
    if (span.start > cursor) {
      segs.push({ text: text.slice(cursor, span.start) });
    }
    segs.push({ text: text.slice(span.start, span.end), annotation: span.ann });
    cursor = span.end;
  }
  if (cursor < text.length) {
    segs.push({ text: text.slice(cursor) });
  }
  return segs;
});

const previewExportText = computed(() => {
  if (!workflow.value) return "";
  if (exportVersion.value === "consensus" && workflow.value.threePass?.consensusText) {
    return workflow.value.threePass.consensusText;
  }
  if (exportVersion.value === "proofread" && workflow.value.proofreadText) {
    return workflow.value.proofreadText;
  }
  return workflow.value.baseText;
});

function setSourceKind(kind: "paper" | "markdown" | "text") {
  sourceKind.value = kind;
  if (kind === "paper") {
    runSystemOcr.value = true;
    if (!selectedPaperSlug.value && paperOptions.value.length) {
      selectedPaperSlug.value = paperOptions.value[0]!.slug;
    }
  } else {
    runSystemOcr.value = false;
    if (kind === "markdown" && !selectedMarkdownPath.value && markdownOptions.value.length) {
      selectedMarkdownPath.value = markdownOptions.value[0]!.path;
    }
  }
}

function updateSeatModel(index: number, value: unknown) {
  const seat = threePassSeats.value[index];
  if (!seat) return;
  const id = typeof value === "string" ? value.trim() : "";
  seat.modelId = id;
  const matched = availableModels.value.find(m => m.id === id);
  seat.customProviderId = matched?.customProviderId;
}

function seedDefaultSeatsIfEmpty() {
  const models = availableModels.value;
  if (!models.length) return;
  threePassSeats.value.forEach((seat, idx) => {
    if (!seat.modelId) {
      const pick = models[idx % models.length] ?? models[0]!;
      seat.modelId = pick.id;
      seat.customProviderId = pick.customProviderId;
    }
  });
}

function resetToNew() {
  activeWorkflowId.value = "";
  workflow.value = null;
  liveWarnings.value = [];
  runError.value = "";
  progressText.value = "";
  resultView.value = "highlighted";
}

function enableThreePassAndScroll() {
  runThreePassReview.value = true;
  seedDefaultSeatsIfEmpty();
}

function openFromPaper(slug: string) {
  resetToNew();
  sourceKind.value = "paper";
  selectedPaperSlug.value = slug;
  runSystemOcr.value = true;
}

function openFromMarkdown(path: string) {
  resetToNew();
  sourceKind.value = "markdown";
  selectedMarkdownPath.value = path;
  runSystemOcr.value = false;
}

defineExpose({ openFromPaper, openFromMarkdown });

async function loadCapabilitiesAndHistory() {
  if (!props.directory || props.directory.startsWith("guidePreview://")) return;
  loading.value = true;
  try {
    const [capRes, listRes] = await Promise.all([
      scienceApi.getOcrCapabilities().catch(() => null),
      scienceApi.listOcrWorkflows(props.directory).catch(() => ({ workflows: [] })),
    ]);
    if (capRes) {
      capabilities.value = capRes;
      language.value = capRes.config.language || "auto";
      runMultimodalProofread.value = capRes.config.proofreadEnabled !== false;
      visionModelId.value = capRes.config.visionModelId || "";
      runThreePassReview.value = capRes.config.threePassEnabled === true;
      consensusRule.value = capRes.config.consensusRule === "unanimous" ? "unanimous" : "majority";
      if (capRes.config.threePassSeats?.length === 3) {
        threePassSeats.value = capRes.config.threePassSeats.map(s => ({ ...s }));
      }
      if (!capRes.systemOcr.supported && sourceKind.value === "paper") {
        runSystemOcr.value = false;
      }
    }
    historyList.value = listRes.workflows ?? [];
    seedDefaultSeatsIfEmpty();
  } finally {
    loading.value = false;
  }
}

async function onSelectHistory(value: unknown) {
  const id = typeof value === "string" ? value.trim() : "";
  if (!id) {
    resetToNew();
    return;
  }
  activeWorkflowId.value = id;
  loading.value = true;
  runError.value = "";
  try {
    const { workflow: rec } = await scienceApi.getOcrWorkflow(props.directory, id);
    workflow.value = rec;
    liveWarnings.value = rec.warnings ?? [];
    if (rec.threePass) {
      exportVersion.value = "consensus";
    } else if (rec.annotations.length) {
      exportVersion.value = "proofread";
    } else {
      exportVersion.value = "base";
    }
  } catch (err) {
    if (!isAbortError(err)) {
      runError.value = scienceErrorMessage(err, "加载工作流记录失败");
    }
  } finally {
    loading.value = false;
  }
}

async function startWorkflow() {
  if (running.value || !canRun.value) return;
  runController?.abort();
  runController = new AbortController();
  running.value = true;
  runError.value = "";
  liveWarnings.value = [];
  progressText.value = "正在启动可编排 OCR 审校工作流…";

  if (runThreePassReview.value) {
    seedDefaultSeatsIfEmpty();
  }
  const matchedVision = availableModels.value.find(m => m.id === visionModelId.value);
  const currentId = workflow.value?.workflowId || undefined;

  try {
    const stream = scienceApi.runOcrWorkflow(
      {
        directory: props.directory,
        workflowId: currentId,
        sourceKind: sourceKind.value,
        paperSlug: sourceKind.value === "paper" ? selectedPaperSlug.value : undefined,
        relativePath: sourceKind.value === "markdown" ? selectedMarkdownPath.value : undefined,
        baseText: sourceKind.value === "text" ? customBaseText.value : undefined,
        startPage: sourceKind.value === "paper" ? startPage.value : undefined,
        endPage: sourceKind.value === "paper" ? endPage.value : undefined,
        language: language.value,
        runSystemOcr: sourceKind.value === "paper" ? runSystemOcr.value : false,
        writePaperFulltext: writePaperFulltext.value,
        runMultimodalProofread: runMultimodalProofread.value,
        visionModelId: visionModelId.value || "",
        visionCustomProviderId: matchedVision?.customProviderId,
        runThreePassReview: runThreePassReview.value,
        threePassSeats: runThreePassReview.value ? threePassSeats.value : undefined,
        consensusRule: consensusRule.value,
        useProofreadBase: true,
      },
      runController.signal,
    );

    for await (const ev of stream) {
      if (ev.type === "stage") {
        progressText.value = ev.message;
      } else if (ev.type === "systemOcrDone") {
        progressText.value = `系统 OCR 完成：共 ${ev.pageCount} 页，${ev.charCount} 字`;
      } else if (ev.type === "proofreadProgress") {
        progressText.value = `多模态标红标黄审校：${ev.completed}/${ev.total}（已发现 ${ev.foundSoFar} 处）`;
      } else if (ev.type === "threePassPhase") {
        progressText.value = ev.message;
      } else if (ev.type === "warning") {
        liveWarnings.value = [
          ...liveWarnings.value,
          { stage: ev.stage, code: ev.code, message: ev.message },
        ];
        toast.warning(ev.message);
      } else if (ev.type === "done") {
        workflow.value = ev.workflow;
        activeWorkflowId.value = ev.workflow.workflowId;
        progressText.value = "工作流执行完成";
        if (ev.workflow.threePass) {
          resultView.value = "threePass";
          exportVersion.value = "consensus";
        } else {
          resultView.value = "highlighted";
          exportVersion.value = ev.workflow.annotations.length ? "proofread" : "base";
        }
        if (writePaperFulltext.value) emit("treeRefresh");
      } else if (ev.type === "error") {
        runError.value = ev.message || "OCR 审校工作流执行失败";
      }
    }

    const listRes = await scienceApi.listOcrWorkflows(props.directory).catch(() => ({ workflows: [] }));
    historyList.value = listRes.workflows ?? [];
  } catch (err) {
    if (!isAbortError(err)) {
      runError.value = scienceErrorMessage(err, "OCR 审校工作流中断");
    }
  } finally {
    running.value = false;
  }
}

async function cancelWorkflow() {
  runController?.abort();
  if (workflow.value?.workflowId) {
    await scienceApi.cancelOcrWorkflow(props.directory, workflow.value.workflowId).catch(() => {});
  }
  running.value = false;
  progressText.value = "已取消运行";
}

async function setAnnotationStatus(annotationId: string, status: "pending" | "accepted" | "rejected") {
  if (!workflow.value) return;
  try {
    const res = await scienceApi.applyOcrWorkflow({
      directory: props.directory,
      workflowId: workflow.value.workflowId,
      action: "setAnnotationStatus",
      annotationId,
      status,
    });
    workflow.value = res.workflow;
  } catch (err) {
    toast.error(scienceErrorMessage(err, "更新批注状态失败"));
  }
}

async function acceptAll(redOnly: boolean) {
  if (!workflow.value) return;
  try {
    const res = await scienceApi.applyOcrWorkflow({
      directory: props.directory,
      workflowId: workflow.value.workflowId,
      action: "acceptAllProofread",
      redOnly,
    });
    workflow.value = res.workflow;
    toast.success(redOnly ? "已全部采纳标红纠错" : "已采纳全部审校建议");
  } catch (err) {
    toast.error(scienceErrorMessage(err, "批量采纳失败"));
  }
}

async function toggleProposalApplied(proposalId: string, applied: boolean) {
  if (!workflow.value) return;
  try {
    const res = await scienceApi.applyOcrWorkflow({
      directory: props.directory,
      workflowId: workflow.value.workflowId,
      action: "setProposalApplied",
      proposalId,
      applied,
    });
    workflow.value = res.workflow;
  } catch (err) {
    toast.error(scienceErrorMessage(err, "更新三审合入状态失败"));
  }
}

async function exportResult() {
  if (!workflow.value || exporting.value) return;
  exporting.value = true;
  try {
    const res = await scienceApi.applyOcrWorkflow({
      directory: props.directory,
      workflowId: workflow.value.workflowId,
      action: "export",
      version: exportVersion.value,
      target: exportTarget.value,
      slug: exportSlug.value.trim() || "ocr-reviewed",
    });
    workflow.value = res.workflow;
    emit("treeRefresh");
    toast.success(`已导出至 ${res.exportedPath || exportTarget.value}`);
  } catch (err) {
    toast.error(scienceErrorMessage(err, "导出审校版本失败"));
  } finally {
    exporting.value = false;
  }
}

watch(
  () => props.initialPaperSlug,
  slug => {
    if (slug && !selectedPaperSlug.value) selectedPaperSlug.value = slug;
  },
  { immediate: true },
);

watch(
  () => props.initialMarkdownPath,
  path => {
    if (path && !selectedMarkdownPath.value) selectedMarkdownPath.value = path;
  },
  { immediate: true },
);

watch(
  () => [props.directory, defaultModelId.value] as const,
  () => {
    void loadCapabilitiesAndHistory();
  },
  { immediate: true },
);

onMounted(() => {
  window.addEventListener("coda:ocr-config-updated", loadCapabilitiesAndHistory);
});

onBeforeUnmount(() => {
  runController?.abort();
  window.removeEventListener("coda:ocr-config-updated", loadCapabilitiesAndHistory);
});
</script>

<style scoped lang="scss">
.ocrWorkflowInspector {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: transparent;
  color: var(--uiTextPrimary);

  input[type="checkbox"] {
    accent-color: var(--uiAccent);
  }

  .workflowHeader {
    flex-shrink: 0;
    padding: var(--uiSpace8) var(--uiSpace16) var(--uiSpace8);
    background: transparent;

    .headerTitleRow {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      flex-wrap: wrap;

      .titleMeta {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        flex-wrap: wrap;

        .panelTitle {
          margin: 0;
          font-size: var(--uiFontTitleSm);
          line-height: var(--uiLineTitleSm);
          font-weight: 600;
          letter-spacing: -0.006em;
        }

        .engineBadge {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          padding: var(--uiSpace2) var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 500;

          &.ok {
            color: var(--uiSuccessText);
            background: var(--uiSuccessTint);
          }

          &.warn {
            color: var(--uiWarningText);
            background: var(--uiWarningTint);
          }
        }
      }

      .headerActions {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);

        .historySelect {
          width: 170px;
        }
      }
    }
  }

  .workflowScroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace16) var(--uiSpace12);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .cardBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

    .blockHead {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      flex-wrap: wrap;

      .blockTitle {
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 600;
        color: var(--uiTextSecondary);
      }

      .sourceTabs {
        display: inline-flex;
        gap: var(--uiSpace2);
        padding: var(--uiSpace2);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);

        .sourceTabBtn {
          border: 0;
          background: transparent;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 500;
          height: 24px;
          padding: 0 var(--uiSpace10);
          border-radius: var(--uiRadiusFull);
          cursor: pointer;
          white-space: nowrap;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover:not(:disabled) { color: var(--uiTextPrimary); }
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
          &[aria-selected="true"] {
            background: var(--uiBgElevated);
            box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
            color: var(--uiTextPrimary);
          }
        }
      }
    }
  }

  .sourceFields {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .fullSelect {
      width: 100%;
    }

    .inlineParams {
      display: flex;
      gap: var(--uiSpace12);

      .paramItem {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        color: var(--uiTextSecondary);

        .numInput {
          width: 68px;
          height: 28px;
          padding: 0 var(--uiSpace10);
          border: 0;
          border-radius: var(--uiRadiusControl);
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          font-variant-numeric: tabular-nums;
          caret-color: var(--uiBrand);
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            box-shadow var(--uiDurationBase) var(--uiEaseStandard);

          &:hover:not(:disabled) { background: var(--uiFillStrong); }
          &:focus {
            outline: none;
            background: var(--uiBgElevated);
            box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
          }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
        }
      }
    }

    .baseTextInput {
      width: 100%;
      box-sizing: border-box;
      resize: vertical;
      padding: var(--uiSpace8) var(--uiSpace12);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-family: inherit;
      caret-color: var(--uiBrand);
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        box-shadow var(--uiDurationBase) var(--uiEaseStandard);

      &::placeholder { color: var(--uiTextTertiary); }
      &:hover:not(:disabled) { background: var(--uiFillStrong); }
      &:focus {
        outline: none;
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }

  .stepCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &.enabled {
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    }

    .stepCheckRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 500;
      cursor: pointer;

      .stepIndex {
        width: 18px;
        height: 18px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        display: inline-flex;
        align-items: center;
        justify-content: center;
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 600;
        font-variant-numeric: tabular-nums;
      }

      .stepLabel {
        flex: 1;
        min-width: 0;
      }

      .stepTag {
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        padding: var(--uiSpace2) var(--uiSpace8);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        white-space: nowrap;

        &.base {
          color: var(--uiWarningText);
          background: var(--uiWarningTint);
        }

        &.opt {
          color: var(--uiInfoText);
          background: var(--uiInfoTint);
        }
      }
    }

    .stepBody {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      padding-left: var(--uiSpace24);

      .stepRow {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);

        .fieldLabel {
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          color: var(--uiTextSecondary);
          white-space: nowrap;
        }

        .compactSelect {
          flex: 1;
          max-width: 240px;
        }
      }

      .subCheck {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        color: var(--uiTextSecondary);
        cursor: pointer;
      }

      .seatList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);

        .seatConfigRow {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace8);

          .seatName {
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
            color: var(--uiTextSecondary);
            white-space: nowrap;
          }

          .seatModelSelect {
            flex: 1;
            max-width: 230px;
          }
        }
      }
    }
  }

  .warnBox {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    padding: var(--uiSpace10) var(--uiSpace12);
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

    &.prominent {
      font-weight: 500;
    }
  }

  .errorBox {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    svg {
      flex-shrink: 0;
      color: var(--uiDangerIcon);
    }
  }

  .runActionBar {
    display: flex;
    align-items: center;
    gap: var(--uiSpace10);
    flex-wrap: wrap;
    padding-top: var(--uiSpace4);

    .progressText {
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      color: var(--uiTextSecondary);
      font-variant-numeric: tabular-nums;
    }
  }

  .resultTabs {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);

    .resTabBtn {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      height: 28px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 500;
      cursor: pointer;
      white-space: nowrap;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
      &[aria-selected="true"] {
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
        color: var(--uiTextPrimary);
      }

      .countPill {
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-variant-numeric: tabular-nums;
        padding: 0 var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        background: var(--uiWarningTint);
        color: var(--uiWarningText);

        &.ok {
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
        }
      }
    }
  }

  .resultPane {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);

    .legendBar {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      flex-wrap: wrap;
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      color: var(--uiTextSecondary);
      font-variant-numeric: tabular-nums;

      .legendItem {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);

        .swatch {
          width: 8px;
          height: 8px;
          border-radius: var(--uiRadiusFull);

          &.red { background: var(--uiDangerIcon); }
          &.yellow { background: var(--uiWarningIcon); }
        }
      }

      .batchBtns {
        display: inline-flex;
        gap: var(--uiSpace6);

        .miniActionBtn {
          height: 24px;
          padding: 0 var(--uiSpace10);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 500;
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover { background: var(--uiFillStrong); }
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
        }
      }
    }

    .annotatedCanvas {
      padding: var(--uiSpace16);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgNode);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      font-size: var(--uiFontProse);
      line-height: var(--uiLineProse);
      text-wrap: pretty;
      text-autospace: normal;
      white-space: pre-wrap;
      word-break: break-word;
      max-height: 280px;
      overflow-y: auto;

      .ocrMarkRed {
        background: var(--uiDangerTint);
        border-bottom: 1.5px solid var(--uiDangerIcon);
        color: var(--uiDangerText);
        padding: 0 var(--uiSpace2);
        border-radius: 3px;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &.focused {
          background: var(--uiDangerTintHover);
          font-weight: 600;
        }

        &.accepted {
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
          border-bottom-color: var(--uiSuccessIcon);
        }

        &.rejected {
          background: var(--uiFillSubtle);
          color: var(--uiTextTertiary);
          border-bottom-color: transparent;
          text-decoration: line-through;
        }
      }

      .ocrMarkYellow {
        background: var(--uiWarningTint);
        border-bottom: 1.5px solid var(--uiWarningIcon);
        color: var(--uiWarningText);
        padding: 0 var(--uiSpace2);
        border-radius: 3px;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &.focused {
          background: color-mix(in oklch, var(--uiWarningIcon) 28%, var(--uiWarningTint));
          font-weight: 600;
        }

        &.accepted {
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
          border-bottom-color: var(--uiSuccessIcon);
        }

        &.rejected {
          background: var(--uiFillSubtle);
          color: var(--uiTextTertiary);
          border-bottom-color: transparent;
          text-decoration: line-through;
        }
      }
    }

    .annotationList,
    .proposalList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);
    }

    .annCard,
    .proposalCard {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgNode);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &.focused {
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
      }

      .annTop,
      .propTop {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        flex-wrap: wrap;

        .sevBadge,
        .verdictTag {
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 600;
          padding: var(--uiSpace2) var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          font-variant-numeric: tabular-nums;

          &[data-sev="red"] {
            background: var(--uiDangerTint);
            color: var(--uiDangerText);
          }

          &[data-sev="yellow"] {
            background: var(--uiWarningTint);
            color: var(--uiWarningText);
          }

          &[data-verdict="unanimous"] {
            background: var(--uiSuccessTint);
            color: var(--uiSuccessText);
          }

          &[data-verdict="majority"] {
            background: var(--uiInfoTint);
            color: var(--uiInfoText);
          }

          &[data-verdict="contested"] {
            background: var(--uiWarningTint);
            color: var(--uiWarningText);
          }
        }

        .annPage,
        .propBy {
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          color: var(--uiTextSecondary);
          font-variant-numeric: tabular-nums;
          flex: 1;
        }

        .annActions {
          display: inline-flex;
          gap: var(--uiSpace4);
        }
      }

      .annDiff {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        flex-wrap: wrap;
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);

        .quoteOld {
          padding: var(--uiSpace2) var(--uiSpace6);
          border-radius: var(--uiRadiusSm);
          background: var(--uiDiffDelTint);
          color: var(--uiDiffDelText);
          text-decoration: line-through;
        }

        .quoteNew {
          padding: var(--uiSpace2) var(--uiSpace6);
          border-radius: var(--uiRadiusSm);
          background: var(--uiDiffAddTint);
          color: var(--uiDiffAddText);
          font-weight: 500;
        }
      }

      .annReason {
        margin: 0;
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        color: var(--uiTextSecondary);
      }

      .votesGrid {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);
        padding: var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillSubtle);

        .voteItem {
          display: flex;
          align-items: center;
          gap: var(--uiSpace6);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);

          .voteMark {
            display: inline-flex;
            align-items: center;
            flex-shrink: 0;
          }

          &[data-approve="true"] .voteMark {
            color: var(--uiSuccessIcon);
          }

          &[data-approve="false"] .voteMark {
            color: var(--uiDangerIcon);
          }

          .voteRole {
            font-weight: 500;
            white-space: nowrap;
            color: var(--uiTextPrimary);
          }

          .voteReason {
            color: var(--uiTextSecondary);
          }
        }
      }
    }

    .tinyBtn {
      height: 24px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      font-weight: 500;
      cursor: pointer;
      white-space: nowrap;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }

      &.accept.active {
        background: var(--uiSuccessTint);
        color: var(--uiSuccessText);
        font-weight: 600;
      }

      &.reject.active {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }
    }

    .voteStatsBar {
      display: flex;
      gap: var(--uiSpace6);
      flex-wrap: wrap;

      .statChip {
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 500;
        font-variant-numeric: tabular-nums;
        padding: var(--uiSpace4) var(--uiSpace10);
        border-radius: var(--uiRadiusFull);

        &.unanimous {
          background: var(--uiSuccessTint);
          color: var(--uiSuccessText);
        }

        &.majority {
          background: var(--uiInfoTint);
          color: var(--uiInfoText);
        }

        &.contested {
          background: var(--uiWarningTint);
          color: var(--uiWarningText);
        }

        &.applied {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
        }
      }
    }

    .exportControls {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      flex-wrap: wrap;

      .compactSelect {
        width: 170px;
      }

      .slugInput {
        width: 140px;
      }
    }

    .finalPreview {
      margin: 0;
      padding: var(--uiSpace16);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgNode);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      font-size: var(--uiFontProse);
      line-height: var(--uiLineProse);
      text-wrap: pretty;
      text-autospace: normal;
      white-space: pre-wrap;
      word-break: break-word;
      max-height: 360px;
      overflow-y: auto;
      font-family: inherit;
    }

    .emptySubBox {
      display: flex;
      flex-direction: column;
      align-items: flex-start;
      gap: var(--uiSpace8);
    }

    .emptySubHint {
      margin: 0;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      color: var(--uiTextSecondary);
    }
  }
}
</style>

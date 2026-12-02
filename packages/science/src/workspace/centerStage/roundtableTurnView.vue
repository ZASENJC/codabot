<template>
  <article class="roundtableTurn" :aria-label="`异构圆桌回合 ${turn.roundId}`">
    <!-- 阶段一：并发独立盲答 -->
    <section class="stageSection" aria-label="阶段一：并发独立盲答">
      <header class="stageHeader">
        <span class="stageIndex">阶段 1</span>
        <h4 class="stageTitle">并发独立盲答</h4>
        <span class="stageSub">{{ turn.seats.length }} 个异构席位互不可见独立推演</span>
      </header>

      <div class="seatsGrid">
        <div
          v-for="(seat, idx) in turn.seats"
          :key="seat.seatId"
          class="seatAnswerCard"
          :data-status="seat.status">
          <div class="seatTopArea">
            <div class="seatHeader">
              <button
                type="button"
                class="seatMentionBtn"
                :style="seatBadgeStyleByIndex(idx)"
                :title="`点击向输入框填入 @${seat.roleName} `"
                @click="emit('mentionSeat', seat)">
                <span>@{{ seat.roleName }}</span>
              </button>

              <div class="seatModelMeta">
                <modelIcon :model="seat.modelId" :size="14" />
                <span class="modelName" :title="seat.modelId">{{ seat.modelLabel || displayModelId(seat.modelId) }}</span>
                <span class="thinkingBadge">思考:{{ thinkingLevelLabels[seat.thinkingLevel] }}</span>
              </div>

              <div class="seatRightTools">
                <span class="seatStatePill" :data-status="seat.status">
                  <icon-loader-2 v-if="seat.status === 'thinking' || seat.status === 'streaming'" :size="12" class="spin" aria-hidden="true" />
                  <icon-check v-else-if="seat.status === 'done'" :size="12" aria-hidden="true" />
                  <icon-alert-circle v-else-if="seat.status === 'error'" :size="12" aria-hidden="true" />
                  <span>{{ seatStatusText(seat.status) }}</span>
                </span>
                <button
                  v-if="seat.content && seat.status === 'done'"
                  type="button"
                  class="saveCardMiniBtn"
                  title="沉淀本席回复至知识库"
                  @click="emit('saveCard', {
                    title: `${seat.roleName}观点沉淀`,
                    content: seat.content,
                    entryId: turn.entryId,
                    seats: [{ seatId: seat.seatId, roleName: seat.roleName, modelId: seat.modelId, thinkingLevel: seat.thinkingLevel }],
                  })">
                  <icon-bookmark-plus :size="13" aria-hidden="true" />
                  <span>沉淀</span>
                </button>
              </div>
            </div>

            <div
              v-if="isSeatActive(seat.status)"
              class="seatProgressTrack"
              :data-status="seat.status"
              aria-hidden="true">
              <span
                class="seatProgressFill"
                :style="{ background: `var(--uiNode${roundtableSeatColorIndex(idx)}Mid)` }" />
            </div>
          </div>

          <div v-if="seat.thinking" class="thinkingBlock">
            <button
              type="button"
              class="thinkingToggle"
              :aria-expanded="!(seat.thinkingCollapsed ?? true)"
              @click="seat.thinkingCollapsed = !(seat.thinkingCollapsed ?? true)">
              <component :is="(seat.thinkingCollapsed ?? true) ? IconChevronRight : IconChevronDown" :size="13" aria-hidden="true" />
              <icon-atom :size="13" aria-hidden="true" />
              <span>思考链</span>
              <span v-if="seat.thinkingDuration !== undefined" class="tabularNums">{{ seat.thinkingDuration.toFixed(1) }}s</span>
            </button>
            <div v-if="!(seat.thinkingCollapsed ?? true)" class="thinkingBody">
              <messageMarkdown :content="seat.thinking" :streaming="seat.status === 'thinking'" :directory="directory" />
            </div>
          </div>

          <div v-if="seat.content" class="seatMarkdown">
            <messageMarkdown :content="seat.content" :streaming="seat.status === 'streaming'" :directory="directory" />
          </div>
          <div v-else-if="seat.status === 'pending' || seat.status === 'thinking'" class="thinkingPulse" role="status">
            <span class="pulseCore" aria-hidden="true" />
            <span class="pulseLabel">{{ seat.status === "thinking" ? "独立思考推演中…" : "等待开始推演…" }}</span>
          </div>

          <div v-if="seat.error" class="seatError" role="alert">{{ seat.error }}</div>
        </div>
      </div>
    </section>

    <!-- 阶段二：匿名交叉评议与表决 -->
    <section v-if="turn.enablePeerReview && hasReviewPhase" class="stageSection" aria-label="阶段二：匿名交叉评议与表决">
      <header class="stageHeader">
        <span class="stageIndex">阶段 2</span>
        <h4 class="stageTitle">匿名交叉评议与表决</h4>
        <span class="stageSub">隐去模型名作盲评挑刺与可行性表决</span>
      </header>

      <div class="reviewSummaryCard">
        <div class="voteDistributionBlock" aria-label="匿名表决比例分布">
          <div class="voteDistBar" role="img" :aria-label="voteBarAriaLabel">
            <span
              v-if="voteCounts.approve > 0"
              class="voteSeg approve"
              :style="{ flex: voteCounts.approve }" />
            <span
              v-if="voteCounts.reserve > 0"
              class="voteSeg reserve"
              :style="{ flex: voteCounts.reserve }" />
            <span
              v-if="voteCounts.reject > 0"
              class="voteSeg reject"
              :style="{ flex: voteCounts.reject }" />
          </div>

          <div class="voteLegendRow tabularNums">
            <span class="legendItem">
              <span class="legendDot approve" aria-hidden="true" />
              <span>赞成 {{ voteCounts.approve }}</span>
            </span>
            <span class="legendItem">
              <span class="legendDot reserve" aria-hidden="true" />
              <span>保留 {{ voteCounts.reserve }}</span>
            </span>
            <span class="legendItem">
              <span class="legendDot reject" aria-hidden="true" />
              <span>反对 {{ voteCounts.reject }}</span>
            </span>
            <span class="legendTotal">
              {{ totalVotes > 0 ? `共 ${totalVotes} / ${turn.seats.length} 票` : "匿名盲评进行中" }}
            </span>
          </div>
        </div>

        <div v-if="reviewSeats.length" class="reviewRowsList" role="list" aria-label="匿名评审意见列表">
          <div
            v-for="seat in reviewSeats"
            :key="`${seat.seatId}:review`"
            class="reviewRow"
            :class="{ expanded: isReviewExpanded(seat.seatId) }"
            role="listitem">
            <div class="reviewRowHead">
              <button
                type="button"
                class="seatMentionBtn"
                :style="seatBadgeStyleById(seat.seatId)"
                :title="`点击向输入框填入 @${seat.roleName} `"
                @click="emit('mentionSeat', seat)">
                @{{ seat.roleName }}
              </button>

              <button
                type="button"
                class="reviewRowToggle"
                :aria-expanded="isReviewExpanded(seat.seatId)"
                @click="toggleReviewExpanded(seat.seatId)">
                <span v-if="seat.reviewTargetLabel" class="targetScheme">评议 {{ seat.reviewTargetLabel }}</span>
                <span v-if="seat.vote" class="votePill" :data-vote="seat.vote">
                  <icon-check v-if="seat.vote === 'approve'" :size="12" aria-hidden="true" />
                  <icon-alert-triangle v-else-if="seat.vote === 'reserve'" :size="12" aria-hidden="true" />
                  <icon-x v-else :size="12" aria-hidden="true" />
                  <span>{{ voteLabel(seat.vote) }}</span>
                </span>
                <span class="reviewSnippet">{{ reviewSnippet(seat) }}</span>
                <icon-chevron-down
                  class="reviewChevron"
                  :class="{ open: isReviewExpanded(seat.seatId) }"
                  :size="14"
                  aria-hidden="true" />
              </button>
            </div>

            <div v-if="isReviewExpanded(seat.seatId)" class="reviewRowDetail">
              <div v-if="seat.reviewContent" class="reviewContent">
                <messageMarkdown :content="seat.reviewContent" :streaming="turn.status === 'review'" :directory="directory" />
              </div>
              <p v-if="seat.voteReason" class="voteReason">{{ seat.voteReason }}</p>
            </div>
          </div>
        </div>

        <div v-else-if="turn.status === 'review'" class="thinkingPulse" role="status">
          <span class="pulseCore" aria-hidden="true" />
          <span class="pulseLabel">各席位正在交叉盲评与表决…</span>
        </div>
      </div>
    </section>

    <!-- 中途插话轨迹 -->
    <div v-if="turn.steers.length" class="steerTimeline" aria-label="回合中途插话记录">
      <div v-for="steer in turn.steers" :key="steer.id" class="steerPill">
        <icon-message-forward :size="13" aria-hidden="true" />
        <span class="steerKind">{{ steer.targetSeatName ? `定向插话 @${steer.targetSeatName}` : "全局插话" }}：</span>
        <span class="steerText">{{ steer.content }}</span>
      </div>
    </div>

    <!-- 阶段三：主持结构化收束卡片 -->
    <section v-if="hasSynthesisPhase" class="synthesisCard" aria-label="阶段三：主持结构化收束">
      <header class="synthesisHeader">
        <div class="synthesisTitleCol">
          <div class="modIdentity">
            <span class="stageIndex brand">阶段 3 · 主持收束</span>
            <modelIcon :model="turn.moderator.modelId" :size="15" />
            <span class="modName">{{ turn.moderator.modelLabel || displayModelId(turn.moderator.modelId) }}</span>
            <span class="thinkingBadge">思考:{{ thinkingLevelLabels[turn.moderator.thinkingLevel] }}</span>
          </div>
          <h4 class="synthesisTitle">主持结构化收束</h4>
        </div>

        <actionButton
          v-if="turn.moderator.content || turn.moderator.consensus?.length"
          variant="ink"
          size="compact"
          compactTouch
          @click="saveSynthesisCard">
          <icon-bookmark-plus :size="14" aria-hidden="true" />
          <span>沉淀为知识卡</span>
        </actionButton>
      </header>

      <div v-if="turn.moderator.thinking" class="thinkingBlock">
        <button
          type="button"
          class="thinkingToggle"
          :aria-expanded="!(turn.moderator.thinkingCollapsed ?? true)"
          @click="turn.moderator.thinkingCollapsed = !(turn.moderator.thinkingCollapsed ?? true)">
          <component :is="(turn.moderator.thinkingCollapsed ?? true) ? IconChevronRight : IconChevronDown" :size="13" aria-hidden="true" />
          <icon-atom :size="13" aria-hidden="true" />
          <span>主持推演过程</span>
        </button>
        <div v-if="!(turn.moderator.thinkingCollapsed ?? true)" class="thinkingBody">
          <messageMarkdown :content="turn.moderator.thinking" :streaming="turn.moderator.status === 'thinking'" :directory="directory" />
        </div>
      </div>

      <!-- 若后端给出结构化三段式字段，优先渲染双栏共识/分歧 + 下方全宽待查证假设 -->
      <div v-if="hasStructuredSynthesis" class="structuredBlocks">
        <div
          v-if="turn.moderator.consensus?.length || turn.moderator.divergences?.length"
          class="structuredSplitGrid">
          <div v-if="turn.moderator.consensus?.length" class="synthBlock">
            <h5 class="blockLabel">核心共识</h5>
            <ul class="bulletList">
              <li v-for="(point, i) in turn.moderator.consensus" :key="i">{{ point }}</li>
            </ul>
          </div>

          <div v-if="turn.moderator.divergences?.length" class="synthBlock">
            <h5 class="blockLabel">关键分歧</h5>
            <div class="divergenceTableWrap">
              <table class="divergenceTable">
                <thead>
                  <tr>
                    <th>分歧议题</th>
                    <th>各席立场</th>
                    <th>审慎评估</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="(div, i) in turn.moderator.divergences" :key="i">
                    <td>{{ div.topic }}</td>
                    <td>{{ div.positions.join(" / ") }}</td>
                    <td>{{ div.assessment || "待验证" }}</td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>
        </div>

        <div v-if="turn.moderator.openQuestions?.length" class="synthBlock">
          <h5 class="blockLabel">待查证文献与假设</h5>
          <ul class="bulletList">
            <li v-for="(q, i) in turn.moderator.openQuestions" :key="i">{{ q }}</li>
          </ul>
        </div>
      </div>

      <div v-if="turn.moderator.content" class="synthesisMarkdown">
        <messageMarkdown
          :content="turn.moderator.content"
          :streaming="turn.moderator.status === 'streaming'"
          :directory="directory" />
      </div>
      <div
        v-else-if="turn.moderator.status === 'thinking' && !turn.moderator.thinking && !hasStructuredSynthesis"
        class="thinkingPulse"
        role="status">
        <span class="pulseCore" aria-hidden="true" />
        <span class="pulseLabel">主持正在综合各席观点与表决…</span>
      </div>

      <div v-if="turn.moderator.error" class="seatError" role="alert">{{ turn.moderator.error }}</div>
    </section>

    <!-- 圆桌收束后的定向 @席位续答 -->
    <section v-if="turn.followUps.length" class="followUpList" aria-label="定向席位续答">
      <div v-for="fu in turn.followUps" :key="fu.id" class="followUpCard">
        <div class="followUpHead">
          <span class="followUpTag" :style="seatBadgeStyleById(fu.targetSeatId)">@{{ fu.targetSeatName }} 定向续答</span>
          <modelIcon :model="fu.modelId" :size="14" />
          <span class="modelName">{{ displayModelId(fu.modelId) }}</span>
          <span class="thinkingBadge">思考:{{ thinkingLevelLabels[fu.thinkingLevel] }}</span>
          <actionButton
            v-if="fu.content && fu.status === 'done'"
            variant="ghost"
            size="compact"
            compactTouch
            class="fuSaveBtn"
            @click="emit('saveCard', {
              title: `${fu.targetSeatName}定向续答沉淀`,
              content: fu.content,
              entryId: turn.entryId,
              seats: [{ seatId: fu.targetSeatId, roleName: fu.targetSeatName, modelId: fu.modelId, thinkingLevel: fu.thinkingLevel }],
            })">
            <icon-bookmark-plus :size="13" aria-hidden="true" />
            <span>沉淀至知识库</span>
          </actionButton>
        </div>
        <div v-if="fu.content" class="followUpBody">
          <messageMarkdown :content="fu.content" :streaming="fu.status === 'streaming'" :directory="directory" />
        </div>
        <div v-else-if="fu.status === 'streaming'" class="thinkingPulse" role="status">
          <span class="pulseCore" aria-hidden="true" />
          <span class="pulseLabel">正在定向续答…</span>
        </div>
        <div v-if="fu.error" class="seatError" role="alert">{{ fu.error }}</div>
      </div>
    </section>

    <div v-if="turn.status === 'cancelled'" class="roundCancelledNotice" role="status">本轮圆桌已停止</div>
    <div v-else-if="turn.error" class="seatError" role="alert">{{ turn.error }}</div>
  </article>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconAtom,
  IconBookmarkPlus,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconLoader2,
  IconMessageForward,
  IconX,
} from "@tabler/icons-vue";
import { displayModelId } from "@coda/contracts/customModel";
import { modelIcon } from "@coda/model-icons";
import type { RoundtableSeatMeta, RoundtableSeatState, RoundtableTurnData, RoundtableVote } from "../../api";
import { useScienceHost } from "../../host";
import { roundtableSeatColorIndex, thinkingLevelLabels } from "../../presets";

const {
  components: { actionButton, messageMarkdown },
} = useScienceHost();

const props = defineProps<{
  directory: string;
  turn: RoundtableTurnData;
}>();

const emit = defineEmits<{
  mentionSeat: [seat: RoundtableSeatState];
  saveCard: [payload: {
    title: string;
    content: string;
    entryId?: string;
    seats: RoundtableSeatMeta[];
    voteSummary?: string;
  }];
}>();

const expandedReviews = ref(new Set<string>());

const reviewSeats = computed(() =>
  props.turn.seats.filter(seat => seat.reviewContent || seat.vote || seat.voteReason),
);

const hasReviewPhase = computed(
  () => props.turn.status === "review" || props.turn.status === "synthesis" || props.turn.status === "done" || reviewSeats.value.length > 0,
);

const voteCounts = computed(() => {
  const counts = { approve: 0, reserve: 0, reject: 0 };
  for (const seat of props.turn.seats) {
    if (seat.vote) counts[seat.vote] += 1;
  }
  return counts;
});

const totalVotes = computed(() => voteCounts.value.approve + voteCounts.value.reserve + voteCounts.value.reject);

const voteBarAriaLabel = computed(() =>
  `赞成 ${voteCounts.value.approve} 票，保留 ${voteCounts.value.reserve} 票，反对 ${voteCounts.value.reject} 票`,
);

const hasSynthesisPhase = computed(
  () =>
    props.turn.status === "synthesis"
    || props.turn.status === "done"
    || Boolean(props.turn.moderator.content || props.turn.moderator.thinking || props.turn.moderator.consensus?.length),
);

const hasStructuredSynthesis = computed(() =>
  Boolean(
    props.turn.moderator.consensus?.length
    || props.turn.moderator.divergences?.length
    || props.turn.moderator.openQuestions?.length,
  ),
);

function isSeatActive(status: RoundtableSeatState["status"]): boolean {
  return status === "pending" || status === "thinking" || status === "streaming";
}

function seatBadgeStyleByIndex(idx: number) {
  const colorIdx = roundtableSeatColorIndex(idx);
  return {
    "--seatBg": `var(--uiNode${colorIdx}Tint)`,
    "--seatColor": `var(--uiNode${colorIdx}Text)`,
  };
}

function seatBadgeStyleById(seatId: string) {
  const idx = props.turn.seats.findIndex(seat => seat.seatId === seatId);
  return seatBadgeStyleByIndex(idx >= 0 ? idx : 0);
}

function isReviewExpanded(seatId: string): boolean {
  return expandedReviews.value.has(seatId);
}

function toggleReviewExpanded(seatId: string) {
  const next = new Set(expandedReviews.value);
  if (next.has(seatId)) next.delete(seatId);
  else next.add(seatId);
  expandedReviews.value = next;
}

function reviewSnippet(seat: RoundtableSeatState): string {
  const raw = (seat.voteReason || seat.reviewContent || "")
    .replace(/[#>*`[\]()_~]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (!raw) return "点击展开评审详情";
  return raw.length > 72 ? `${raw.slice(0, 72)}…` : raw;
}

function seatStatusText(status: RoundtableSeatState["status"]): string {
  if (status === "pending") return "等待中";
  if (status === "thinking") return "思考中";
  if (status === "streaming") return "推演中";
  if (status === "done") return "完成";
  if (status === "cancelled") return "已停止";
  return "出错";
}

function voteLabel(vote: RoundtableVote): string {
  if (vote === "approve") return "赞成";
  if (vote === "reserve") return "保留";
  return "反对";
}

function saveSynthesisCard() {
  const counts = voteCounts.value;
  const voteSummary = props.turn.enablePeerReview
    ? `赞成 ${counts.approve} / 保留 ${counts.reserve} / 反对 ${counts.reject}`
    : "无互评表决";

  const sections: string[] = [];
  if (props.turn.moderator.consensus?.length) {
    sections.push(`## 核心共识\n${props.turn.moderator.consensus.map(item => `- ${item}`).join("\n")}`);
  }
  if (props.turn.moderator.divergences?.length) {
    sections.push(
      `## 关键分歧\n${props.turn.moderator.divergences
        .map(d => `- **${d.topic}**：${d.positions.join(" vs ")}（${d.assessment || "待查证"}）`)
        .join("\n")}`,
    );
  }
  if (props.turn.moderator.openQuestions?.length) {
    sections.push(`## 待查证文献与假设\n${props.turn.moderator.openQuestions.map(q => `- ${q}`).join("\n")}`);
  }
  if (props.turn.moderator.content) {
    sections.push(props.turn.moderator.content);
  }

  emit("saveCard", {
    title: "圆桌收束结论卡",
    content: sections.join("\n\n"),
    entryId: props.turn.entryId,
    seats: props.turn.seats.map(s => ({
      seatId: s.seatId,
      roleName: s.roleName,
      modelId: s.modelId,
      thinkingLevel: s.thinkingLevel,
    })),
    voteSummary,
  });
}
</script>

<style scoped lang="scss">
.roundtableTurn {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace24);
  width: 100%;

  .stageSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
  }

  .stageHeader {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace8);

    .stageTitle {
      margin: 0;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 600;
    }

    .stageSub {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }
  }

  .stageIndex {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-weight: 600;

    &.brand {
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
    }
  }

  .seatsGrid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(270px, 1fr));
    gap: var(--uiSpace12);
  }

  .seatAnswerCard,
  .reviewSummaryCard,
  .followUpCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  .seatTopArea {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
  }

  .seatProgressTrack {
    position: relative;
    width: 100%;
    height: 3px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    overflow: hidden;

    .seatProgressFill {
      display: block;
      height: 100%;
      width: 38%;
      border-radius: var(--uiRadiusFull);
      transform-origin: left center;
      animation: seatProgressFlow var(--uiDurationShimmer) var(--uiEaseInOut) infinite;
    }

    &[data-status="streaming"] .seatProgressFill {
      width: 72%;
      animation: seatProgressStream var(--uiDurationShimmer) var(--uiEaseInOut) infinite;
    }
  }

  .seatHeader,
  .followUpHead {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .seatMentionBtn {
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    height: 22px;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--seatBg, var(--uiFillDefault));
    color: var(--seatColor, var(--uiTextPrimary));
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-weight: 600;
    cursor: pointer;
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover { opacity: 0.88; }
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
  }

  .seatModelMeta,
  .modIdentity {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--uiSpace6);
    min-width: 0;

    .modelName,
    .modName {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 600;
      max-width: 150px;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  .thinkingBadge {
    padding: 0 var(--uiSpace6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .seatRightTools {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    margin-left: auto;

    .seatStatePill {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      padding: 0 var(--uiSpace8);
      height: 20px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      &[data-status="thinking"],
      &[data-status="streaming"] {
        background: var(--uiInfoTint);
        color: var(--uiInfoText);
      }
      &[data-status="done"] {
        background: var(--uiSuccessTint);
        color: var(--uiSuccessText);
      }
      &[data-status="error"] {
        background: var(--uiDangerTint);
        color: var(--uiDangerText);
      }
    }

    .saveCardMiniBtn {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace2);
      height: 22px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      cursor: pointer;

      &:hover { background: var(--uiBrandTint); color: var(--uiBrandText); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
    }
  }

  .seatMarkdown,
  .synthesisMarkdown,
  .followUpBody {
    font-size: var(--uiFontProse);
    line-height: var(--uiLineProse);
    text-wrap: pretty;
    text-autospace: normal;
  }

  .thinkingBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    padding: var(--uiSpace8) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);

    .thinkingToggle {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      padding: var(--uiSpace2) var(--uiSpace4);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      cursor: pointer;

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
    }

    .thinkingBody {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }

  .thinkingPulse {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace6) 0;

    .pulseCore {
      position: relative;
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);
      animation: rtPulseCore var(--uiDurationPulse) var(--uiEaseInOut) infinite;

      &::after {
        position: absolute;
        inset: -4px;
        border-radius: var(--uiRadiusFull);
        background: color-mix(in oklch, var(--uiBrand) 32%, transparent);
        animation: rtPulseHalo var(--uiDurationPulse) var(--uiEaseOutExpo) infinite;
        content: "";
      }
    }

    .pulseLabel {
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      color: var(--uiTextTertiary);
      background: linear-gradient(
        90deg,
        var(--uiTextTertiary) 0%,
        var(--uiTextPrimary) 50%,
        var(--uiTextTertiary) 100%
      );
      background-size: 200% 100%;
      -webkit-background-clip: text;
      background-clip: text;
      -webkit-text-fill-color: transparent;
      animation: rtShimmer var(--uiDurationShimmer) linear infinite;
    }
  }

  /* 阶段二：紧凑单卡（横向分布条 + 可展开评审意见行） */
  .reviewSummaryCard {
    .voteDistributionBlock {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);

      .voteDistBar {
        display: flex;
        gap: var(--uiSpace2);
        width: 100%;
        height: 8px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        overflow: hidden;

        .voteSeg {
          height: 100%;
          min-width: 8px;
          border-radius: var(--uiRadiusFull);
          transition: flex var(--uiDurationBase) var(--uiEaseStandard);

          &.approve { background: var(--uiSuccessIcon); }
          &.reserve { background: var(--uiWarningIcon); }
          &.reject { background: var(--uiDangerIcon); }
        }
      }

      .voteLegendRow {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: var(--uiSpace12);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);

        .legendItem {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace6);

          .legendDot {
            width: 7px;
            height: 7px;
            border-radius: var(--uiRadiusFull);

            &.approve { background: var(--uiSuccessIcon); }
            &.reserve { background: var(--uiWarningIcon); }
            &.reject { background: var(--uiDangerIcon); }
          }
        }

        .legendTotal {
          margin-left: auto;
          color: var(--uiTextTertiary);
        }
      }
    }

    .reviewRowsList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);

      .reviewRow {
        display: flex;
        flex-direction: column;
        border-radius: var(--uiRadiusMd);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &.expanded {
          background: var(--uiFillSubtle);
        }

        .reviewRowHead {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          min-height: 36px;
          padding: var(--uiSpace4) var(--uiSpace8);
          border-radius: var(--uiRadiusMd);
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover {
            background: var(--uiFillSubtle);
          }

          &:has(.reviewRowToggle:focus-visible) {
            background: var(--uiFillDefault);
          }

          .reviewRowToggle {
            display: flex;
            align-items: center;
            gap: var(--uiSpace8);
            flex: 1;
            min-width: 0;
            padding: 0;
            border: 0;
            background: transparent;
            color: inherit;
            text-align: left;
            cursor: pointer;

            &:focus-visible { outline: none; }

            .targetScheme {
              flex-shrink: 0;
              color: var(--uiTextSecondary);
              font-size: var(--uiFontCaption);
              line-height: var(--uiLineCaption);
              white-space: nowrap;
            }

            .votePill {
              display: inline-flex;
              align-items: center;
              gap: var(--uiSpace4);
              flex-shrink: 0;
              padding: var(--uiSpace2) var(--uiSpace8);
              border-radius: var(--uiRadiusFull);
              font-size: var(--uiFontCaption);
              line-height: var(--uiLineCaption);
              font-weight: 600;

              &[data-vote="approve"] { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
              &[data-vote="reserve"] { background: var(--uiWarningTint); color: var(--uiWarningText); }
              &[data-vote="reject"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
            }

            .reviewSnippet {
              flex: 1;
              min-width: 0;
              color: var(--uiTextSecondary);
              font-size: var(--uiFontBodySm);
              line-height: var(--uiLineBodySm);
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
            }

            .reviewChevron {
              flex-shrink: 0;
              color: var(--uiTextTertiary);
              transition: transform var(--uiDurationFast) var(--uiEaseStandard);

              &.open {
                transform: rotate(180deg);
              }
            }
          }
        }

        .reviewRowDetail {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace8);
          padding: var(--uiSpace4) var(--uiSpace12) var(--uiSpace12);

          .reviewContent {
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);
          }

          .voteReason {
            margin: 0;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);
          }
        }
      }
    }
  }

  .steerTimeline {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .steerPill {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      padding: var(--uiSpace6) var(--uiSpace12);
      border-radius: var(--uiRadiusFull);
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      .steerKind { font-weight: 600; flex-shrink: 0; }
      .steerText { min-width: 0; overflow-wrap: anywhere; }
    }
  }

  /* 阶段三：主持结构化收束（高一级表面 bgElevated + shadowMenu，零顶沿细线、零头部底线） */
  .synthesisCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);

    .synthesisHeader {
      display: flex;
      flex-wrap: wrap;
      align-items: flex-start;
      justify-content: space-between;
      gap: var(--uiSpace12);

      .synthesisTitleCol {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        min-width: 0;

        .synthesisTitle {
          margin: 0;
          font-family: var(--uiFontSerif);
          font-size: var(--uiFontTitle);
          line-height: var(--uiLineTitle);
          font-weight: 600;
          letter-spacing: -0.012em;
          color: var(--uiTextPrimary);
          text-wrap: balance;
        }
      }
    }

    .structuredBlocks {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);

      .structuredSplitGrid {
        display: grid;
        grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
        gap: var(--uiSpace12);
      }

      .synthBlock {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace8);
        padding: var(--uiSpace12);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillSubtle);

        .blockLabel {
          margin: 0;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          font-weight: 600;
        }

        .bulletList {
          margin: 0;
          padding-left: var(--uiSpace20);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace4);
        }

        .divergenceTableWrap {
          overflow-x: auto;

          .divergenceTable {
            width: 100%;
            border-collapse: collapse;
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);

            th,
            td {
              padding: var(--uiSpace6) var(--uiSpace8);
              text-align: left;
              border-bottom: 1px solid var(--uiBorderSubtle);
              vertical-align: top;
            }

            tbody tr:last-child td {
              border-bottom: 0;
            }

            th {
              color: var(--uiTextSecondary);
              font-weight: 600;
            }
          }
        }
      }
    }
  }

  .followUpList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);

    .followUpTag {
      padding: var(--uiSpace2) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--seatBg, var(--uiFillDefault));
      color: var(--seatColor, var(--uiTextPrimary));
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      font-weight: 600;
    }

    .fuSaveBtn {
      margin-left: auto;
    }
  }

  .seatError {
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .roundCancelledNotice {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }
}

.tabularNums { font-variant-numeric: tabular-nums; }

.spin {
  animation: scienceSpin 1s linear infinite;
}

@keyframes scienceSpin {
  to { transform: rotate(360deg); }
}

@keyframes seatProgressFlow {
  0% { transform: translateX(-110%); }
  100% { transform: translateX(280%); }
}

@keyframes seatProgressStream {
  0%, 100% { transform: scaleX(0.86); opacity: 0.85; }
  50% { transform: scaleX(1); opacity: 1; }
}

@keyframes rtPulseCore {
  0%, 100% { transform: scale(0.9); opacity: 0.8; }
  50% { transform: scale(1.12); opacity: 1; }
}

@keyframes rtPulseHalo {
  0% { transform: scale(0.7); opacity: 0.55; }
  100% { transform: scale(2.1); opacity: 0; }
}

@keyframes rtShimmer {
  0% { background-position: 100% 0; }
  100% { background-position: -100% 0; }
}

@media (prefers-reduced-motion: reduce) {
  .spin,
  .seatProgressTrack .seatProgressFill,
  .thinkingPulse .pulseCore,
  .thinkingPulse .pulseCore::after,
  .thinkingPulse .pulseLabel {
    animation: none;
  }

  .thinkingPulse .pulseLabel {
    background: none;
    -webkit-text-fill-color: currentColor;
  }
}
</style>

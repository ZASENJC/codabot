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
          <div class="seatHeader">
            <button
              type="button"
              class="seatMentionBtn"
              :style="{ background: `var(--uiNode${(idx * 3) % 12}Tint)`, color: `var(--uiNode${(idx * 3) % 12}Text)` }"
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
          <div v-else-if="seat.status === 'pending' || seat.status === 'thinking'" class="seatWaiting">
            <span class="dot" /><span class="dot" /><span class="dot" />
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

      <div class="reviewGrid">
        <div
          v-for="(seat, idx) in reviewSeats"
          :key="`${seat.seatId}:review`"
          class="reviewCard">
          <div class="reviewHead">
            <button
              type="button"
              class="seatMentionBtn"
              :style="{ background: `var(--uiNode${(idx * 3) % 12}Tint)`, color: `var(--uiNode${(idx * 3) % 12}Text)` }"
              @click="emit('mentionSeat', seat)">
              @{{ seat.roleName }}
            </button>
            <span v-if="seat.reviewTargetLabel" class="targetScheme">评议 {{ seat.reviewTargetLabel }}</span>
            <span v-if="seat.vote" class="votePill" :data-vote="seat.vote">
              <icon-check v-if="seat.vote === 'approve'" :size="12" aria-hidden="true" />
              <icon-alert-triangle v-else-if="seat.vote === 'reserve'" :size="12" aria-hidden="true" />
              <icon-x v-else :size="12" aria-hidden="true" />
              <span>{{ voteLabel(seat.vote) }}</span>
            </span>
          </div>

          <div v-if="seat.reviewContent" class="reviewContent">
            <messageMarkdown :content="seat.reviewContent" :streaming="turn.status === 'review'" :directory="directory" />
          </div>
          <p v-if="seat.voteReason" class="voteReason">{{ seat.voteReason }}</p>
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
        <div class="modIdentity">
          <span class="stageIndex brand">阶段 3 · 主持收束</span>
          <modelIcon :model="turn.moderator.modelId" :size="15" />
          <span class="modName">{{ turn.moderator.modelLabel || displayModelId(turn.moderator.modelId) }}</span>
          <span class="thinkingBadge">思考:{{ thinkingLevelLabels[turn.moderator.thinkingLevel] }}</span>
        </div>

        <actionButton
          v-if="turn.moderator.content || turn.moderator.consensus?.length"
          variant="primary"
          size="compact"
          compactTouch
          @click="saveSynthesisCard">
          <icon-bookmark-plus :size="14" aria-hidden="true" />
          <span>沉淀至知识库</span>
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

      <!-- 若后端给出结构化三段式字段，优先渲染结构化对照区块 -->
      <div v-if="hasStructuredSynthesis" class="structuredBlocks">
        <div v-if="turn.moderator.consensus?.length" class="synthBlock">
          <h5 class="blockLabel">核心共识</h5>
          <ul class="bulletList">
            <li v-for="(point, i) in turn.moderator.consensus" :key="i">{{ point }}</li>
          </ul>
        </div>

        <div v-if="turn.moderator.divergences?.length" class="synthBlock">
          <h5 class="blockLabel">关键分歧对照表</h5>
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

        <div v-if="turn.moderator.openQuestions?.length" class="synthBlock">
          <h5 class="blockLabel">待查证文献与数据假设</h5>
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

      <div v-if="turn.moderator.error" class="seatError" role="alert">{{ turn.moderator.error }}</div>
    </section>

    <!-- 圆桌收束后的定向 @席位续答 -->
    <section v-if="turn.followUps.length" class="followUpList" aria-label="定向席位续答">
      <div v-for="fu in turn.followUps" :key="fu.id" class="followUpCard">
        <div class="followUpHead">
          <span class="followUpTag">@{{ fu.targetSeatName }} 定向续答</span>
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
        <div v-else-if="fu.status === 'streaming'" class="seatWaiting">
          <span class="dot" /><span class="dot" /><span class="dot" />
        </div>
        <div v-if="fu.error" class="seatError" role="alert">{{ fu.error }}</div>
      </div>
    </section>

    <div v-if="turn.status === 'cancelled'" class="roundCancelledNotice" role="status">本轮圆桌已停止</div>
    <div v-else-if="turn.error" class="seatError" role="alert">{{ turn.error }}</div>
  </article>
</template>

<script setup lang="ts">
import { computed } from "vue";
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
import { thinkingLevelLabels } from "../../presets";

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

const reviewSeats = computed(() =>
  props.turn.seats.filter(seat => seat.reviewContent || seat.vote || seat.voteReason),
);

const hasReviewPhase = computed(
  () => props.turn.status === "review" || props.turn.status === "synthesis" || props.turn.status === "done" || reviewSeats.value.length > 0,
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
  const voteCounts = { approve: 0, reserve: 0, reject: 0 };
  for (const s of props.turn.seats) {
    if (s.vote) voteCounts[s.vote] += 1;
  }
  const voteSummary = props.turn.enablePeerReview
    ? `赞成 ${voteCounts.approve} / 保留 ${voteCounts.reserve} / 反对 ${voteCounts.reject}`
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
    sections.push(`## 待查证文献与数据假设\n${props.turn.moderator.openQuestions.map(q => `- ${q}`).join("\n")}`);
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
  gap: var(--uiSpace16);
  width: 100%;

  .stageSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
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
  .reviewCard,
  .synthesisCard,
  .followUpCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: var(--uiShadowNode);
  }

  .seatHeader,
  .reviewHead,
  .synthesisHeader,
  .followUpHead {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace6);
  }

  .seatMentionBtn {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusFull);
    font-size: var(--uiFontCaption);
    font-weight: 600;
    cursor: pointer;

    &:hover { opacity: 0.88; }
    &:focus-visible { outline: none; box-shadow: var(--uiShadowNode); }
  }

  .seatModelMeta,
  .modIdentity {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    min-width: 0;

    .modelName,
    .modName {
      color: var(--uiTextPrimary);
      font-size: var(--uiFontLabel);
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
      padding: 0 var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);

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
      padding: 0 var(--uiSpace6);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      cursor: pointer;

      &:hover { background: var(--uiBrandTint); color: var(--uiBrandText); }
    }
  }

  .thinkingBlock {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    padding: var(--uiSpace6) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);

    .thinkingToggle {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      padding: 0;
      border: 0;
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      cursor: pointer;
    }

    .thinkingBody {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
    }
  }

  .seatWaiting {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    padding: var(--uiSpace8) 0;

    .dot {
      width: 5px;
      height: 5px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextTertiary);
      animation: sciencePulse 1.2s ease-in-out infinite;

      &:nth-child(2) { animation-delay: 0.2s; }
      &:nth-child(3) { animation-delay: 0.4s; }
    }
  }

  .reviewGrid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: var(--uiSpace8);

    .targetScheme {
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
    }

    .votePill {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      margin-left: auto;
      padding: var(--uiSpace2) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      font-size: var(--uiFontCaption);
      font-weight: 600;

      &[data-vote="approve"] { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
      &[data-vote="reserve"] { background: var(--uiWarningTint); color: var(--uiWarningText); }
      &[data-vote="reject"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
    }

    .voteReason {
      margin: 0;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
    }
  }

  .steerTimeline {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);

    .steerPill {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      padding: var(--uiSpace6) var(--uiSpace12);
      border-radius: var(--uiRadiusFull);
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
      font-size: var(--uiFontLabel);

      .steerKind { font-weight: 600; flex-shrink: 0; }
      .steerText { min-width: 0; overflow-wrap: anywhere; }
    }
  }

  .synthesisCard {
    background: var(--uiBgElevated);

    .synthesisHeader {
      justify-content: space-between;
      padding-bottom: var(--uiSpace8);
      border-bottom: 1px solid var(--uiBorderSubtle);
    }

    .structuredBlocks {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);

      .synthBlock {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);

        .blockLabel {
          margin: 0;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 600;
        }

        .bulletList {
          margin: 0;
          padding-left: var(--uiSpace20);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
        }

        .divergenceTableWrap {
          overflow-x: auto;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillSubtle);
          padding: var(--uiSpace6);

          .divergenceTable {
            width: 100%;
            border-collapse: collapse;
            font-size: var(--uiFontLabel);

            th,
            td {
              padding: var(--uiSpace6) var(--uiSpace8);
              text-align: left;
              border-bottom: 1px solid var(--uiBorderSubtle);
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
    gap: var(--uiSpace8);

    .followUpTag {
      padding: var(--uiSpace2) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      font-size: var(--uiFontCaption);
      font-weight: 600;
    }

    .fuSaveBtn {
      margin-left: auto;
    }
  }

  .seatError {
    padding: var(--uiSpace6) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    font-size: var(--uiFontLabel);
  }

  .roundCancelledNotice {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }
}

.tabularNums { font-variant-numeric: tabular-nums; }

.spin {
  animation: scienceSpin 1s linear infinite;
}

@keyframes scienceSpin {
  to { transform: rotate(360deg); }
}

@keyframes sciencePulse {
  0%, 100% { opacity: 0.3; }
  50% { opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .spin,
  .seatWaiting .dot {
    animation: none;
  }
}
</style>

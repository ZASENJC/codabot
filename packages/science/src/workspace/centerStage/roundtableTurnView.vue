<template>
  <article class="roundtableTurn" :aria-label="`异构圆桌回合 ${turn.roundId}`">
    <div v-if="quotes?.length" class="roundtableBoundQuotes" aria-label="本轮圆桌绑定的引用与评论">
      <span class="boundHeader">
        <icon-link :size="12" aria-hidden="true" />
        <span>圆桌绑定引用 ({{ quotes.length }})</span>
      </span>
      <div class="boundQuoteList">
        <button
          v-for="(q, qIdx) in quotes"
          :key="q.id || qIdx"
          type="button"
          class="boundQuoteCard"
          :title="formatQuoteTooltip(q)"
          @click="emit('openQuote', q)">
          <div class="boundCardTop">
            <span v-if="quotes.length > 1" class="pillIdx tabularNums">#{{ qIdx + 1 }}</span>
            <span class="pillSource">{{ quoteShortBadge(q) }}</span>
            <span class="pillExcerpt">{{ plainSnippet(q.text, 48) }}</span>
            <icon-arrow-up-right :size="11" class="pillArrow" aria-hidden="true" />
          </div>
          <div v-if="q.comment" class="boundCardComment">
            <icon-corner-down-right :size="12" class="commentArrow" aria-hidden="true" />
            <span class="commentText">{{ q.comment }}</span>
          </div>
        </button>
      </div>
    </div>

    <!-- 多轮迭代切换条（当配置或实际运行超过 1 轮时展示） -->
    <div v-if="showIterationBar" class="iterationBar" role="region" aria-label="圆桌迭代轮次切换">
      <div class="iterationTabs" role="tablist" aria-label="选择查看的迭代轮次">
        <button
          v-for="iter in iterationsList"
          :key="iter.iteration"
          type="button"
          class="iterationTabBtn tabularNums"
          role="tab"
          :aria-selected="displayIterationNum === iter.iteration"
          @click="selectIteration(iter.iteration)">
          <span>第 {{ iter.iteration }} 轮</span>
          <span v-if="iter.consensusReached" class="iterConsensusTag">
            <icon-check :size="11" aria-hidden="true" />
            <span>共识</span>
          </span>
        </button>
      </div>

      <div class="iterationStatusBadges tabularNums">
        <span v-if="turn.converged" class="roundMetaBadge success">
          <icon-check :size="12" aria-hidden="true" />
          <span>已达成共识</span>
        </span>
        <span v-else-if="reachedIterationLimit" class="roundMetaBadge neutral">
          <span>达上限（{{ completedIterationsCount }}/{{ maxIter }} 轮）</span>
        </span>
        <span v-else-if="isRunning" class="roundMetaBadge info">
          <span>最多 {{ maxIter }} 轮</span>
        </span>
      </div>
    </div>

    <!-- 阶段一：首轮发言 / 修订迭代（默认折叠为精简卡片，点击通过弹窗查看完整回复） -->
    <section class="stageSection" :aria-label="`${stage1IndexLabel}：${stage1Title}`">
      <header class="stageHeader">
        <span class="stageIndex tabularNums">{{ stage1IndexLabel }}</span>
        <h4 class="stageTitle">{{ stage1Title }}</h4>
        <span class="stageSub">{{ stage1Sub }}</span>
        <span
          v-if="turn.workflowInstructions"
          class="workflowRuleBadge"
          :title="turn.workflowInstructions">
          <icon-list-details :size="11" aria-hidden="true" />
          <span>自定义流程规则</span>
        </span>
      </header>

      <div class="seatsGrid">
        <div
          v-for="(seat, idx) in displaySeats"
          :key="`${displayIterationNum}:${seat.seatId}`"
          class="seatAnswerCard clickableCard"
          :data-status="seat.status"
          role="button"
          tabindex="0"
          :aria-label="`弹窗查看 ${seat.roleName} 的完整回复`"
          @click="openModal({ kind: 'seat', seatId: seat.seatId })"
          @keydown.enter.prevent="openModal({ kind: 'seat', seatId: seat.seatId })"
          @keydown.space.prevent="openModal({ kind: 'seat', seatId: seat.seatId })">
          <div class="seatTopArea">
            <div class="seatHeader">
              <button
                type="button"
                class="seatMentionBtn"
                :style="seatBadgeStyleByIndex(idx)"
                :title="`点击向输入框填入 @${seat.roleName}`"
                @click.stop="emit('mentionSeat', seat)">
                <span>@{{ seat.roleName }}</span>
              </button>

              <span class="seatStatePill" :data-status="seat.status">
                <component :is="spinnerIcon" v-if="seat.status === 'thinking' || seat.status === 'streaming'" :size="12" class="spin" />
                <icon-check v-else-if="seat.status === 'done'" :size="12" aria-hidden="true" />
                <icon-alert-circle v-else-if="seat.status === 'error'" :size="12" aria-hidden="true" />
                <span>{{ seatStatusText(seat.status) }}</span>
              </span>
            </div>

            <div class="seatModelMeta">
              <modelIcon :model="seat.modelId" :size="13" />
              <span class="modelName" :title="modelLabelFor(seat.modelId)">{{ modelNameFor(seat.modelId, seat.modelLabel) }}</span>
              <span v-if="modelGroupFor(seat.modelId)" class="modelGroup" :title="modelGroupFor(seat.modelId)">{{ modelGroupFor(seat.modelId) }}</span>
              <span class="thinkingBadge">{{ thinkingLevelLabels[seat.thinkingLevel] }}</span>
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

          <p v-if="seat.content" class="cardPreviewText">{{ plainSnippet(seat.content, 160) }}</p>
          <div v-else-if="seat.status === 'pending' || seat.status === 'thinking'" class="thinkingPulse" role="status">
            <component :is="thinkingOrb" />
            <span class="pulseLabel">{{ seatWaitingText(seat.status) }}</span>
          </div>
          <div v-if="seat.error" class="seatError" role="alert">{{ seat.error }}</div>

          <div class="cardFootRow">
            <span class="expandHint">
              <icon-arrows-maximize :size="12" aria-hidden="true" />
              <span>查看全文</span>
            </span>
            <button
              v-if="seat.content && seat.status === 'done'"
              type="button"
              class="saveCardMiniBtn"
              title="沉淀本席回复至知识库"
              @click.stop="emit('saveCard', {
                title: `${seat.roleName}观点沉淀`,
                content: seat.content,
                entryId: turn.entryId || undefined,
                seats: [{ seatId: seat.seatId, roleName: seat.roleName, modelId: seat.modelId, thinkingLevel: seat.thinkingLevel }],
              })">
              <icon-bookmark-plus :size="12" aria-hidden="true" />
              <span>沉淀</span>
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- 阶段二：匿名交叉评议与表决（默认折叠行，点击通过弹窗查看完整评议） -->
    <transition name="sciPanel">
      <section v-if="turn.enablePeerReview && hasReviewPhase" class="stageSection" aria-label="阶段二：匿名交叉评议与表决">
      <header class="stageHeader">
        <span class="stageIndex tabularNums">{{ stage2IndexLabel }}</span>
        <h4 class="stageTitle">匿名交叉评议与表决</h4>
        <span class="stageSub">隐去模型名盲评表决 · 点击行弹窗查看评议详情</span>
        <span v-if="!showIterationBar && turn.converged" class="roundMetaBadge success">
          <icon-check :size="11" aria-hidden="true" />
          <span>已达成共识</span>
        </span>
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
              {{ totalVotes > 0 ? `共 ${totalVotes} / ${displaySeats.length} 票` : "匿名盲评进行中" }}
            </span>
          </div>
        </div>

        <div v-if="reviewSeats.length" class="reviewRowsList" role="list" aria-label="匿名评审意见列表">
          <div
            v-for="seat in reviewSeats"
            :key="`${displayIterationNum}:${seat.seatId}:review`"
            class="reviewRow"
            role="listitem">
            <div class="reviewRowHead">
              <button
                type="button"
                class="seatMentionBtn"
                :style="seatBadgeStyleById(seat.seatId)"
                :title="`点击向输入框填入 @${seat.roleName}`"
                @click="emit('mentionSeat', seat)">
                @{{ seat.roleName }}
              </button>

              <button
                type="button"
                class="reviewRowToggle"
                :aria-label="`弹窗查看 ${seat.roleName} 的匿名评议`"
                @click="openModal({ kind: 'review', seatId: seat.seatId })">
                <span v-if="seat.reviewTargetLabel" class="targetScheme">评议 {{ seat.reviewTargetLabel }}</span>
                <span v-if="seat.vote" class="votePill" :data-vote="seat.vote">
                  <icon-check v-if="seat.vote === 'approve'" :size="12" aria-hidden="true" />
                  <icon-alert-triangle v-else-if="seat.vote === 'reserve'" :size="12" aria-hidden="true" />
                  <icon-x v-else :size="12" aria-hidden="true" />
                  <span>{{ voteLabel(seat.vote) }}</span>
                </span>
                <span class="reviewSnippet">{{ reviewSnippet(seat) }}</span>
                <icon-arrows-maximize class="reviewOpenIcon" :size="13" aria-hidden="true" />
              </button>
            </div>
          </div>
        </div>

        <div v-else-if="turn.status === 'review' && isViewingLatestIteration" class="thinkingPulse" role="status">
          <component :is="thinkingOrb" />
          <span class="pulseLabel">各席位正在交叉盲评与表决…</span>
        </div>
      </div>
      </section>
    </transition>

    <!-- 中途插话轨迹 -->
    <div v-if="turn.steers.length" class="steerTimeline" aria-label="回合中途插话记录">
      <div v-for="steer in turn.steers" :key="steer.id" class="steerPill">
        <div class="steerMainRow">
          <icon-message-forward :size="13" aria-hidden="true" />
          <span class="steerKind">{{ steer.targetSeatName ? `定向插话 @${steer.targetSeatName}` : "全局插话" }}：</span>
          <span v-if="steerParts(steer.content, steer.quotes?.length).text" class="steerText">
            {{ steerParts(steer.content, steer.quotes?.length).text }}
          </span>
          <span
            v-if="!steer.quotes?.length && steerParts(steer.content).quote"
            class="steerQuote"
            :title="steerParts(steer.content).quote">
            {{ steerParts(steer.content).quote }}
          </span>
        </div>
        <div v-if="steer.quotes?.length" class="steerQuotes">
          <button
            v-for="(q, qIdx) in steer.quotes"
            :key="q.id || qIdx"
            type="button"
            class="steerQuoteChip"
            :title="formatQuoteTooltip(q)"
            @click="emit('openQuote', q)">
            <span v-if="steer.quotes.length > 1" class="pillIdx tabularNums">#{{ qIdx + 1 }}</span>
            <span class="pillSource">{{ quoteShortBadge(q) }}</span>
            <span v-if="q.comment" class="steerQuoteComment">· {{ plainSnippet(q.comment, 36) }}</span>
          </button>
        </div>
      </div>
    </div>

    <!-- 阶段三：主持结构化收束卡片（或按配置跳过时的极简收尾条） -->
    <transition name="sciPanel">
      <div v-if="isSynthesisSkipped && turn.status === 'done'" class="synthesisSkippedBar" role="status">
        <div class="skippedMeta">
          <icon-gavel :size="13" class="skippedIcon" aria-hidden="true" />
          <span>已按配置跳过主持综合</span>
        </div>
        <actionButton
          v-if="hasAnyFinalSeatContent"
          variant="secondary"
          size="compact"
          compactTouch
          @click="saveSynthesisCard">
          <icon-bookmark-plus :size="13" aria-hidden="true" />
          <span>沉淀为知识卡</span>
        </actionButton>
      </div>

      <section
        v-else-if="hasSynthesisPhase"
        class="synthesisCard clickableCard"
        role="button"
        tabindex="0"
        aria-label="弹窗查看主持结构化收束全文"
        @click="openModal({ kind: 'synthesis' })"
        @keydown.enter.prevent="openModal({ kind: 'synthesis' })"
        @keydown.space.prevent="openModal({ kind: 'synthesis' })">
      <header class="synthesisHeader">
        <div class="synthesisTitleCol">
          <div class="modIdentity">
            <span class="stageIndex brand">{{ stage3IndexLabel }}</span>
            <modelIcon :model="turn.moderator.modelId" :size="14" />
            <span class="modName" :title="modelLabelFor(turn.moderator.modelId)">{{ modelNameFor(turn.moderator.modelId, turn.moderator.modelLabel) }}</span>
            <span v-if="modelGroupFor(turn.moderator.modelId)" class="modelGroup" :title="modelGroupFor(turn.moderator.modelId)">{{ modelGroupFor(turn.moderator.modelId) }}</span>
            <span class="thinkingBadge">{{ thinkingLevelLabels[turn.moderator.thinkingLevel] }}</span>
          </div>
          <h4 class="synthesisTitle">主持结构化收束</h4>
        </div>

        <div class="synthesisHeadActions">
          <actionButton
            v-if="turn.status === 'done' && (turn.moderator.content || turn.moderator.consensus?.length)"
            variant="secondary"
            size="compact"
            compactTouch
            @click.stop="emitConvertToSuggestions">
            <icon-git-compare :size="13" aria-hidden="true" />
            <span>转为文稿修改建议</span>
          </actionButton>

          <actionButton
            v-if="turn.moderator.content || turn.moderator.consensus?.length"
            variant="ink"
            size="compact"
            compactTouch
            @click.stop="saveSynthesisCard">
            <icon-bookmark-plus :size="13" aria-hidden="true" />
            <span>沉淀为知识卡</span>
          </actionButton>
        </div>
      </header>

      <div v-if="hasStructuredSynthesis" class="synthesisMetaPills tabularNums">
        <span v-if="turn.moderator.consensus?.length" class="metaTag">核心共识 {{ turn.moderator.consensus.length }}</span>
        <span v-if="turn.moderator.divergences?.length" class="metaTag">关键分歧 {{ turn.moderator.divergences.length }}</span>
        <span v-if="turn.moderator.openQuestions?.length" class="metaTag">待查证 {{ turn.moderator.openQuestions.length }}</span>
      </div>

      <p v-if="synthesisPreviewText" class="cardPreviewText">{{ synthesisPreviewText }}</p>
      <div
        v-else-if="turn.moderator.status === 'thinking' || turn.moderator.status === 'streaming'"
        class="thinkingPulse"
        role="status">
        <component :is="thinkingOrb" />
        <span class="pulseLabel">主持正在综合各席观点与表决…</span>
      </div>
      <div v-if="turn.moderator.error" class="seatError" role="alert">{{ turn.moderator.error }}</div>

      <div class="cardFootRow">
        <span class="expandHint">
          <icon-arrows-maximize :size="12" aria-hidden="true" />
          <span>点击弹窗查看收束全文</span>
        </span>
      </div>
      </section>
    </transition>

    <!-- 圆桌收束后的定向 @席位续答（同样默认折叠，点击弹窗查看） -->
    <transition name="sciPanel">
      <section v-if="turn.followUps.length" class="followUpList" aria-label="定向席位续答">
      <div
        v-for="fu in turn.followUps"
        :key="fu.id"
        class="followUpCard clickableCard"
        role="button"
        tabindex="0"
        :aria-label="`弹窗查看 @${fu.targetSeatName} 的定向续答`"
        @click="openModal({ kind: 'followUp', followUpId: fu.id })"
        @keydown.enter.prevent="openModal({ kind: 'followUp', followUpId: fu.id })"
        @keydown.space.prevent="openModal({ kind: 'followUp', followUpId: fu.id })">
        <div class="followUpHead">
          <span class="followUpTag" :style="seatBadgeStyleById(fu.targetSeatId)">@{{ fu.targetSeatName }} 定向续答</span>
          <modelIcon :model="fu.modelId" :size="13" />
          <span class="modelName" :title="modelLabelFor(fu.modelId)">{{ modelNameFor(fu.modelId) }}</span>
          <span v-if="modelGroupFor(fu.modelId)" class="modelGroup" :title="modelGroupFor(fu.modelId)">{{ modelGroupFor(fu.modelId) }}</span>
          <span class="thinkingBadge">{{ thinkingLevelLabels[fu.thinkingLevel] }}</span>
          <actionButton
            v-if="fu.content && fu.status === 'done'"
            variant="ghost"
            size="compact"
            compactTouch
            class="fuSaveBtn"
            @click.stop="emit('saveCard', {
              title: `${fu.targetSeatName}定向续答沉淀`,
              content: fu.content,
              entryId: turn.entryId || undefined,
              seats: [{ seatId: fu.targetSeatId, roleName: fu.targetSeatName, modelId: fu.modelId, thinkingLevel: fu.thinkingLevel }],
            })">
            <icon-bookmark-plus :size="13" aria-hidden="true" />
            <span>沉淀</span>
          </actionButton>
        </div>
        <div v-if="fu.quotes?.length" class="fuBoundQuotes">
          <button
            v-for="(q, qIdx) in fu.quotes"
            :key="q.id || qIdx"
            type="button"
            class="fuBoundPill"
            :title="formatQuoteTooltip(q)"
            @click.stop="emit('openQuote', q)">
            <icon-link :size="11" aria-hidden="true" />
            <span v-if="fu.quotes.length > 1" class="pillIdx tabularNums">#{{ qIdx + 1 }}</span>
            <span class="pillSource">{{ quoteShortBadge(q) }}</span>
            <span v-if="q.comment" class="fuComment">· {{ plainSnippet(q.comment, 32) }}</span>
          </button>
        </div>
        <p v-if="fu.content" class="cardPreviewText">{{ plainSnippet(fu.content, 160) }}</p>
        <div v-else-if="fu.status === 'streaming'" class="thinkingPulse" role="status">
          <component :is="thinkingOrb" />
          <span class="pulseLabel">正在定向续答…</span>
        </div>
        <div v-if="fu.error" class="seatError" role="alert">{{ fu.error }}</div>
        <div class="cardFootRow">
          <span class="expandHint">
            <icon-arrows-maximize :size="12" aria-hidden="true" />
            <span>点击弹窗查看全文</span>
          </span>
        </div>
      </div>
      </section>
    </transition>

    <div v-if="turn.status === 'cancelled'" class="roundCancelledNotice" role="status">本轮圆桌已停止</div>
    <div v-else-if="turn.error" class="seatError" role="alert">{{ turn.error }}</div>

    <!-- 圆桌回复弹窗查看器（支持在弹窗内快速切换各席位、互评、主持收束与续答） -->
    <modalDialog v-model="modalOpen" width="min(880px, 92vw)" alignCenter>
      <template #header="{ titleId, titleClass }">
        <div class="rtModalHeader">
          <span :id="titleId" :class="titleClass">{{ modalTitle }}</span>
          <div v-if="modalMetaLabel" class="rtModalSubMeta">
            <modelIcon v-if="modalModelId" :model="modalModelId" :size="14" />
            <span>{{ modalMetaLabel }}</span>
          </div>
        </div>
      </template>

      <div class="rtModalContainer">
        <!-- 弹窗内多轮迭代切换条 -->
        <div
          v-if="iterationsList.length > 1 && (modalTarget?.kind === 'seat' || modalTarget?.kind === 'review')"
          class="rtModalIterTabs"
          role="tablist"
          aria-label="切换查看轮次">
          <button
            v-for="iter in iterationsList"
            :key="`modal-iter-${iter.iteration}`"
            type="button"
            class="rtModalIterBtn tabularNums"
            role="tab"
            :aria-selected="displayIterationNum === iter.iteration"
            @click="selectIteration(iter.iteration)">
            <span>第 {{ iter.iteration }} 轮</span>
            <icon-check v-if="iter.consensusReached" :size="11" class="iterCheckIcon" aria-hidden="true" />
          </button>
        </div>

        <!-- 弹窗内快速切换条 -->
        <div class="rtModalTabs" role="tablist" aria-label="切换圆桌回复">
          <button
            v-for="(seat, idx) in displaySeats"
            :key="`tab-seat-${seat.seatId}`"
            type="button"
            class="rtModalTabBtn"
            role="tab"
            :aria-selected="modalTarget?.kind === 'seat' && modalTarget.seatId === seat.seatId"
            @click="modalTarget = { kind: 'seat', seatId: seat.seatId }">
            <span class="tabDot" :style="{ background: `var(--uiNode${roundtableSeatColorIndex(idx)}Mid)` }" />
            <span>{{ seat.roleName }}</span>
          </button>

          <button
            v-for="seat in reviewSeats"
            :key="`tab-review-${seat.seatId}`"
            type="button"
            class="rtModalTabBtn"
            role="tab"
            :aria-selected="modalTarget?.kind === 'review' && modalTarget.seatId === seat.seatId"
            @click="modalTarget = { kind: 'review', seatId: seat.seatId }">
            <span>互评·{{ seat.roleName }}</span>
          </button>

          <button
            v-if="hasSynthesisPhase"
            type="button"
            class="rtModalTabBtn"
            role="tab"
            :aria-selected="modalTarget?.kind === 'synthesis'"
            @click="modalTarget = { kind: 'synthesis' }">
            <span>主持收束</span>
          </button>

          <button
            v-for="fu in turn.followUps"
            :key="`tab-fu-${fu.id}`"
            type="button"
            class="rtModalTabBtn"
            role="tab"
            :aria-selected="modalTarget?.kind === 'followUp' && modalTarget.followUpId === fu.id"
            @click="modalTarget = { kind: 'followUp', followUpId: fu.id }">
            <span>续答·{{ fu.targetSeatName }}</span>
          </button>
        </div>

        <div class="rtModalBody">
          <!-- 1. 席位独立回复详情 -->
          <template v-if="activeModalSeat && modalTarget?.kind === 'seat'">
            <div v-if="activeModalSeat.thinking" class="thinkingBlock">
              <button
                type="button"
                class="thinkingToggle"
                :aria-expanded="!(activeModalSeat.thinkingCollapsed ?? true)"
                @click="activeModalSeat.thinkingCollapsed = !(activeModalSeat.thinkingCollapsed ?? true)">
                <component :is="(activeModalSeat.thinkingCollapsed ?? true) ? IconChevronRight : IconChevronDown" :size="13" aria-hidden="true" />
                <icon-atom :size="13" aria-hidden="true" />
                <span>思考链</span>
                <span v-if="activeModalSeat.thinkingDuration !== undefined" class="tabularNums">{{ activeModalSeat.thinkingDuration.toFixed(1) }}s</span>
              </button>
              <div v-if="!(activeModalSeat.thinkingCollapsed ?? true)" class="thinkingBody">
                <messageMarkdown :content="activeModalSeat.thinking" :streaming="activeModalSeat.status === 'thinking'" :directory="directory" />
              </div>
            </div>

            <div v-if="activeModalSeat.content" class="modalMarkdownBody">
              <messageMarkdown
                :content="activeModalSeat.content"
                :streaming="activeModalSeat.status === 'streaming'"
                :directory="directory" />
            </div>
            <div v-else-if="isSeatActive(activeModalSeat.status)" class="thinkingPulse" role="status">
              <component :is="thinkingOrb" />
              <span class="pulseLabel">{{ seatWaitingText(activeModalSeat.status) }}</span>
            </div>
            <div v-if="activeModalSeat.error" class="seatError" role="alert">{{ activeModalSeat.error }}</div>
          </template>

          <!-- 2. 匿名交叉评议详情 -->
          <template v-else-if="activeModalSeat && modalTarget?.kind === 'review'">
            <div class="reviewModalMeta">
              <span v-if="activeModalSeat.reviewTargetLabel" class="targetScheme">评议 {{ activeModalSeat.reviewTargetLabel }}</span>
              <span v-if="activeModalSeat.vote" class="votePill" :data-vote="activeModalSeat.vote">
                <icon-check v-if="activeModalSeat.vote === 'approve'" :size="12" aria-hidden="true" />
                <icon-alert-triangle v-else-if="activeModalSeat.vote === 'reserve'" :size="12" aria-hidden="true" />
                <icon-x v-else :size="12" aria-hidden="true" />
                <span>{{ voteLabel(activeModalSeat.vote) }}</span>
              </span>
            </div>
            <p v-if="activeModalSeat.voteReason" class="modalVoteReason">{{ activeModalSeat.voteReason }}</p>
            <div v-if="activeModalSeat.reviewContent" class="modalMarkdownBody">
              <messageMarkdown
                :content="activeModalSeat.reviewContent"
                :streaming="turn.status === 'review' && isViewingLatestIteration"
                :directory="directory" />
            </div>
            <div v-else-if="!activeModalSeat.voteReason" class="thinkingPulse" role="status">
              <component :is="thinkingOrb" v-if="turn.status === 'review' && isViewingLatestIteration" />
              <span class="pulseLabel">{{ turn.status === "review" && isViewingLatestIteration ? "正在交叉盲评与表决…" : "本轮暂无该席评议记录" }}</span>
            </div>
          </template>

          <!-- 3. 主持结构化收束详情 -->
          <template v-else-if="modalTarget?.kind === 'synthesis'">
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

            <div v-if="turn.moderator.content" class="modalMarkdownBody">
              <messageMarkdown
                :content="turn.moderator.content"
                :streaming="turn.moderator.status === 'streaming'"
                :directory="directory" />
            </div>
            <div v-else-if="turn.moderator.status === 'thinking'" class="thinkingPulse" role="status">
              <component :is="thinkingOrb" />
              <span class="pulseLabel">主持正在综合各席观点与表决…</span>
            </div>
            <div v-if="turn.moderator.error" class="seatError" role="alert">{{ turn.moderator.error }}</div>
          </template>

          <!-- 4. 定向续答详情 -->
          <template v-else-if="activeModalFollowUp && modalTarget?.kind === 'followUp'">
            <div v-if="activeModalFollowUp.content" class="modalMarkdownBody">
              <messageMarkdown
                :content="activeModalFollowUp.content"
                :streaming="activeModalFollowUp.status === 'streaming'"
                :directory="directory" />
            </div>
            <div v-else-if="activeModalFollowUp.status === 'streaming'" class="thinkingPulse" role="status">
              <component :is="thinkingOrb" />
              <span class="pulseLabel">正在定向续答…</span>
            </div>
            <div v-if="activeModalFollowUp.error" class="seatError" role="alert">{{ activeModalFollowUp.error }}</div>
          </template>
        </div>
      </div>

      <template #footer>
        <actionButton
          v-if="activeModalSeat && (modalTarget?.kind === 'seat' || modalTarget?.kind === 'review')"
          variant="secondary"
          size="small"
          compactTouch
          @click="mentionFromModal(activeModalSeat)">
          <span>@{{ activeModalSeat.roleName }} 追问</span>
        </actionButton>
        <actionButton
          v-if="modalCopyText"
          variant="secondary"
          size="small"
          compactTouch
          @click="copyModalContent">
          <icon-copy :size="14" aria-hidden="true" />
          <span>复制</span>
        </actionButton>
        <actionButton
          v-if="modalTarget?.kind === 'synthesis' && turn.status === 'done' && (turn.moderator.content || turn.moderator.consensus?.length)"
          variant="secondary"
          size="small"
          compactTouch
          @click="emitConvertToSuggestions">
          <icon-git-compare :size="14" aria-hidden="true" />
          <span>转为文稿修改建议</span>
        </actionButton>
        <actionButton
          v-if="canSaveFromModal"
          variant="ink"
          size="small"
          compactTouch
          @click="saveFromModal">
          <icon-bookmark-plus :size="14" aria-hidden="true" />
          <span>沉淀至知识库</span>
        </actionButton>
        <actionButton variant="secondary" size="small" compactTouch @click="modalOpen = false">
          关闭
        </actionButton>
      </template>
    </modalDialog>
  </article>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconArrowsMaximize,
  IconArrowUpRight,
  IconAtom,
  IconBookmarkPlus,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconCopy,
  IconCornerDownRight,
  IconGavel,
  IconGitCompare,
  IconLink,
  IconListDetails,
  IconMessageForward,
  IconX,
} from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import type {
  RoundtableIterationTurn,
  RoundtableOpeningMode,
  RoundtableSeatMeta,
  RoundtableSeatState,
  RoundtableTurnData,
  RoundtableVote,
} from "../../api";
import { createModelLabeler } from "../../format";
import { useScienceHost } from "../../host";
import { roundtableSeatColorIndex, thinkingLevelLabels } from "../../presets";
import {
  formatQuoteTooltip,
  quoteShortBadge,
  splitTrailingQuote,
  stripQuotedPromptTail,
  type ScienceQuote,
} from "../../quote";

const {
  availableModels,
  toast,
  writeClipboardText,
  components: { spinnerIcon, actionButton, messageMarkdown, modalDialog, thinkingOrb },
} = useScienceHost();

const props = defineProps<{
  directory: string;
  turn: RoundtableTurnData;
  quotes?: readonly ScienceQuote[];
}>();

// 历史轮次没有保存模型显示名，按当前模型列表补；同一模型在不同分组时另显示分组标签，名称过长截断时分组仍可见。
const modelLabeler = computed(() => createModelLabeler(availableModels.value));
function modelLabelFor(modelId: string) {
  return modelLabeler.value.labelOf(modelId);
}
function modelNameFor(modelId: string, savedLabel?: string) {
  const info = modelLabeler.value.describe(modelId);
  return info.known ? info.name : savedLabel || info.name;
}
function modelGroupFor(modelId: string) {
  return modelLabeler.value.describe(modelId).group;
}

const emit = defineEmits<{
  mentionSeat: [seat: RoundtableSeatState];
  openQuote: [quote: ScienceQuote];
  saveCard: [payload: {
    title: string;
    content: string;
    entryId?: string;
    seats: RoundtableSeatMeta[];
    voteSummary?: string;
  }];
  convertToSuggestions: [payload: {
    synthesisContent: string;
    entryId?: string;
  }];
}>();

type ModalTarget =
  | { kind: "seat"; seatId: string }
  | { kind: "review"; seatId: string }
  | { kind: "synthesis" }
  | { kind: "followUp"; followUpId: string };

const modalOpen = ref(false);
const modalTarget = ref<ModalTarget | null>(null);

function openModal(target: ModalTarget) {
  modalTarget.value = target;
  modalOpen.value = true;
}

const iterationsList = computed<RoundtableIterationTurn[]>(() => {
  if (props.turn.iterations?.length) {
    return props.turn.iterations;
  }
  return [
    {
      iteration: 1,
      consensusReached: Boolean(props.turn.converged),
      seats: props.turn.seats,
    },
  ];
});

const maxIter = computed(() => Math.max(1, props.turn.maxIterations ?? iterationsList.value.length));
const showIterationBar = computed(() => iterationsList.value.length > 1 || maxIter.value > 1);
const openingMode = computed<RoundtableOpeningMode>(() => props.turn.openingMode ?? "parallel");
const isRunning = computed(
  () =>
    props.turn.status === "blind"
    || props.turn.status === "revise"
    || props.turn.status === "review"
    || props.turn.status === "synthesis",
);

const selectedIterationNum = ref<number>(iterationsList.value[iterationsList.value.length - 1]?.iteration ?? 1);
const userPinnedIteration = ref(false);

watch(
  () => props.turn.roundId,
  () => {
    userPinnedIteration.value = false;
    selectedIterationNum.value = iterationsList.value[iterationsList.value.length - 1]?.iteration ?? 1;
  },
);

watch(
  () => [iterationsList.value.length, props.turn.currentIteration] as const,
  () => {
    const latestIter = iterationsList.value[iterationsList.value.length - 1]?.iteration ?? 1;
    if (!userPinnedIteration.value || !iterationsList.value.some(it => it.iteration === selectedIterationNum.value)) {
      selectedIterationNum.value = latestIter;
    }
  },
);

function selectIteration(iterationNum: number) {
  selectedIterationNum.value = iterationNum;
  const latestIter = iterationsList.value[iterationsList.value.length - 1]?.iteration ?? 1;
  userPinnedIteration.value = isRunning.value && iterationNum !== latestIter;
}

const activeIteration = computed<RoundtableIterationTurn>(() =>
  iterationsList.value.find(it => it.iteration === selectedIterationNum.value)
  ?? iterationsList.value[iterationsList.value.length - 1]
  ?? { iteration: 1, consensusReached: false, seats: props.turn.seats },
);

const displaySeats = computed(() => activeIteration.value.seats);
const displayIterationNum = computed(() => activeIteration.value.iteration);
const isViewingLatestIteration = computed(
  () => displayIterationNum.value === (iterationsList.value[iterationsList.value.length - 1]?.iteration ?? 1),
);

const completedIterationsCount = computed(() =>
  Math.max(props.turn.completedIterations ?? 0, iterationsList.value.length),
);

const reachedIterationLimit = computed(() =>
  props.turn.status === "done"
  && maxIter.value > 1
  && props.turn.enablePeerReview !== false
  && !props.turn.converged
  && (props.turn.stopOnConsensus ?? true)
  && completedIterationsCount.value >= maxIter.value,
);

const stage1IndexLabel = computed(() =>
  showIterationBar.value ? `第 ${displayIterationNum.value} 轮 · 阶段 1` : "阶段 1",
);

const stage1Title = computed(() => {
  if (displayIterationNum.value > 1) return "修订迭代";
  return openingMode.value === "sequential" ? "顺序接力" : "并发独立盲答";
});

const stage1Sub = computed(() => {
  const countPart = `${displaySeats.value.length} 个席位`;
  if (displayIterationNum.value > 1) {
    return `${countPart} · 基于上轮观点修订 · 点击卡片弹窗查看全文`;
  }
  if (openingMode.value === "sequential") {
    return `${countPart} · 依次参考前席发言 · 点击卡片弹窗查看全文`;
  }
  return `${countPart} · 点击卡片弹窗查看全文`;
});

const stage2IndexLabel = computed(() =>
  showIterationBar.value ? `第 ${displayIterationNum.value} 轮 · 阶段 2` : "阶段 2",
);

const stage3IndexLabel = computed(() => {
  if (showIterationBar.value) return "终局 · 主持收束";
  return props.turn.enablePeerReview ? "阶段 3 · 主持收束" : "阶段 2 · 主持收束";
});

function seatWaitingText(status: RoundtableSeatState["status"]): string {
  if (status === "thinking") {
    if (displayIterationNum.value > 1) return "结合上轮修订推演中…";
    return openingMode.value === "sequential" ? "承接前席推演中…" : "独立思考推演中…";
  }
  return openingMode.value === "sequential" && displayIterationNum.value === 1
    ? "等待前席发言完成…"
    : "等待开始推演…";
}

const activeModalSeat = computed(() => {
  if (!modalTarget.value || (modalTarget.value.kind !== "seat" && modalTarget.value.kind !== "review")) return null;
  const targetId = modalTarget.value.seatId;
  return displaySeats.value.find(s => s.seatId === targetId) ?? null;
});

const activeModalFollowUp = computed(() => {
  if (modalTarget.value?.kind !== "followUp") return null;
  const targetId = modalTarget.value.followUpId;
  return props.turn.followUps.find(f => f.id === targetId) ?? null;
});

const modalTitle = computed(() => {
  if (!modalTarget.value) return "圆桌回复详情";
  const iterSuffix = showIterationBar.value ? `（第 ${displayIterationNum.value} 轮）` : "";
  if (modalTarget.value.kind === "seat" && activeModalSeat.value) {
    const phaseLabel = displayIterationNum.value > 1
      ? "修订迭代"
      : openingMode.value === "sequential"
      ? "顺序接力"
      : "独立盲答";
    return `@${activeModalSeat.value.roleName} · ${phaseLabel}${iterSuffix}`;
  }
  if (modalTarget.value.kind === "review" && activeModalSeat.value) {
    return `@${activeModalSeat.value.roleName} · 匿名交叉评议${iterSuffix}`;
  }
  if (modalTarget.value.kind === "synthesis") return "主持结构化收束";
  if (modalTarget.value.kind === "followUp" && activeModalFollowUp.value) return `@${activeModalFollowUp.value.targetSeatName} · 定向续答`;
  return "圆桌回复详情";
});

const modalModelId = computed(() => {
  if (!modalTarget.value) return "";
  if ((modalTarget.value.kind === "seat" || modalTarget.value.kind === "review") && activeModalSeat.value) return activeModalSeat.value.modelId;
  if (modalTarget.value.kind === "synthesis") return props.turn.moderator.modelId;
  if (modalTarget.value.kind === "followUp" && activeModalFollowUp.value) return activeModalFollowUp.value.modelId;
  return "";
});

const modalMetaLabel = computed(() => {
  if (!modalTarget.value) return "";
  if ((modalTarget.value.kind === "seat" || modalTarget.value.kind === "review") && activeModalSeat.value) {
    const label = activeModalSeat.value.modelLabel || modelLabelFor(activeModalSeat.value.modelId);
    return `${label} · 思考:${thinkingLevelLabels[activeModalSeat.value.thinkingLevel]}`;
  }
  if (modalTarget.value.kind === "synthesis") {
    const label = props.turn.moderator.modelLabel || modelLabelFor(props.turn.moderator.modelId);
    return `${label} · 思考:${thinkingLevelLabels[props.turn.moderator.thinkingLevel]}`;
  }
  if (modalTarget.value.kind === "followUp" && activeModalFollowUp.value) {
    return `${modelLabelFor(activeModalFollowUp.value.modelId)} · 思考:${thinkingLevelLabels[activeModalFollowUp.value.thinkingLevel]}`;
  }
  return "";
});

const modalCopyText = computed(() => {
  if (!modalTarget.value) return "";
  if (modalTarget.value.kind === "seat") return activeModalSeat.value?.content ?? "";
  if (modalTarget.value.kind === "review") return activeModalSeat.value?.reviewContent || activeModalSeat.value?.voteReason || "";
  if (modalTarget.value.kind === "synthesis") return props.turn.moderator.content || synthesisPreviewText.value;
  if (modalTarget.value.kind === "followUp") return activeModalFollowUp.value?.content ?? "";
  return "";
});

const canSaveFromModal = computed(() => {
  if (!modalTarget.value) return false;
  if (modalTarget.value.kind === "seat") return Boolean(activeModalSeat.value?.content);
  if (modalTarget.value.kind === "synthesis") return Boolean(props.turn.moderator.content || props.turn.moderator.consensus?.length);
  if (modalTarget.value.kind === "followUp") return Boolean(activeModalFollowUp.value?.content);
  return false;
});

function mentionFromModal(seat: RoundtableSeatState) {
  modalOpen.value = false;
  emit("mentionSeat", seat);
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);

async function copyModalContent() {
  if (!modalCopyText.value) return;
  try {
    if (isLinux && writeClipboardText) await writeClipboardText(modalCopyText.value);
    else await navigator.clipboard.writeText(modalCopyText.value);
    toast.success("已复制回复内容");
  } catch {
    toast.error("复制失败");
  }
}

function saveFromModal() {
  if (!modalTarget.value) return;
  if (modalTarget.value.kind === "seat" && activeModalSeat.value?.content) {
    const seat = activeModalSeat.value;
    modalOpen.value = false;
    emit("saveCard", {
      title: `${seat.roleName}观点沉淀`,
      content: seat.content,
      entryId: props.turn.entryId || undefined,
      seats: [{ seatId: seat.seatId, roleName: seat.roleName, modelId: seat.modelId, thinkingLevel: seat.thinkingLevel }],
    });
    return;
  }
  if (modalTarget.value.kind === "synthesis") {
    modalOpen.value = false;
    saveSynthesisCard();
    return;
  }
  if (modalTarget.value.kind === "followUp" && activeModalFollowUp.value?.content) {
    const fu = activeModalFollowUp.value;
    modalOpen.value = false;
    emit("saveCard", {
      title: `${fu.targetSeatName}定向续答沉淀`,
      content: fu.content,
      entryId: props.turn.entryId || undefined,
      seats: [{ seatId: fu.targetSeatId, roleName: fu.targetSeatName, modelId: fu.modelId, thinkingLevel: fu.thinkingLevel }],
    });
  }
}

// 划词插话把引用拼在末尾，插话轨迹只显示问题，引用收成单行。
function steerParts(content: string, quoteCount?: number): { text: string; quote: string } {
  if (quoteCount && quoteCount >= 1) {
    return { text: stripQuotedPromptTail(content, quoteCount), quote: "" };
  }
  return splitTrailingQuote(content) ?? { text: content, quote: "" };
}

function plainSnippet(raw?: string, maxLen = 160): string {
  if (!raw) return "";
  const cleaned = raw
    .replace(/```[\s\S]*?```/g, " [代码] ")
    .replace(/[#>*`[\]()_~|]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  return cleaned.length > maxLen ? `${cleaned.slice(0, maxLen)}…` : cleaned;
}

const synthesisPreviewText = computed(() => {
  if (props.turn.moderator.content) return plainSnippet(props.turn.moderator.content, 200);
  if (props.turn.moderator.consensus?.length) return plainSnippet(props.turn.moderator.consensus.join("；"), 200);
  return "";
});

const reviewSeats = computed(() =>
  displaySeats.value.filter(seat => seat.reviewContent || seat.vote || seat.voteReason),
);

const hasReviewPhase = computed(() => {
  if (!props.turn.enablePeerReview) return false;
  if (reviewSeats.value.length > 0) return true;
  if (!isViewingLatestIteration.value) return false;
  return props.turn.status === "review" || props.turn.status === "synthesis" || props.turn.status === "done";
});

const voteCounts = computed(() => {
  const counts = { approve: 0, reserve: 0, reject: 0 };
  for (const seat of displaySeats.value) {
    if (seat.vote) counts[seat.vote] += 1;
  }
  return counts;
});

const totalVotes = computed(() => voteCounts.value.approve + voteCounts.value.reserve + voteCounts.value.reject);

const voteBarAriaLabel = computed(() =>
  `赞成 ${voteCounts.value.approve} 票，保留 ${voteCounts.value.reserve} 票，反对 ${voteCounts.value.reject} 票`,
);

const isSynthesisSkipped = computed(
  () => props.turn.enableSynthesis === false || props.turn.moderator.status === "skipped",
);

const hasAnyFinalSeatContent = computed(() =>
  props.turn.seats.some(seat => seat.content.trim().length > 0),
);

const hasSynthesisPhase = computed(
  () =>
    !isSynthesisSkipped.value
    && (
      props.turn.status === "synthesis"
      || props.turn.status === "done"
      || Boolean(props.turn.moderator.content || props.turn.moderator.thinking || props.turn.moderator.consensus?.length)
    ),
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
  const idx = displaySeats.value.findIndex(seat => seat.seatId === seatId);
  if (idx >= 0) return seatBadgeStyleByIndex(idx);
  const fallbackIdx = props.turn.seats.findIndex(seat => seat.seatId === seatId);
  return seatBadgeStyleByIndex(fallbackIdx >= 0 ? fallbackIdx : 0);
}

function reviewSnippet(seat: RoundtableSeatState): string {
  const raw = (seat.voteReason || seat.reviewContent || "")
    .replace(/[#>*`[\]()_~]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (!raw) return "点击弹窗查看评审详情";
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

function buildSynthesisMarkdown(): string {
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
  return sections.join("\n\n");
}

function emitConvertToSuggestions() {
  const synthesisContent = buildSynthesisMarkdown().trim();
  if (!synthesisContent) return;
  modalOpen.value = false;
  emit("convertToSuggestions", {
    synthesisContent,
    entryId: props.turn.entryId || undefined,
  });
}

function buildRoundtableCardMarkdown(): string {
  const synthesisMd = buildSynthesisMarkdown().trim();
  if (synthesisMd) return synthesisMd;
  return props.turn.seats
    .filter(seat => seat.content.trim().length > 0)
    .map(seat => `## @${seat.roleName}\n\n${seat.content.trim()}`)
    .join("\n\n");
}

function saveSynthesisCard() {
  const content = buildRoundtableCardMarkdown();
  if (!content) return;
  const finalSeats = props.turn.seats;
  const finalCounts = { approve: 0, reserve: 0, reject: 0 };
  for (const seat of finalSeats) {
    if (seat.vote) finalCounts[seat.vote] += 1;
  }
  const voteSummary = props.turn.enablePeerReview
    ? `赞成 ${finalCounts.approve} / 保留 ${finalCounts.reserve} / 反对 ${finalCounts.reject}`
    : "无互评表决";

  emit("saveCard", {
    title: isSynthesisSkipped.value ? "圆桌研讨观点汇总卡" : "圆桌收束结论卡",
    content,
    entryId: props.turn.entryId || undefined,
    seats: finalSeats.map(s => ({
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

  .roundtableBoundQuotes {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .boundHeader {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
    }

    .boundQuoteList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
    }

    .boundQuoteCard {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      width: 100%;
      padding: var(--uiSpace6) var(--uiSpace8);
      border: 0;
      border-left: 2px solid var(--uiBorderControl);
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgElevated);
      box-shadow: none;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontCaption);
      text-align: left;
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover { background: var(--uiBrandTint); }
      &:active { transform: scale(0.99); }

      .boundCardTop {
        display: flex;
        align-items: center;
        gap: var(--uiSpace4);
        min-width: 0;
      }

      .pillIdx { flex-shrink: 0; font-weight: 600; color: var(--uiBrandText); }
      .pillSource { flex-shrink: 0; font-weight: 500; color: var(--uiBrandText); white-space: nowrap; }
      .pillExcerpt {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        color: var(--uiTextSecondary);
      }
      .pillArrow { flex-shrink: 0; color: var(--uiTextTertiary); opacity: 0.75; }

      .boundCardComment {
        display: flex;
        align-items: flex-start;
        gap: var(--uiSpace4);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);

        .commentArrow {
          flex-shrink: 0;
          margin-top: 3px;
          color: var(--uiBrandText);
        }

        .commentText {
          display: -webkit-box;
          flex: 1;
          min-width: 0;
          overflow: hidden;
          -webkit-box-orient: vertical;
          -webkit-line-clamp: 2;
        }
      }
    }
  }

  .fuBoundQuotes {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace4);
    margin-bottom: var(--uiSpace6);

    .fuBoundPill {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      max-width: 100%;
      height: 22px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiBrandText);
      font-size: var(--uiFontCaption);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover { background: var(--uiBrandTint); }
      &:active { transform: scale(0.97); }

      .pillIdx { font-weight: 600; }
      .pillSource { font-weight: 500; white-space: nowrap; }
      .fuComment {
        overflow: hidden;
        color: var(--uiTextPrimary);
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
  }

  .iterationBar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding: var(--uiSpace6) var(--uiSpace10);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .iterationTabs {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace4);

      .iterationTabBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 24px;
        padding: 0 var(--uiSpace10);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        white-space: nowrap;
        cursor: pointer;
        user-select: none;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          color: var(--uiTextPrimary);
        }

        &[aria-selected="true"] {
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
          font-weight: 600;
        }

        .iterConsensusTag {
          display: inline-flex;
          align-items: center;
          gap: 2px;
          color: var(--uiSuccessText);
          font-weight: 600;
        }
      }
    }

    .iterationStatusBadges {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      margin-left: auto;
    }
  }

  .roundMetaBadge {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    height: 20px;
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-weight: 600;
    white-space: nowrap;

    &.success {
      background: var(--uiSuccessTint);
      color: var(--uiSuccessText);
    }

    &.info {
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
    }

    &.neutral {
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
    }
  }

  .workflowRuleBadge {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    height: 20px;
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-weight: 500;
    white-space: nowrap;
  }

  .synthesisSkippedBar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .skippedMeta {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      .skippedIcon {
        color: var(--uiTextTertiary);
      }
    }
  }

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
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: var(--uiSpace12);
  }

  .seatAnswerCard,
  .reviewSummaryCard,
  .followUpCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    box-shadow: none;
  }

  .clickableCard {
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationSpringGentle) var(--uiSpringGentle);

    &:hover {
      background: var(--uiFillDefault);
      transform: translateY(-2px);
    }

    &:active {
      transform: scale(0.985);
      transition-duration: var(--uiDurationInstant);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .cardPreviewText {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    display: -webkit-box;
    -webkit-line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  .cardFootRow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    margin-top: auto;

    .expandHint {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }
  }

  .synthesisMetaPills {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);

    .metaTag {
      padding: var(--uiSpace2) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      font-weight: 500;
    }
  }

  .reviewOpenIcon {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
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
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
  }

  .modelGroup {
    flex-shrink: 0;
    max-width: 96px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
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

  .seatStatePill {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    margin-left: auto;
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
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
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
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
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
    gap: var(--uiSpace10);
    padding: var(--uiSpace6) 0 var(--uiSpace6) 2px;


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
      flex-direction: column;
      gap: var(--uiSpace4);
      padding: var(--uiSpace6) var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiInfoTint);
      color: var(--uiInfoText);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);

      .steerMainRow {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;
      }

      .steerKind { font-weight: 600; flex-shrink: 0; }
      .steerText { min-width: 0; overflow-wrap: anywhere; }

      .steerQuote {
        flex: 0 1 auto;
        min-width: 0;
        max-width: 50%;
        padding-left: var(--uiSpace6);
        overflow: hidden;
        border-left: 2px solid currentColor;
        font-family: var(--uiFontSerif);
        opacity: 0.8;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .steerQuotes {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace4);
      }

      .steerQuoteChip {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        max-width: 100%;
        height: 22px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover { background: var(--uiBrandTint); }
        &:active { transform: scale(0.97); }

        .pillIdx { font-weight: 600; color: var(--uiBrandText); }
        .pillSource { font-weight: 500; color: var(--uiBrandText); white-space: nowrap; }
        .steerQuoteComment {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }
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
    box-shadow: var(--uiShadowFloat);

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

      .synthesisHeadActions {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: var(--uiSpace6);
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

.rtModalHeader {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  text-align: left;

  .rtModalSubMeta {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }
}

.rtModalContainer {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;

  .rtModalIterTabs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace4);

    .rtModalIterBtn {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      height: 24px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &[aria-selected="true"] {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
        font-weight: 600;
      }

      .iterCheckIcon {
        color: var(--uiSuccessText);
      }
    }
  }

  .rtModalTabs {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);

    .rtModalTabBtn {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      height: 28px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      .tabDot {
        width: 7px;
        height: 7px;
        border-radius: var(--uiRadiusFull);
        flex-shrink: 0;
      }

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &[aria-selected="true"] {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
        font-weight: 600;
      }
    }
  }

  .rtModalBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    max-height: 66vh;
    overflow-y: auto;
    padding-right: var(--uiSpace4);
    text-align: left;

    .reviewModalMeta {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);

      .targetScheme {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
        font-weight: 500;
      }

      .votePill {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace2);
        height: 20px;
        padding: 0 var(--uiSpace8);
        border-radius: var(--uiRadiusFull);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 600;

        &[data-vote="approve"] { background: var(--uiSuccessTint); color: var(--uiSuccessText); }
        &[data-vote="reserve"] { background: var(--uiWarningTint); color: var(--uiWarningText); }
        &[data-vote="reject"] { background: var(--uiDangerTint); color: var(--uiDangerText); }
      }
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
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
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
      gap: var(--uiSpace10);
      padding: var(--uiSpace6) 0 var(--uiSpace6) 2px;


      .pulseLabel {
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        color: var(--uiTextTertiary);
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

    .modalVoteReason {
      margin: 0;
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }

    .modalMarkdownBody {
      min-width: 0;
      font-size: var(--uiFontProse);
      line-height: var(--uiLineProse);
      text-wrap: pretty;
      text-autospace: normal;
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
            width: max-content;
            min-width: 100%;
            border-collapse: collapse;
            font-size: var(--uiFontLabel);
            line-height: var(--uiLineLabel);

            th,
            td {
              padding: var(--uiSpace6) var(--uiSpace8);
              text-align: left;
              border-bottom: 1px solid var(--uiBorderSubtle);
              vertical-align: top;
              max-width: 300px;
            }

            tbody tr:last-child td { border-bottom: 0; }
            th { color: var(--uiTextSecondary); font-weight: 600; white-space: nowrap; }
          }
        }
      }
    }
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

@keyframes rtShimmer {
  0% { background-position: 100% 0; }
  100% { background-position: -100% 0; }
}

@media (prefers-reduced-motion: reduce) {
  .spin,
  .seatProgressTrack .seatProgressFill,
  .thinkingPulse .pulseLabel {
    animation: none;
  }

  .clickableCard,
  .seatMentionBtn,
  .boundQuoteCard,
  .fuBoundPill,
  .steerQuoteChip,
  .iterationTabBtn,
  .rtModalIterBtn {
    transition: none;
  }

  .thinkingPulse .pulseLabel {
    background: none;
    -webkit-text-fill-color: currentColor;
  }
}
</style>

<template>
  <div class="messageViewport" :class="{ hasLocator: showLocator, locatorAside: showLocator && Boolean(locatorHost) }" :style="{ marginBottom: `${-(bottomInset ?? 0)}px`, '--bottomInset': `${bottomInset ?? 0}px` }">
    <div ref="messageList" class="messageList" role="region" aria-label="对话消息" :aria-busy="!messageListInitialized" :data-harness-quote-root="scope.surface === 'harness' ? '1' : undefined" tabindex="0">
      <div v-if="!messages.length && !disabled" class="chatEntry assistant">
        <section v-if="scope.kind === 'bot'" class="botIntro" aria-label="开始对话" :aria-busy="intro?.loading || undefined">
          <template v-if="intro?.greeting">
            <!-- 开场白流式生成时招呼先出来，推荐逐条补上；生成完之前推荐不可点，也不显示“其他”。 -->
            <p class="introGreeting">{{ intro.greeting }}</p>
            <div v-if="intro.suggestions?.length" class="introCard" role="group" aria-labelledby="introQuestion">
              <p id="introQuestion" class="introQuestion">你最想让我先帮你做哪件事？</p>
              <button v-for="(item, index) in intro.loading ? intro.suggestions : [...intro.suggestions, '']" :key="index" type="button" class="introOption" :style="{ '--optionIndex': index }" :class="{ other: !item }" :disabled="locked || intro.loading" @click="item ? emit('sendPrompt', item) : emit('fillPrompt', '')">
                <span class="optionKey" aria-hidden="true">{{ String.fromCharCode(65 + index) }}</span>
                <span>{{ item || "其他" }}</span>
              </button>
            </div>
          </template>
          <p v-else-if="intro?.loading" class="introStatus" role="status" aria-busy="true">正在准备开场…</p>
          <p v-else-if="intro?.error" class="introStatus" role="alert">
            {{ intro.error }}
            <actionButton compactTouch @click="emit('retryIntro')">重试</actionButton>
          </p>
        </section>
        <section v-else-if="scope.surface === 'harness'" class="harnessWelcome" aria-label="开始编程对话" data-quote-skip="1">
          <span class="harnessWelcomeIcon" aria-hidden="true">
            <icon-terminal-2 :size="24" />
          </span>
          <h3>Coda Harness</h3>
          <p>直接在当前项目目录中阅读代码、编辑文件并运行终端命令。输入需求开始，或使用 @ 引用上下文、/ 选择操作或技能。</p>
        </section>
        <section v-else class="welcomeMessage" aria-label="开始新对话">
          <div class="welcomeHeader">
            <div>
              <p class="welcomeLabel">你好，我是 Coda Bot 助手</p>
              <h3>从一个想法开始</h3>
            </div>
          </div>
          <p class="welcomeDescription">聊聊你的故事、画面或镜头，让我们一起把想法落到工作台上。</p>
          <div class="welcomeSuggestions">
            <button v-for="item in welcomeSuggestions" :key="item.label" type="button" class="welcomeSuggestion" :disabled="locked" :aria-label="`填入提示：${item.label}`" @click="emit('fillPrompt', item.prompt)">
              <component :is="item.icon" :size="19" aria-hidden="true" />
              <span class="suggestionContent"><strong>{{ item.label }}</strong><span>{{ item.description }}</span></span>
              <icon-arrow-up-right class="suggestionArrow" :size="15" aria-hidden="true" />
            </button>
          </div>
        </section>
      </div>
      <div class="messageSpace" :style="{ height: `${messageTotalSize}px`, visibility: messageListInitialized ? undefined : 'hidden' }">
        <!-- 行放在轨道里：顶起与飞入的位移动画作用在轨道上，外层裁剪，位移不会撑大滚动高度。 -->
        <div ref="messageTrack" class="messageTrack">
          <div
            v-for="{ item, row } in visibleMessages"
            :key="item.id"
            :ref="measureMessage"
            :data-index="row.index"
            :data-message-id="item.id"
            :data-live-message="item.streaming || item.id === browserMessages.liveMessageId || undefined"
            class="messageRow"
            :style="{ transform: `translateY(${row.start}px)` }"
            :class="{ userMessage: item.role === 'user' && !item.relay && !item.link && !item.goalRound, editingMessage: editingId === item.id, enteringMessage: enteringIds.has(item.id), flyingMessage: flyingIds.has(item.id), streamingMessage: scope.kind === 'bot' && item.streaming }">
            <div v-if="timeLabels.has(item.id)" class="messageTime">{{ timeLabels.get(item.id) }}</div>
            <div
              v-if="item.goalRound"
              class="goalRoundDivider"
              role="separator"
              data-quote-skip="1"
              :aria-label="`自动续跑，第 ${item.goalRound.roundIndex}/${item.goalRound.maxGoalRounds} 轮`"
              @vue:updated="measureMessage($event.el?.parentElement ?? null)"
              @animationend.self="settle">
              <span class="goalRoundLine" aria-hidden="true" />
              <span class="goalRoundBadge">
                <icon-repeat :size="14" aria-hidden="true" />
                <span>自动续跑 · 第 {{ item.goalRound.roundIndex }}/{{ item.goalRound.maxGoalRounds }} 轮</span>
              </span>
              <span class="goalRoundLine" aria-hidden="true" />
            </div>
            <div v-else class="chatEntry" :class="item.relay || item.link ? 'relay' : item.role" :data-quote-role="item.role === 'user' && !item.relay && !item.link ? 'user' : 'assistant'" :data-quote-message-id="item.id" @vue:updated="measureMessage($event.el?.parentElement ?? null)" @animationend.self="settle">
              <div class="chatDetail">
                <div v-if="item.streaming && !compacting && !item.parts?.some(part => part.type === 'tool' || part.content)" class="streamingIndicator" role="status" aria-label="正在思考" data-quote-skip="1">
                  <thinkingOrb />
                  <span class="thinkingLabel">正在思考…</span>
                </div>
                <div class="messageContent">
                  <div v-if="item.report" class="reportHeader" data-quote-skip="1"><icon-users-group :size="14" />{{ item.report.kind === "group" ? `在群聊「${item.report.name}」里被叫到` : `${item.report.name} 上报` }}</div>
                  <div v-if="item.relay" class="relayHeader" data-quote-skip="1">
                    <component :is="item.relay.kind === 'timer' ? IconClock : IconMessageForward" :size="14" aria-hidden="true" />
                    <span>{{ relayLabel(item.relay) }}</span>
                  </div>
                  <div v-if="item.directTo" class="reportHeader" data-quote-skip="1"><icon-at :size="14" aria-hidden="true" />只对 {{ item.directTo.name }} 说</div>
                  <div v-if="item.link" class="relayHeader" data-quote-skip="1">
                    <icon-plug-connected :size="14" aria-hidden="true" />
                    <span>来自远端 · {{ item.link.source }}{{ item.link.kind === "ask" ? " · 等回复" : "" }}</span>
                  </div>
                  <div v-if="item.memberSpeaker" class="memberStatusMessage">
                    <button
                      type="button"
                      class="memberAvatar"
                      :data-member-file="item.memberSpeaker.file"
                      :aria-label="`打开和 ${item.memberSpeaker.name} 的对话`"
                      :title="`左键打开对话，右键 @${item.memberSpeaker.name} 或查看详情`">
                      <botAvatar :file="item.memberSpeaker.file" :size="28" />
                    </button>
                    <div class="memberBubbles">
                      <div
                        v-for="(segment, segIndex) in splitMemberBubbles(item)"
                        :key="segIndex"
                        class="memberBody"
                        :style="{ '--bubbleIndex': Math.min(segIndex, 8) }">
                        <span v-if="segIndex === 0" class="memberName">{{ item.memberSpeaker.name }}</span>
                        <messageMarkdown :content="segment" :directory="directory" :workspace="resolveMemberBot(item.memberSpeaker.file)?.workspace" :storeId="resolveMemberBot(item.memberSpeaker.file)?.storeId" />
                      </div>
                    </div>
                  </div>
                  <template v-else>
                    <template v-for="block in buildVisibleBlocks(item)" :key="block.key">
                      <div v-if="block.kind === 'noticeGroup'" class="botNoticeGroup" :data-status="noticeGroupStatus(block.parts)">
                        <button
                          type="button"
                          class="noticeGroupToggle"
                          :aria-expanded="isNoticeGroupExpanded(block.key)"
                          @click="toggleNoticeGroup(block.key, $event)">
                          <span class="noticeGroupCount">{{ isNoticeGroupExpanded(block.key) ? `收起 ${block.parts.length} 条提醒` : `已折叠 ${block.parts.length} 条提醒` }}</span>
                          <span v-if="!isNoticeGroupExpanded(block.key) && latestNoticeLabel(block.parts)" class="noticeGroupLatest">{{ latestNoticeLabel(block.parts) }}</span>
                          <component :is="isNoticeGroupExpanded(block.key) ? IconChevronUp : IconChevronDown" class="noticeGroupChevron" :size="13" aria-hidden="true" />
                        </button>
                        <div v-if="isNoticeGroupExpanded(block.key)" class="noticeGroupItems">
                          <toolMessage
                            v-for="noticePart in block.parts"
                            :key="noticePart.id"
                            v-model:collapsed="noticePart.collapsed"
                            :tool="noticePart.tool"
                            :durationMs="noticePart.durationMs"
                            :directory="directory"
                            @copy="emit('copy', $event)" />
                        </div>
                      </div>
                      <div v-else-if="block.kind === 'harnessProcess'" class="harnessTimeline" :data-status="block.summary.status">
                        <button
                          type="button"
                          class="harnessTimelineToggle"
                          data-quote-skip="1"
                          :aria-expanded="isTimelineExpanded(block.key)"
                          @click="toggleTimeline(block.key, $event)">
                          <span class="timelineLeading">
                            <span v-if="block.summary.status === 'running'" class="timelinePulseDot" aria-hidden="true" />
                            <icon-alert-circle v-else-if="block.summary.status === 'error'" class="timelineStatusIcon error" :size="15" aria-hidden="true" />
                            <icon-atom v-else-if="block.summary.toolCount === 0" class="timelineStatusIcon done" :size="15" aria-hidden="true" />
                            <icon-circle-check v-else class="timelineStatusIcon done" :size="15" aria-hidden="true" />
                            <span class="processTickerViewport">
                              <transition name="processStatusRoll">
                                <span :key="block.summary.tickerKey" class="processTickerLine">
                                  <span class="timelineTitle" :class="{ shimmer: block.summary.status === 'running' }">
                                    {{ block.summary.headline }}
                                  </span>
                                  <span
                                    v-if="!isTimelineExpanded(block.key) && block.summary.detail"
                                    class="timelineLatest"
                                    :class="{ proseSnippet: !block.summary.detailMono }"
                                    :title="block.summary.detail">
                                    {{ block.summary.detail }}
                                  </span>
                                </span>
                              </transition>
                            </span>
                          </span>
                          <span class="timelineStats">
                            <span v-if="block.summary.stepCountLabel" class="timelineDuration">{{ block.summary.stepCountLabel }}</span>
                            <span v-if="block.summary.hasDiff" class="timelineDiffStats">
                              <span v-if="block.summary.added > 0" class="diffAdded">+{{ block.summary.added }}</span>
                              <span v-if="block.summary.removed > 0" class="diffRemoved">-{{ block.summary.removed }}</span>
                            </span>
                            <span v-if="block.summary.durationLabel" class="timelineDuration">{{ block.summary.durationLabel }}</span>
                            <icon-chevron-right class="timelineChevron" :class="{ open: isTimelineExpanded(block.key) }" :size="14" aria-hidden="true" />
                          </span>
                        </button>
                        <div v-if="isTimelineExpanded(block.key)" class="harnessTimelineSteps">
                          <template v-if="block.items.length === 1">
                            <div v-if="block.items[0]!.kind === 'thinking'" class="processSingleThinking">
                              <messageMarkdown :content="block.items[0]!.part.content" :streaming="!!item.streaming" :directory="directory" />
                            </div>
                            <div v-else class="processSingleTool">
                              <toolMessage
                                :tool="block.items[0]!.part.tool"
                                :durationMs="block.items[0]!.part.durationMs"
                                :directory="directory"
                                inTimeline
                                @copy="emit('copy', $event)" />
                            </div>
                          </template>
                          <template v-else>
                            <div
                              v-for="step in block.items"
                              :key="step.key"
                              class="harnessTimelineStep"
                              :data-status="step.kind === 'tool' ? step.part.tool.status : (step.live ? 'running' : 'done')">
                              <template v-if="step.kind === 'thinking'">
                                <button
                                  type="button"
                                  class="timelineStepToggle"
                                  data-quote-skip="1"
                                  :aria-expanded="!(step.part.collapsed ?? true)"
                                  @click="toggleProcessPart(step.part, $event)">
                                  <span v-if="step.live" class="stepPulse" role="img" aria-label="正在思考" />
                                  <icon-atom v-else class="stepIcon" :size="14" aria-hidden="true" />
                                  <span class="stepName">{{ step.live ? "正在思考" : "思考" }}</span>
                                  <span v-if="(step.part.collapsed ?? true) && step.snippet" class="stepTarget proseSnippet" :title="step.snippet">{{ step.snippet }}</span>
                                  <span class="stepMeta">
                                    <span v-if="step.durationLabel" class="timelineDuration">{{ step.durationLabel }}</span>
                                    <icon-chevron-right class="stepChevron" :class="{ open: !(step.part.collapsed ?? true) }" :size="14" aria-hidden="true" />
                                  </span>
                                </button>
                                <div v-if="!(step.part.collapsed ?? true)" class="timelineStepBody processThinkingBody">
                                  <messageMarkdown :content="step.part.content" :streaming="!!item.streaming" :directory="directory" />
                                </div>
                              </template>
                              <template v-else>
                                <button
                                  type="button"
                                  class="timelineStepToggle"
                                  data-quote-skip="1"
                                  :aria-expanded="!(step.part.collapsed ?? true)"
                                  @click="toggleProcessPart(step.part, $event)">
                                  <span v-if="step.part.tool.status === 'running'" class="stepPulse" role="img" aria-label="执行中" />
                                  <component :is="timelineStepIcon(step.part.tool.name)" v-else class="stepIcon" :size="14" aria-hidden="true" />
                                  <span class="stepName">{{ step.part.tool.name || "工具调用" }}</span>
                                  <span v-if="step.target" class="stepTarget" :title="step.target">{{ step.target }}</span>
                                  <span class="stepMeta">
                                    <span v-if="step.diffCounts" class="timelineDiffStats">
                                      <span v-if="step.diffCounts.added > 0" class="diffAdded">+{{ step.diffCounts.added }}</span>
                                      <span v-if="step.diffCounts.removed > 0" class="diffRemoved">-{{ step.diffCounts.removed }}</span>
                                    </span>
                                    <span v-if="step.durationLabel" class="timelineDuration">{{ step.durationLabel }}</span>
                                    <span v-if="step.part.tool.status === 'error' || step.part.tool.status === 'interrupted'" class="stepStatus" :data-status="step.part.tool.status">
                                      {{ step.part.tool.status === 'error' ? '失败' : '已中断' }}
                                    </span>
                                    <icon-chevron-right class="stepChevron" :class="{ open: !(step.part.collapsed ?? true) }" :size="14" aria-hidden="true" />
                                  </span>
                                </button>
                                <div v-if="!(step.part.collapsed ?? true)" class="timelineStepBody">
                                  <toolMessage
                                    v-model:collapsed="step.part.collapsed"
                                    :tool="step.part.tool"
                                    :durationMs="step.part.durationMs"
                                    :directory="directory"
                                    inTimeline
                                    @copy="emit('copy', $event)" />
                                </div>
                              </template>
                            </div>
                          </template>
                        </div>
                      </div>
                      <messageMarkdown
                        v-else-if="block.kind === 'textBubble'"
                        class="botReplyBubble"
                        :class="{ livePopBubble: block.livePop }"
                        :content="block.content"
                        :streaming="block.streaming"
                        :directory="directory"
                        :generatedImage="singleGeneratedImage(item, block.partId)"
                        :data-streaming-bubble="block.streaming ? '1' : undefined"
                        :style="block.enterDelayMs ? { '--bubbleIndex': Math.min(block.bubbleIndex, 8), '--bubbleDelay': `${block.enterDelayMs}ms` } : { '--bubbleIndex': Math.min(block.bubbleIndex, 8) }"
                        @animationend.self="onBubbleAnimationEnd(item.id, block.key, $event)" />
                      <browserPanel
                        v-else-if="block.kind === 'browserPreview' && browserMessages.tools.has(item.id)"
                        class="browserPreview"
                        data-quote-skip="1"
                        :tools="browserMessages.tools.get(item.id)!"
                        :fallbackSessionId="browserMessages.fallbackSessionIds.get(item.id)"
                        :directory="directory"
                        :active="active"
                        :live="item.id === browserMessages.liveMessageId" />
                      <template v-else-if="block.kind === 'single'">
                        <div v-if="block.part.type === 'thinking' && block.part.content && scope.kind !== 'bot'" class="messageReasoning thinkingBlock" :class="{ live: isThinkingLive(item, block.part.id) }">
                          <button
                            type="button"
                            class="reasoningToggle"
                            data-quote-skip="1"
                            :aria-expanded="!(block.part.collapsed ?? true)"
                            @click="block.part.collapsed = !(block.part.collapsed ?? true)">
                            <icon-chevron-right class="expandIcon" :class="{ open: !(block.part.collapsed ?? true) }" :size="14" aria-hidden="true" />
                            <span class="reasoningHeader">
                              <span v-if="isThinkingLive(item, block.part.id)" class="reasoningPulse" aria-hidden="true" />
                              <icon-atom v-else class="reasoningIcon" :size="14" aria-hidden="true" />
                              <span class="reasoningLabel">{{ isThinkingLive(item, block.part.id) ? "正在思考" : "思考" }}</span>
                              <span v-if="block.part.duration !== undefined" class="thinkingDuration">{{ block.part.duration.toFixed(1) }} 秒</span>
                            </span>
                          </button>
                          <div v-if="!(block.part.collapsed ?? true)" class="reasoningBody">
                            <messageMarkdown :content="block.part.content" :streaming="!!item.streaming" :directory="directory" />
                          </div>
                        </div>
                        <toolMessage v-else-if="block.part.type === 'tool'" v-model:collapsed="block.part.collapsed" :tool="block.part.tool" :durationMs="block.part.durationMs" :todoPlan="block.todoPlan" :messageStreaming="block.messageStreaming" :directory="directory" @copy="emit('copy', $event)" />
                        <messageMarkdown v-else-if="block.part.type === 'text'" :content="block.part.content" :streaming="!!item.streaming" :directory="directory" :generatedImage="singleGeneratedImage(item, block.part.id)" />
                      </template>
                    </template>
                  </template>
                  <attachmentList v-if="item.attachments?.length" :attachments="item.attachments" :directory="directory" data-quote-skip="1" />
                  <div v-if="item.role === 'user'" class="messageText" :class="{ relayPrompt: item.relay?.kind === 'timer' }">
                    <template v-if="userQuoteParts(item)">
                      <div class="userQuoteList" aria-label="引用回复">
                        <div
                          v-for="(quoteItem, qIndex) in userQuoteParts(item)!.quotes"
                          :key="qIndex"
                          class="userQuoteCard">
                          <div class="userQuoteSource">
                            <span v-if="userQuoteParts(item)!.quotes.length > 1" class="userQuoteIndex tabularNums">#{{ qIndex + 1 }}</span>
                            <div class="userQuoteBody">
                              <p
                                class="userQuoteText"
                                :class="{ expanded: expandedUserQuotes.has(`${item.id}:${qIndex}`) }">
                                {{ quoteItem.text }}
                              </p>
                              <button
                                v-if="isLongQuoteText(quoteItem.text)"
                                type="button"
                                class="userQuoteToggle"
                                data-quote-skip="1"
                                :aria-expanded="expandedUserQuotes.has(`${item.id}:${qIndex}`)"
                                @click="toggleUserQuote(`${item.id}:${qIndex}`, $event)">
                                {{ expandedUserQuotes.has(`${item.id}:${qIndex}`) ? "收起" : "展开" }}
                              </button>
                            </div>
                          </div>
                          <div v-if="quoteItem.reply" class="userQuoteReply">
                            <icon-corner-down-right :size="13" class="userQuoteReplyIcon" aria-hidden="true" />
                            <span class="userQuoteReplyText">{{ quoteItem.reply }}</span>
                          </div>
                        </div>
                      </div>
                      <mentionContent
                        v-if="userQuoteParts(item)!.body"
                        :content="userQuoteParts(item)!.body"
                        :mentions="item.mentions"
                        :directory="directory" />
                    </template>
                    <mentionContent v-else :content="item.content" :mentions="item.mentions" :directory="directory" />
                  </div>
                  <div v-if="item.error" class="messageError" role="alert">{{ item.error }}</div>
                  <div v-else-if="item.cancelled" class="messageStatus" role="status" data-quote-skip="1">已停止生成</div>
                </div>
              </div>
            </div>
            <div v-if="!item.streaming && !item.goalRound" class="messageActions" data-quote-skip="1">
              <template v-if="editingId === item.id">
                <actionButton :disabled="busy || deletingId !== undefined || rewindingId !== undefined || forkingId !== undefined || voiceActive" @click="emit('cancelEdit')"><icon-x :size="14" aria-hidden="true" />取消</actionButton>
                <span class="editingHint">{{ scope.surface === 'harness' ? '正在下方改写' : '正在下方编辑' }}</span>
              </template>
              <template v-else-if="scope.surface === 'harness'">
                <template v-if="item.role === 'user' && !item.relay && !item.link">
                  <time v-if="harnessTime(item)" class="messageTimestamp tabularNums" :datetime="harnessTime(item)!.iso" :title="harnessTime(item)!.full">{{ harnessTime(item)!.short }}</time>
                  <actionButton v-if="copyText(item)" iconOnly aria-label="复制消息" title="复制" @click="emit('copy', mentionPlainText(copyText(item), item.mentions))"><icon-copy :size="14" aria-hidden="true" /></actionButton>
                  <actionButton v-if="!item.entryId && item.error" iconOnly :disabled="locked || remoteRunning" aria-label="重新发送" title="重新发送" @click="emit('resend', item)"><icon-refresh :size="14" aria-hidden="true" /></actionButton>
                  <actionButton v-if="!item.directTo" iconOnly :disabled="locked || remoteRunning" aria-label="改写消息" title="改写" @click="emit('edit', item)"><icon-pencil :size="14" aria-hidden="true" /></actionButton>
                  <actionButton v-if="!item.directTo && !isSubAgent && item.entryId" iconOnly :loading="rewindingId === item.id" :disabled="locked || remoteRunning" aria-label="回退到此消息前" title="回退" @click="emit('rewind', item)"><icon-arrow-back-up :size="14" aria-hidden="true" /></actionButton>
                </template>
                <template v-else>
                  <time v-if="harnessTime(item)" class="messageTimestamp tabularNums" :datetime="harnessTime(item)!.iso" :title="harnessTime(item)!.full">{{ harnessTime(item)!.short }}</time>
                  <actionButton v-if="copyText(item)" iconOnly aria-label="复制消息" title="复制" @click="emit('copy', mentionPlainText(copyText(item), item.mentions))"><icon-copy :size="14" aria-hidden="true" /></actionButton>
                  <actionButton v-if="item.role === 'assistant' && !item.report && !isNoticeMessage(item) && !isSubAgent && (item.entryId || item.replyTo)" iconOnly :loading="forkingId === item.id" :disabled="locked || remoteRunning" aria-label="从此回复创建对话分支" title="对话分支" @click="emit('fork', item)"><icon-git-fork :size="14" aria-hidden="true" /></actionButton>
                  <actionButton v-if="!item.report && !isNoticeMessage(item)" iconOnly :loading="deletingId === item.id" :disabled="locked || remoteRunning" aria-label="删除回复" title="删除" @click="emit('delete', item)"><icon-trash :size="14" aria-hidden="true" /></actionButton>
                </template>
              </template>
              <template v-else>
                <actionButton v-if="copyText(item)" iconOnly aria-label="复制消息" title="复制消息" @click="emit('copy', mentionPlainText(copyText(item), item.mentions))"><icon-copy :size="14" aria-hidden="true" /></actionButton>
                <actionButton v-if="item.role === 'user' && !item.relay && !item.link && !item.entryId && item.error" iconOnly :disabled="locked || remoteRunning" aria-label="重新发送" title="重新发送" @click="emit('resend', item)"><icon-refresh :size="14" aria-hidden="true" /></actionButton>
                <template v-if="item.role === 'user' && !item.relay && !item.link && !item.directTo">
                  <actionButton iconOnly :disabled="locked || remoteRunning" aria-label="编辑消息" title="编辑消息" @click="emit('edit', item)"><icon-pencil :size="14" aria-hidden="true" /></actionButton>
                </template>
                <actionButton v-if="!item.report && !isNoticeMessage(item)" iconOnly :loading="deletingId === item.id" :disabled="locked || remoteRunning" aria-label="删除消息" title="删除消息" @click="emit('delete', item)"><icon-trash :size="14" aria-hidden="true" /></actionButton>
              </template>
            </div>
          </div>
        </div>
      </div>
    </div>
    <transition name="scrollBottomPop">
      <actionButton v-if="messages.length && !atLatestMessage" class="scrollBottom" iconOnly size="medium" compactTouch aria-label="回到最新消息" title="回到最新消息" @click="scrollToBottom()"><icon-arrow-down :size="18" aria-hidden="true" /></actionButton>
    </transition>
    <teleport v-if="showLocator && (locatorHost || !scope.locatorHost)" :to="locatorHost" :disabled="!locatorHost">
      <chatLocator :items="locatorItems" :activeId="activeLocatorId" :style="{ '--bottomInset': `${bottomInset ?? 0}px` }" @select="scrollToMessage" />
    </teleport>
  </div>
</template>

<script lang="ts">
import { ref, shallowRef } from "vue";
import { builtinToolComponentNames } from "@/components/builtinTools/registry";

// 自定义卡片工具名决定哪些工具调用合并成居中提醒；各会话共用一份，避免每次打开会话先按默认值分组、读到后再重排行高。
const customCardTools = shallowRef<ReadonlySet<string>>(new Set(builtinToolComponentNames));
const customCardToolsReady = ref(false);
// 首次打开：行高测量就绪后再连续这么多帧不变才显示；异步内容迟迟不就位时最多隐藏这么久。
const revealFrames = 3;
const revealLimitMs = 600;
// 显示后行高这么久不再变化才开启顶起等动效，此前的变化直接贴底，不播放位移；最多等这么久。
const motionQuietMs = 500;
const motionLimitMs = 3000;
</script>

<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, reactive, watch, type ComponentPublicInstance } from "vue";
import { defaultRangeExtractor, measureElement, observeElementRect, useVirtualizer, type VirtualItem } from "@tanstack/vue-virtual";
import { IconAlertCircle, IconArrowBackUp, IconArrowDown, IconArrowUpRight, IconAt, IconAtom, IconChevronDown, IconChevronRight, IconChevronUp, IconCircleCheck, IconClock, IconCopy, IconCornerDownRight, IconFileDiff, IconGitFork, IconMessageForward, IconMovie, IconPencil, IconPhoto, IconPlugConnected, IconRefresh, IconRepeat, IconTerminal2, IconTool, IconTrash, IconUsersGroup, IconVector, IconX } from "@tabler/icons-vue";
import { botTools, harnessTools, readToolTodoPlan, type TodoPlanPayload } from "@coda/bot";
import { isBrowserTool, parseBrowserToolSession } from "@/components/builtinTools/browser/browserClient";
import { mentionAssetType } from "@coda/contracts/agent/mentionSources";
import type { AgentToolCall } from "@coda/contracts/agent/types";
import messageMarkdown from "@/components/messageMarkdown.vue";
import actionButton from "@/components/ui/actionButton.vue";
import { isActiveImageGenTool } from "@/components/ui/imageGenMeta";
import thinkingOrb from "@/components/ui/thinkingOrb.vue";
import { isMobile } from "@/lib/platform";
import attachmentList from "../attachmentList.vue";
import mentionContent from "../mentionContent.vue";
import { mentionPlainText } from "../mentionText";
import toolMessage from "../toolMessage.vue";
import type { AgentIntro, AgentMessage, AgentMessagePart } from "../types";
import { useAgentScope } from "../scope";
import botAvatar from "@/components/bot/botAvatar.vue";
import chatLocator, { type LocatorItem } from "@/components/bot/chatLocator.vue";
import { narrowScreen, touchInput } from "@/lib/viewport";
import { findBot, findBotByRef, formatBotTime } from "@/components/bot/botState";
import { splitBotReplyBubbles } from "@/components/bot/botReplyBubbles";
import { toolActionFromArgs, toolLabel } from "@/components/bot/botToolLabels";
import { useMessageMotion } from "./messageMotion";
import { extractDiffCounts, extractThinkingSnippet, formatDurationMs, formatHarnessMessageTime, formatToolStepTarget, isDiffTool, isTerminalTool } from "../harnessToolMeta";
import { isLongQuoteText, splitLeadingQuotes } from "./quoteReply";

const browserPanel = defineAsyncComponent(() => import("@/components/builtinTools/browser/browserPanel.vue"));

const props = defineProps<{ messages: AgentMessage[]; directory?: string; active: boolean; disabled: boolean; locked: boolean; busy: boolean; remoteRunning: boolean; compacting: boolean; editingId?: string; deletingId?: string; rewindingId?: string; forkingId?: string; isSubAgent?: boolean; voiceActive: boolean; intro?: AgentIntro; bottomInset?: number }>();
const emit = defineEmits<{ fillPrompt: [prompt: string]; sendPrompt: [prompt: string]; retryIntro: []; copy: [content: string]; resend: [message: AgentMessage]; edit: [message: AgentMessage]; rewind: [message: AgentMessage]; fork: [message: AgentMessage]; delete: [message: AgentMessage]; cancelEdit: [] }>();
const scope = useAgentScope();
function readBrowserSessionHint(tool: AgentToolCall): { id?: string; closed?: boolean } {
  const parsed = parseBrowserToolSession(tool.result);
  if (parsed?.browserSessionId) {
    return { id: parsed.browserSessionId, closed: parsed.status === "closed" };
  }
  const argId = tool.args?.browserSessionId;
  return typeof argId === "string" && argId.trim() ? { id: argId.trim() } : {};
}
const browserMessages = computed(() => {
  const groups = new Map<string, { id: string; tools: AgentToolCall[]; fallbackSessionId?: string }>();
  let turnId: string | undefined;
  let liveMessageId: string | undefined;
  let lastSessionId: string | undefined;
  for (const message of props.messages) {
    if (message.role === "user") {
      turnId = message.entryId ?? message.id;
      liveMessageId = undefined;
      continue;
    }
    if (message.replyTo && message.replyTo !== turnId) {
      turnId = message.replyTo;
      liveMessageId = undefined;
    }
    const tools = message.parts?.flatMap(part => part.type === "tool" && isBrowserTool(part.tool) ? [part.tool] : []);
    if (!tools?.length) continue;
    const replyId = turnId ?? message.id;
    let group = groups.get(replyId);
    if (!group) { group = { id: message.id, tools: [], fallbackSessionId: lastSessionId }; groups.set(replyId, group); }
    for (const tool of tools) {
      const hint = readBrowserSessionHint(tool);
      if (hint.closed) lastSessionId = undefined;
      else if (hint.id) lastSessionId = hint.id;
    }
    group.tools.push(...tools);
    liveMessageId = group.id;
  }
  const fallbackSessionIds = new Map<string, string>();
  for (const group of groups.values()) {
    if (group.fallbackSessionId) fallbackSessionIds.set(group.id, group.fallbackSessionId);
  }
  return { tools: new Map([...groups.values()].map(group => [group.id, group.tools])), fallbackSessionIds, liveMessageId };
});
function isNoticeMessage(message: AgentMessage) {
  return Boolean(message.parts?.length && message.parts.every(part => part.type === "tool" && part.tool.name === "codaNotice"));
}
function isActiveStreamingTextPart(message: AgentMessage, partId: string) {
  if (!message.streaming || message.cancelled || message.error || !message.parts?.length) return false;
  return finalTexts(message).at(-1)?.id === partId;
}
function hasVisibleBotText(message: AgentMessage, part: AgentMessagePart) {
  if (part.type !== "text" || !part.content || !shownText(message, part.id)) return false;
  if (scope.kind !== "bot" || message.role !== "assistant" || message.report) return true;
  return splitBotReplyBubbles(part.content, isActiveStreamingTextPart(message, part.id)).length > 0;
}
// bot 的思考只在输入框上方显示一行进度，不进消息流；还没有可见内容的回复不占一行。工具调用显示为对话里的状态行。
function emptyBotReply(message: AgentMessage) {
  return scope.kind === "bot" && message.role === "assistant" && !message.error && !message.cancelled && !message.report && !message.relay && !message.attachments?.length
    && !message.parts?.some(part => (part.type === "tool" && !isHiddenGroupMessageTool(part.tool)) || hasVisibleBotText(message, part));
}
// bot 每轮只显示最终回复：最后一次工具调用之前的正文是干活过程（模型常把推理写进正文），不进消息流，会话里仍完整保存。
// 回复已结束、最后一次工具调用后没有正文时（例如答完再记记忆），单聊显示最后一段正文；群聊主持已调用 messageBot 交接时不回显交接前的过渡推理文本。
type TextPart = Extract<NonNullable<AgentMessage["parts"]>[number], { type: "text" }>;
const isText = (part: NonNullable<AgentMessage["parts"]>[number]): part is TextPart => part.type === "text" && !!part.content;
function finalTexts(message: AgentMessage): TextPart[] {
  const parts = message.parts ?? [];
  const texts = parts.slice(parts.findLastIndex(part => part.type === "tool") + 1).filter(isText);
  if (texts.length || message.streaming) return texts;
  const lastTextIndex = parts.findLastIndex(isText);
  if (lastTextIndex < 0) return [];
  if (scope.group?.() && lastTextIndex < parts.findLastIndex(part => part.type === "tool" && part.tool.name === botTools.message)) {
    return [];
  }
  return [parts[lastTextIndex] as TextPart];
}
function shownText(message: AgentMessage, partId: string) {
  return scope.kind !== "bot" || message.role !== "assistant" || finalTexts(message).some(part => part.id === partId);
}

const workspaceImageLine = /^(?:工作区文件|图片已保存到工作区)：(.+)$/gm;

function extractToolImagePaths(parts: NonNullable<AgentMessage["parts"]>): Set<string> {
  const found = new Set<string>();
  for (const part of parts) {
    if (part.type !== "tool" || part.tool.status !== "success" || typeof part.tool.result !== "string") continue;
    if (part.tool.name !== "generateImage" && part.tool.name !== "downloadImage") continue;
    for (const match of part.tool.result.matchAll(workspaceImageLine)) {
      const candidate = match[1]?.trim();
      if (candidate && mentionAssetType(candidate).dataType === "IMAGE") found.add(candidate);
    }
  }
  return found;
}

function singleGeneratedImage(message: AgentMessage, partId: string): string | undefined {
  if (message.role !== "assistant" || !message.parts?.length) return undefined;
  const partIndex = message.parts.findIndex(part => part.id === partId);
  const preceding = partIndex > 0 ? extractToolImagePaths(message.parts.slice(0, partIndex)) : new Set<string>();
  if (preceding.size === 1) return [...preceding][0];
  if (preceding.size > 1) return undefined;
  const all = extractToolImagePaths(message.parts);
  return all.size === 1 ? [...all][0] : undefined;
}

type ToolPart = Extract<AgentMessagePart, { type: "tool" }>;
type ThinkingPart = Extract<AgentMessagePart, { type: "thinking" }>;
type HarnessProcessItem =
  | {
    kind: "thinking";
    key: string;
    part: ThinkingPart;
    live: boolean;
    snippet: string;
    lineIndex: number;
    durationLabel: string;
  }
  | {
    kind: "tool";
    key: string;
    part: ToolPart;
    target: string;
    diffCounts?: { added: number; removed: number };
    durationLabel: string;
  };
type HarnessProcessSummary = {
  status: "running" | "error" | "done";
  tickerKey: string;
  headline: string;
  detail: string;
  detailMono: boolean;
  stepCountLabel: string;
  toolCount: number;
  durationLabel: string;
  added: number;
  removed: number;
  hasDiff: boolean;
};
type VisibleMessageBlock =
  | { kind: "single"; key: string; part: AgentMessagePart; todoPlan?: TodoPlanPayload; messageStreaming?: boolean }
  | { kind: "textBubble"; key: string; partId: string; content: string; streaming: boolean; bubbleIndex: number; enterDelayMs: number; livePop: boolean }
  | { kind: "noticeGroup"; key: string; parts: ToolPart[] }
  | { kind: "harnessProcess"; key: string; items: HarnessProcessItem[]; summary: HarnessProcessSummary }
  | { kind: "browserPreview"; key: string };

type BubblePopState = { delay: number; done: boolean };
const bubblePopSchedule = new Map<string, { lastAt: number; entries: Map<string, BubblePopState> }>();
const minBubblePopGapMs = 110;

function resolveStreamingBubbleState(messageId: string, bubbleKey: string, canStart: boolean): { livePop: boolean; delay: number } {
  const existingGroup = bubblePopSchedule.get(messageId);
  const existing = existingGroup?.entries.get(bubbleKey);
  if (existing) {
    return { livePop: !existing.done, delay: existing.delay };
  }
  if (!canStart) {
    return { livePop: false, delay: 0 };
  }
  let group = existingGroup;
  if (!group) {
    if (bubblePopSchedule.size >= 24) {
      const oldest = bubblePopSchedule.keys().next().value;
      if (oldest !== undefined) bubblePopSchedule.delete(oldest);
    }
    group = { lastAt: 0, entries: new Map() };
    bubblePopSchedule.set(messageId, group);
  }
  const now = performance.now();
  const startAt = group.lastAt > 0 ? Math.max(now, group.lastAt + minBubblePopGapMs) : now;
  const delay = Math.min(Math.round(startAt - now), 600);
  group.lastAt = startAt;
  group.entries.set(bubbleKey, { delay, done: false });
  return { livePop: true, delay };
}

function onBubbleAnimationEnd(messageId: string, bubbleKey: string, event: AnimationEvent) {
  if (event.animationName !== "bubblePopTransform") return;
  const state = bubblePopSchedule.get(messageId)?.entries.get(bubbleKey);
  if (state) state.done = true;
}

function settleAllPoppingBubbles() {
  for (const group of bubblePopSchedule.values()) {
    for (const state of group.entries.values()) state.done = true;
  }
}

const centeredNoticeCollapseLimit = 3;
const expandedNoticeGroups = reactive(new Set<string>());
const expandedTimelines = reactive(new Set<string>());
const expandedUserQuotes = reactive(new Set<string>());

function userQuoteParts(message: AgentMessage) {
  if (scope.surface !== "harness" || message.role !== "user" || message.relay || message.link) return null;
  const parsed = splitLeadingQuotes(message.content, Boolean(message.attachments?.length));
  if (!parsed || parsed.quotes.some(quote => quote.text.includes("{{mention:") || Boolean(quote.reply?.includes("{{mention:")))) return null;
  return parsed;
}

function toggleUserQuote(key: string, event: MouseEvent) {
  if (expandedUserQuotes.has(key)) expandedUserQuotes.delete(key);
  else expandedUserQuotes.add(key);
  const rowEl = (event.currentTarget as HTMLElement | null)?.closest<HTMLDivElement>(".messageRow");
  void nextTick(() => {
    if (rowEl) messageVirtualizer.value.measureElement(rowEl);
  });
}

onMounted(() => {
  if (scope.kind !== "bot" || isMobile) return;
  void import("@coda/tools-scaffold/client")
    .then(({ getCustomRendererToolNames }) => getCustomRendererToolNames())
    .then(names => {
      const next = new Set([...builtinToolComponentNames, ...names]);
      const current = customCardTools.value;
      if (next.size !== current.size || [...next].some(name => !current.has(name))) customCardTools.value = next;
    })
    .catch(() => {})
    .finally(() => { customCardToolsReady.value = true; });
});

function parseMessageToolDetails(tool: AgentToolCall) {
  if (tool.name !== botTools.message || typeof tool.result !== "string" || !tool.result) return undefined;
  try {
    const parsed: unknown = JSON.parse(tool.result);
    return parsed && typeof parsed === "object"
      ? parsed as { group?: unknown; reply?: unknown; file?: unknown; bot?: unknown; fromBot?: unknown; storeId?: unknown }
      : undefined;
  } catch {
    return undefined;
  }
}

function isHiddenGroupMessageTool(tool: AgentToolCall): boolean {
  if (scope.kind !== "bot" || tool.name !== botTools.message) return false;
  if (tool.question && !tool.question.answered) return false;
  const details = parseMessageToolDetails(tool);
  const inGroup = scope.group?.() === true || details?.group === true;
  if (!inGroup) return false;
  if (tool.status === "running") return true;
  if (tool.status === "error" || tool.status === "interrupted") return false;
  return !(typeof details?.reply === "string" && details.reply.length > 0);
}

function isGroupMemberReplyTool(tool: AgentToolCall): boolean {
  if (tool.name !== botTools.message || isHiddenGroupMessageTool(tool)) return false;
  if (tool.question && (!tool.question.answered || tool.question.skipped)) return false;
  const details = parseMessageToolDetails(tool);
  const args = (tool.args && typeof tool.args === "object" ? tool.args : {}) as { bot?: unknown; fromBot?: unknown };
  const ref = [details?.file, args.bot, details?.storeId, args.fromBot].find(
    (val): val is string => typeof val === "string" && val.length > 0,
  );
  if (!ref) return false;
  const matched = findBotByRef(ref, { singleOnly: true });
  return details?.group === true || (scope.group?.() === true && Boolean(matched));
}

function extractMessageTodoPlan(message: AgentMessage): { anchorPartId: string; plan: TodoPlanPayload } | undefined {
  if (scope.kind !== "bot" || message.role !== "assistant" || !message.parts?.length) return undefined;
  let anchorPartId: string | undefined;
  let latestPlan: TodoPlanPayload | undefined;
  for (const part of message.parts) {
    if (part.type !== "tool" || part.tool.name !== botTools.plan) continue;
    const parsed = readToolTodoPlan(part.tool);
    if (!parsed) continue;
    if (!anchorPartId) anchorPartId = part.id;
    latestPlan = parsed;
  }
  return anchorPartId && latestPlan ? { anchorPartId, plan: latestPlan } : undefined;
}

function isCenteredNoticePart(part: AgentMessagePart, todoAnchorPartId?: string): boolean {
  if (scope.kind !== "bot" || part.type !== "tool") return false;
  const { tool } = part;
  if (tool.name === botTools.plan && part.id === todoAnchorPartId) return false;
  const hasCardQuestion = Boolean(tool.question && !(tool.question.botChoice && tool.question.answered && !tool.question.skipped));
  if (tool.name === "subAgent" || isBrowserTool(tool) || hasCardQuestion || isActiveImageGenTool(tool)) return false;
  if (!isMobile && (tool.name === harnessTools.open || customCardTools.value.has(tool.name))) return false;
  if (isGroupMemberReplyTool(tool)) return false;
  return true;
}

function resolveMemberBot(file: string) {
  return findBot(file);
}

function splitMemberBubbles(message: AgentMessage): readonly string[] {
  const segments = splitBotReplyBubbles(message.content, Boolean(message.streaming));
  return segments.length ? segments : (message.content ? [message.content] : []);
}

function isPureCenteredNoticeMessage(message: AgentMessage): boolean {
  if (scope.kind !== "bot" || message.role !== "assistant") return false;
  if (message.streaming || message.statusReply || message.memberSpeaker || message.error || message.cancelled || message.report || message.relay || message.directTo || message.attachments?.length) return false;
  if (browserMessages.value.tools.has(message.id) || finalTexts(message).length > 0 || extractMessageTodoPlan(message)) return false;
  const parts = message.parts ?? [];
  if (!parts.length) return false;
  let noticeCount = 0;
  for (const part of parts) {
    if (part.type === "thinking") continue;
    if (part.type === "text" && (!part.content || !shownText(message, part.id))) continue;
    if (part.type === "tool" && (part.tool.name === "subAgent" || isHiddenGroupMessageTool(part.tool))) continue;
    if (!isCenteredNoticePart(part)) return false;
    noticeCount += 1;
  }
  return noticeCount > 0;
}

function isHarnessProcessToolPart(part: ToolPart): boolean {
  if (scope.kind === "bot" || scope.surface !== "harness") return false;
  if (part.tool.name === "codaNotice" || part.tool.name === "codaGrantRequest") return false;
  if (part.tool.question && !part.tool.question.answered) return false;
  if (isBrowserTool(part.tool) || isActiveImageGenTool(part.tool)) return false;
  return true;
}

const harnessNowTick = ref(Date.now());
let harnessTimeTimer: ReturnType<typeof setInterval> | undefined;
if (scope.surface === "harness") {
  onMounted(() => {
    harnessTimeTimer = setInterval(() => {
      harnessNowTick.value = Date.now();
    }, 30_000);
  });
  onBeforeUnmount(() => {
    if (harnessTimeTimer !== undefined) {
      clearInterval(harnessTimeTimer);
      harnessTimeTimer = undefined;
    }
  });
}

function harnessTime(message: AgentMessage) {
  return formatHarnessMessageTime(message.at, harnessNowTick.value);
}

const visibleBlocksCache = new WeakMap<AgentMessage, { tools: ReadonlySet<string>; blocks: VisibleMessageBlock[] }>();

function canCacheVisibleBlocks(message: AgentMessage): boolean {
  if (message.streaming) return false;
  if (scope.kind === "bot") {
    const group = bubblePopSchedule.get(message.id);
    if (group) {
      for (const state of group.entries.values()) {
        if (!state.done) return false;
      }
    }
  }
  const parts = message.parts;
  if (!parts?.length) return true;
  return !parts.some(part =>
    part.type === "tool" && (part.tool.status === "running" || (part.tool.question && !part.tool.question.answered)),
  );
}

function buildVisibleBlocks(message: AgentMessage): VisibleMessageBlock[] {
  const cacheable = canCacheVisibleBlocks(message);
  if (cacheable) {
    const cached = visibleBlocksCache.get(message);
    if (cached && cached.tools === customCardTools.value) return cached.blocks;
  }
  const parts = message.parts ?? [];
  const blocks: VisibleMessageBlock[] = [];
  let noticeBuffer: ToolPart[] = [];
  let processBuffer: (ThinkingPart | ToolPart)[] = [];
  let bubbleIndex = 0;
  let seenTools = 0;
  let seenTextSlots = 0;
  const todoState = extractMessageTodoPlan(message);
  const messageStreaming = Boolean(message.streaming && !message.cancelled && !message.error);
  const hasBrowserPreview = browserMessages.value.tools.has(message.id);
  let browserEmitted = false;

  const flushNotices = () => {
    if (!noticeBuffer.length) return;
    if (noticeBuffer.length > centeredNoticeCollapseLimit) {
      blocks.push({
        kind: "noticeGroup",
        key: `${message.id}:notice:${noticeBuffer[0]!.id}`,
        parts: noticeBuffer,
      });
    } else {
      for (const noticePart of noticeBuffer) {
        blocks.push({ kind: "single", key: noticePart.id, part: noticePart });
      }
    }
    noticeBuffer = [];
  };

  const flushProcess = (trailing: boolean) => {
    if (!processBuffer.length) return;
    const trailingLive = trailing && messageStreaming;
    const items: HarnessProcessItem[] = processBuffer.map(part => {
      if (part.type === "thinking") {
        const snippet = extractThinkingSnippet(part.content);
        return {
          kind: "thinking",
          key: part.id,
          part,
          live: trailingLive && isThinkingLive(message, part.id),
          snippet: snippet?.text ?? "",
          lineIndex: snippet?.lineIndex ?? 0,
          durationLabel: part.duration !== undefined ? formatDurationMs(part.duration * 1000) : "",
        };
      }
      return {
        kind: "tool",
        key: part.id,
        part,
        target: formatToolStepTarget(part.tool),
        diffCounts: extractDiffCounts(part.tool),
        durationLabel: formatDurationMs(part.durationMs),
      };
    });
    blocks.push({
      kind: "harnessProcess",
      key: `${message.id}:process:${processBuffer[0]!.id}`,
      items,
      summary: buildProcessSummary(items, trailingLive),
    });
    processBuffer = [];
  };

  for (const part of parts) {
    if (part.type === "thinking") {
      if (part.content && scope.kind !== "bot") {
        flushNotices();
        if (scope.surface === "harness") {
          processBuffer.push(part);
        } else {
          blocks.push({ kind: "single", key: part.id, part });
        }
      }
      continue;
    }
    if (part.type === "text") {
      if (part.content && shownText(message, part.id)) {
        if (scope.kind === "bot" && message.role === "assistant" && !message.report) {
          const textSlot = seenTextSlots;
          seenTextSlots += 1;
          const partStreaming = isActiveStreamingTextPart(message, part.id);
          const bubbles = splitBotReplyBubbles(part.content, partStreaming);
          if (bubbles.length) {
            flushNotices();
            flushProcess(false);
            const canStartPop = messageStreaming && motionReady && !reducedMotion.matches;
            for (const [segIndex, segment] of bubbles.entries()) {
              const key = `${message.id}:t${seenTools}:p${textSlot}:b${segIndex}`;
              const popState = resolveStreamingBubbleState(message.id, key, canStartPop);
              blocks.push({
                kind: "textBubble",
                key,
                partId: part.id,
                content: segment,
                streaming: partStreaming && segIndex === bubbles.length - 1,
                bubbleIndex,
                enterDelayMs: popState.delay,
                livePop: popState.livePop,
              });
              bubbleIndex += 1;
            }
          }
        } else {
          flushNotices();
          flushProcess(false);
          blocks.push({ kind: "single", key: part.id, part });
        }
      }
      continue;
    }
    if (part.type === "tool") {
      seenTools += 1;
      if (isHiddenGroupMessageTool(part.tool)) continue;
      if (isBrowserTool(part.tool)) {
        if (hasBrowserPreview && !browserEmitted) {
          flushNotices();
          flushProcess(false);
          blocks.push({ kind: "browserPreview", key: `${message.id}:browser` });
          browserEmitted = true;
        }
        if (!part.tool.question?.permission) continue;
      }
      if (todoState && part.tool.name === botTools.plan && readToolTodoPlan(part.tool)) {
        if (part.id === todoState.anchorPartId) {
          flushNotices();
          flushProcess(false);
          blocks.push({ kind: "single", key: part.id, part, todoPlan: todoState.plan, messageStreaming });
        }
        continue;
      }
      if (isCenteredNoticePart(part, todoState?.anchorPartId)) {
        flushProcess(false);
        noticeBuffer.push(part);
      } else if (isHarnessProcessToolPart(part)) {
        flushNotices();
        processBuffer.push(part);
      } else {
        flushNotices();
        flushProcess(false);
        blocks.push({ kind: "single", key: part.id, part });
      }
    }
  }
  flushNotices();
  flushProcess(true);
  if (hasBrowserPreview && !browserEmitted) {
    blocks.push({ kind: "browserPreview", key: `${message.id}:browser` });
  }
  if (cacheable) {
    visibleBlocksCache.set(message, { tools: customCardTools.value, blocks });
  }
  return blocks;
}

function isTimelineExpanded(key: string): boolean {
  return expandedTimelines.has(key);
}

function toggleTimeline(key: string, event: MouseEvent) {
  if (expandedTimelines.has(key)) expandedTimelines.delete(key);
  else expandedTimelines.add(key);
  const rowEl = (event.currentTarget as HTMLElement | null)?.closest<HTMLDivElement>(".messageRow");
  void nextTick(() => {
    if (rowEl) messageVirtualizer.value.measureElement(rowEl);
  });
}

function toggleProcessPart(part: ThinkingPart | ToolPart, event: MouseEvent) {
  part.collapsed = !(part.collapsed ?? true);
  const rowEl = (event.currentTarget as HTMLElement | null)?.closest<HTMLDivElement>(".messageRow");
  void nextTick(() => {
    if (rowEl) messageVirtualizer.value.measureElement(rowEl);
  });
}

// 思考仍在流式输出：它是这条回复的最后一段。
function isThinkingLive(message: AgentMessage, partId: string): boolean {
  return Boolean(message.streaming) && message.parts?.at(-1)?.id === partId;
}

function timelineStepIcon(name: string) {
  if (isDiffTool(name)) return IconFileDiff;
  if (isTerminalTool(name)) return IconTerminal2;
  return IconTool;
}

function buildProcessSummary(items: readonly HarnessProcessItem[], trailingLive: boolean): HarnessProcessSummary {
  let hasError = false;
  let thinkingCount = 0;
  let toolCount = 0;
  let totalDurationMs = 0;
  let hasDuration = false;
  let added = 0;
  let removed = 0;
  let hasDiff = false;
  let runningTool: Extract<HarnessProcessItem, { kind: "tool" }> | undefined;

  for (const item of items) {
    if (item.kind === "thinking") {
      thinkingCount += 1;
      if (item.part.duration !== undefined) {
        totalDurationMs += item.part.duration * 1000;
        hasDuration = true;
      }
      continue;
    }
    toolCount += 1;
    if (item.part.tool.status === "running") runningTool = item;
    else if (item.part.tool.status === "error" || item.part.tool.status === "interrupted") hasError = true;
    if (item.part.durationMs !== undefined) {
      totalDurationMs += item.part.durationMs;
      hasDuration = true;
    }
    if (item.diffCounts) {
      added += item.diffCounts.added;
      removed += item.diffCounts.removed;
      hasDiff = true;
    }
  }

  const durationLabel = hasDuration ? formatDurationMs(totalDurationMs) : "";

  if (runningTool) {
    const action = toolActionFromArgs(runningTool.part.tool.name, runningTool.part.tool.args);
    return {
      status: "running",
      tickerKey: `tool:${runningTool.part.tool.id || runningTool.key}`,
      headline: toolLabel(runningTool.part.tool.name, "running", action),
      detail: runningTool.target,
      detailMono: true,
      stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
      toolCount,
      durationLabel,
      added,
      removed,
      hasDiff,
    };
  }

  if (trailingLive) {
    const last = items.at(-1);
    if (last?.kind === "thinking") {
      return {
        status: "running",
        tickerKey: `thinking:${last.key}:${last.lineIndex}`,
        headline: "正在思考",
        detail: last.snippet,
        detailMono: false,
        stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
        toolCount,
        durationLabel,
        added,
        removed,
        hasDiff,
      };
    }
    const lastTool = last?.kind === "tool" ? last : undefined;
    return {
      status: "running",
      tickerKey: `thinking:after:${items.length}`,
      headline: "正在思考",
      detail: lastTool
        ? (lastTool.target ? `${lastTool.part.tool.name || "工具"} · ${lastTool.target}` : lastTool.part.tool.name || "")
        : "",
      detailMono: true,
      stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
      toolCount,
      durationLabel,
      added,
      removed,
      hasDiff,
    };
  }

  const status: "error" | "done" = hasError ? "error" : "done";
  let headline: string;
  let detail = "";
  let detailMono = false;

  if (thinkingCount > 0 && toolCount > 0) {
    headline = `思考并执行了 ${toolCount} 个步骤`;
  } else if (toolCount > 0) {
    headline = `执行了 ${toolCount} 个步骤`;
    if (toolCount === 1) {
      const onlyTool = items.find((item): item is Extract<HarnessProcessItem, { kind: "tool" }> => item.kind === "tool");
      if (onlyTool) {
        detail = onlyTool.target ? `${onlyTool.part.tool.name || "工具"} · ${onlyTool.target}` : onlyTool.part.tool.name || "";
        detailMono = true;
      }
    }
  } else {
    headline = "已思考";
  }

  return {
    status,
    tickerKey: `${status}:${thinkingCount}:${toolCount}`,
    headline,
    detail,
    detailMono,
    stepCountLabel: "",
    toolCount,
    durationLabel,
    added,
    removed,
    hasDiff,
  };
}

function isNoticeGroupExpanded(key: string): boolean {
  return expandedNoticeGroups.has(key);
}

function toggleNoticeGroup(key: string, event: MouseEvent) {
  if (expandedNoticeGroups.has(key)) expandedNoticeGroups.delete(key);
  else expandedNoticeGroups.add(key);
  const rowEl = (event.currentTarget as HTMLElement | null)?.closest<HTMLDivElement>(".messageRow");
  void nextTick(() => {
    if (rowEl) messageVirtualizer.value.measureElement(rowEl);
  });
}

function noticeGroupStatus(parts: readonly ToolPart[]): "running" | "error" | "done" {
  if (parts.some(item => item.tool.status === "running")) return "running";
  if (parts.some(item => item.tool.status === "error" || item.tool.status === "interrupted")) return "error";
  return "done";
}

function latestNoticeLabel(parts: readonly ToolPart[]): string {
  const latest = parts.findLast(item => item.tool.status === "running") ?? parts.at(-1);
  if (!latest) return "";
  const { tool } = latest;
  const args = (tool.args && typeof tool.args === "object" ? tool.args : {}) as { label?: unknown; action?: unknown };
  if (tool.name === "codaNotice") {
    return typeof args.label === "string" && args.label ? args.label : "QQ触发了对话";
  }
  const state = tool.status === "running" ? "running" : tool.status === "error" || tool.status === "interrupted" ? "failed" : "done";
  if (tool.name === botTools.message) {
    return { running: "正在等回复", failed: "没能发消息", done: "已发消息" }[state];
  }
  const action = toolActionFromArgs(tool.name, tool.args);
  return toolLabel(tool.name, state, action);
}

function copyText(message: AgentMessage) {
  if (scope.kind !== "bot" || message.role !== "assistant" || !message.parts?.length) return message.content;
  return finalTexts(message).map(part => part.content).join("\n\n");
}
// 同轮浏览器调用共用该轮首条浏览器消息底部的画面，原始工具记录仍完整保留；连续的纯居中提醒合并以便超过三条时默认折叠。
const displayedMessages = computed(() => {
  const filtered = props.messages.filter(message => !emptyBotReply(message) && (browserMessages.value.tools.has(message.id) || message.role === "user" || message.error || message.cancelled || message.report || message.attachments?.length ||
    !message.parts?.length || message.parts.some(part => part.type !== "tool" || !isBrowserTool(part.tool))));
  if (scope.kind !== "bot") return filtered;
  const merged: AgentMessage[] = [];
  for (const message of filtered) {
    const previous = merged.at(-1);
    if (
      previous &&
      previous.id !== props.editingId &&
      previous.id !== props.deletingId &&
      message.id !== props.editingId &&
      message.id !== props.deletingId &&
      isPureCenteredNoticeMessage(previous) &&
      isPureCenteredNoticeMessage(message)
    ) {
      merged[merged.length - 1] = {
        ...previous,
        parts: [...(previous.parts ?? []), ...(message.parts ?? [])],
      };
    } else {
      merged.push(message);
    }
  }
  return merged;
});
// bot 对话按时间分段：与上一条相隔超过 10 分钟时显示时间。
const timeGap = 10 * 60000;
const timeLabels = computed(() => {
  const labels = new Map<string, string>();
  if (scope.kind !== "bot") return labels;
  let previous = 0;
  for (const message of displayedMessages.value) {
    const time = message.at ? Date.parse(message.at) : NaN;
    if (Number.isNaN(time)) continue;
    if (time - previous > timeGap) labels.set(message.id, formatBotTime(time));
    previous = time;
  }
  return labels;
});

function relayLabel(relay: NonNullable<AgentMessage["relay"]>) {
  if (relay.kind === "timer") return `例行任务「${relay.name}」`;
  return relay.kind === "group" ? `群聊「${relay.name}」交来` : `${relay.name} 发来`;
}
const messageList = ref<HTMLDivElement>();
const atLatestMessage = ref(true);
const messageListInitialized = ref(false);
let messageScrollOffset = 0;
// 定位条高亮需要响应滚动，单独保留一份响应式偏移。
const locatorOffset = ref(0);
let syncBottomScroll: ((rectHeight?: number) => boolean) | undefined;
let syncViewportHeightScroll: (() => boolean) | undefined;
const messageKeys = computed(() => displayedMessages.value.map(item => item.id));
// ACT: 只常驻当前轮的实时画面，历史浏览器消息仍按需挂载，避免长对话累积连接和 DOM。
const retainedMessages = computed(() => displayedMessages.value.flatMap((item, index) => item.streaming || item.id === props.editingId || item.id === browserMessages.value.liveMessageId ? [index] : []));
const messageVirtualizer = useVirtualizer<HTMLDivElement, HTMLDivElement>(computed(() => {
  const keys = messageKeys.value;
  const retained = retainedMessages.value;
  return {
    count: keys.length,
    getScrollElement: () => messageList.value ?? null,
    getItemKey: (index: number) => keys[index]!,
    estimateSize: () => 240,
    overscan: 3,
    paddingStart: 12,
    // 消息流延伸到输入区下面：末尾留出输入区的高度，最新消息仍停在输入区上方。
    paddingEnd: props.bottomInset ?? 0,
    scrollPaddingEnd: props.bottomInset ?? 0,
    scrollEndThreshold: 48,
    useAnimationFrameWithResizeObserver: true,
    useCachedMeasurements: !props.active,
    // ACT: 实时行读取当前高度，避免延后执行的观察记录覆盖本轮同步测量；历史行仍使用缓存。
    measureElement: (element, entry, instance) => props.active && element.dataset.liveMessage ? element.offsetHeight : measureElement(element, entry, instance),
    // ACT: v-show 隐藏时保留视口与行高，避免零尺寸清空正在输入的工具表单；首次打开在计算可见范围前直接定位到底部，避免先渲染顶部消息闪屏；
    // 纵向虚拟列表不依赖视口宽度，纯水平缩放（高度不变）时跳过强制贴底测量与虚拟列表刷新，避免拖拽分栏逐帧回流。
    observeElementRect: (instance, onChange) => {
      let lastObservedHeight = 0;
      return observeElementRect(instance, rect => {
        if (!rect.height) return;
        const heightChanged = rect.height !== lastObservedHeight;
        lastObservedHeight = rect.height;
        if (!messageListInitialized.value && atLatestMessage.value) {
          instance.shouldAdjustScrollPositionOnItemSizeChange = () => false;
          instance.scrollOffset = Math.max(instance.getTotalSize() - rect.height, 0);
        } else if (messageListInitialized.value && !heightChanged) {
          return;
        } else if (props.active) {
          if (!syncViewportHeightScroll?.() && atLatestMessage.value) {
            syncBottomScroll?.(rect.height);
          }
        }
        onChange(rect);
      });
    },
    rangeExtractor: range => [...new Set([...defaultRangeExtractor(range), ...retained])].sort((left, right) => left - right),
    onChange(instance) {
      if (!messageListInitialized.value) {
        const height = instance.scrollRect?.height;
        if (atLatestMessage.value && height) {
          instance.scrollOffset = Math.max(instance.getTotalSize() - height, 0);
        }
        return;
      }
      if (!props.active || !messageList.value?.clientHeight) return;
      // 真正到底才在这里恢复贴底：底部 48px 以内往上滚已由 messageMotion 解除跟随，不能在这里立刻改回去；滚回底部附近由它恢复。
      if (!atLatestMessage.value && instance.isAtEnd(1)) atLatestMessage.value = true;
      messageScrollOffset = instance.scrollOffset ?? 0;
      locatorOffset.value = messageScrollOffset;
    },
  };
}));
// 虚拟列表每个滚动事件都会触发一次更新，且每次都返回新的可见行数组；只有可见行的序号、位置或高度真的变了才换新数组、总高度变了才更新，
// 否则滚动时整张列表逐帧重新渲染（逐行重算内容块、重新测量行高并强制布局），滚轮会掉帧。
const virtualRows = computed<VirtualItem[]>(previous => {
  const rows = messageVirtualizer.value.getVirtualItems();
  const same = previous?.length === rows.length && rows.every((row, index) => {
    const before = previous[index]!;
    return row.key === before.key && row.index === before.index && row.start === before.start && row.size === before.size;
  });
  return same ? previous : rows;
});
const messageTotalSize = computed(() => messageVirtualizer.value.getTotalSize());
const visibleMessages = computed(() => virtualRows.value.map(row => ({ row, item: displayedMessages.value[row.index]! })));
const messageTrack = ref<HTMLDivElement>();
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
let motionReady = false;
let motionFrame = 0;
let bottomFrame = 0;
onBeforeUnmount(() => {
  if (motionFrame) cancelAnimationFrame(motionFrame);
  if (bottomFrame) cancelAnimationFrame(bottomFrame);
});
// 本页发出的消息两种对话都滚到底；动效只在 bot 对话就绪后播放，避免首次打开历史消息时触发推移动画。
const { enteringIds, flyingIds, adaptBubble, syncBottom, syncViewportHeight, restoreOffset, scrollToBottom, settle } = useMessageMotion({
  list: messageList, track: messageTrack, virtualizer: messageVirtualizer, messages: displayedMessages, atLatestMessage,
  active: () => props.active, animated: () => motionReady && scope.kind === "bot" && !reducedMotion.matches,
});
syncBottomScroll = syncBottom;
syncViewportHeightScroll = syncViewportHeight;
function scrollToLatest() {
  scrollToBottom();
  if (bottomFrame) cancelAnimationFrame(bottomFrame);
  bottomFrame = requestAnimationFrame(() => {
    bottomFrame = 0;
    if (props.active && atLatestMessage.value) syncBottom();
  });
}
defineExpose({ scrollToBottom: scrollToLatest });

// bot 对话里用户本人发出超过三条时，右缘显示定位条；窄屏与触屏没有悬停，不显示。
// 每条用户消息一条刻度；预览气泡的正文取它之后、下一条用户消息之前 Coda 第一段最终回复（去掉 Markdown 标记）。
const locatorItems = computed(() => {
  if (scope.kind !== "bot") return [];
  const result: LocatorItem[] = [];
  for (const item of displayedMessages.value) {
    if (item.role === "user" && !item.relay && !item.report && !item.goalRound) {
      result.push({ id: item.id, text: mentionPlainText(item.content, item.mentions).trim() || item.attachments?.[0]?.name || "附件" });
      continue;
    }
    const last = result.at(-1);
    if (!last || last.reply || item.role !== "assistant" || isNoticeMessage(item)) continue;
    const reply = plainReply(item.parts?.length ? finalTexts(item).map(part => part.content).join(" ") : item.content);
    if (reply) result[result.length - 1] = { ...last, reply };
  }
  return result;
});
const plainReply = (text: string) => text.replace(/```[\s\S]*?```/g, " ").replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/[#>*_`~|]+/g, "").replace(/\s+/g, " ").trim();
// 你和 Coda 的对话合计超过四句时显示（Coda 的回复只算带最终文字的那几条，提醒与纯工具卡不算）。
const dialogueCount = computed(() => displayedMessages.value.filter(item => item.role === "user"
  ? !item.relay && !item.report && !item.goalRound
  : item.role === "assistant" && !isNoticeMessage(item) && (item.parts?.length ? finalTexts(item).length > 0 : Boolean(item.content.trim()))).length);
const showLocator = computed(() => dialogueCount.value > 4 && locatorItems.value.length > 0 && !narrowScreen.value && !touchInput.value);
// Coda 页把定位条挂到满宽的对话页根节点上，贴近窗口右缘；没有挂载点时留在消息列表内。
const locatorHost = computed(() => scope.locatorHost?.());
// 虚拟列表只挂载可见行，当前项按各行的已测量或估算位置计算：视口上方 30% 之前的最后一条用户消息。
const messageIndexes = computed(() => new Map(messageKeys.value.map((key, index) => [key, index])));
const activeLocatorId = computed(() => {
  if (!showLocator.value) return undefined;
  const instance = messageVirtualizer.value;
  const line = locatorOffset.value + (instance.scrollRect?.height ?? 0) * 0.3;
  const cache = instance.measurementsCache;
  let current = locatorItems.value[0]?.id;
  for (const item of locatorItems.value) {
    if ((cache[messageIndexes.value.get(item.id) ?? -1]?.start ?? Infinity) <= line) current = item.id;
  }
  return current;
});

function scrollToMessage(id: string) {
  const index = messageKeys.value.indexOf(id);
  if (index < 0 || !messageListInitialized.value) return;
  // 先解除跟随，避免行高测量时被拉回底部；目标已在底部时不会产生滚动事件，下一帧补判一次以恢复跟随。
  atLatestMessage.value = false;
  messageVirtualizer.value.scrollToIndex(index, { align: "start" });
  requestAnimationFrame(() => { if (messageVirtualizer.value.isAtEnd()) atLatestMessage.value = true; });
}

function measureMessage(element: Element | ComponentPublicInstance | null) {
  const instance = messageVirtualizer.value;
  if (!(element instanceof HTMLDivElement) || !props.active) {
    instance.measureElement(element instanceof HTMLDivElement ? element : null);
    return;
  }
  const index = instance.indexFromElement(element);
  const key = instance.options.getItemKey(index);
  const live = Boolean(element.dataset.liveMessage);
  // 实时行与首次挂载、还没量过的行都在本次 DOM 提交内量真实高度：滚动中库会跳过同步测量，留给下一帧的 ResizeObserver，
  // 快速滚动时新行先按估算高度排一帧再跳到真实位置（行间重叠或空出一截），看起来是闪烁；实时行则会随换行先下移再被拉回。
  if (!live && instance.itemSizeCache.has(key)) {
    if (instance.elementsCache.get(key) !== element) {
      instance.measureElement(element);
    }
    return;
  }
  const height = element.offsetHeight;
  const changed = instance.itemSizeCache.get(key) !== height;
  instance.measureElement(element);
  if (changed) instance.resizeItem(index, height);
  if (live) adaptBubble(element);
}

// 可见区内仍在读取的工作区媒体或尚未加载完的图片（还不知道尺寸，读完会改变行高）。
function mediaPending(element: HTMLElement) {
  const { top, bottom } = element.getBoundingClientRect();
  return [...element.querySelectorAll<HTMLElement>(".messageRow .workspaceMedia [aria-busy='true'], .messageRow img")].some(item => {
    if (item instanceof HTMLImageElement && item.complete) return false;
    const rect = item.getBoundingClientRect();
    return rect.bottom > top && rect.top < bottom;
  });
}

watch([() => props.active, messageList], async ([active, element], _previous, onCleanup) => {
  let cancelled = false;
  onCleanup(() => { cancelled = true; });
  if (motionFrame) {
    cancelAnimationFrame(motionFrame);
    motionFrame = 0;
  }
  if (!active || !element) {
    if (bottomFrame) {
      cancelAnimationFrame(bottomFrame);
      bottomFrame = 0;
    }
    motionReady = false;
    settleAllPoppingBubbles();
    return;
  }
  const syncScroll = () => {
    if (!messageListInitialized.value || atLatestMessage.value) {
      if (!messageListInitialized.value) atLatestMessage.value = true;
      syncBottom();
      messageScrollOffset = element.scrollTop;
      return;
    }
    restoreOffset(messageScrollOffset);
  };
  syncScroll();
  await nextTick();
  if (cancelled || !props.active || messageList.value !== element) return;
  let revealStart = 0;
  let layoutSignature = "";
  let stableFrames = 0;
  let quietStart = 0;
  let quietSize = -1;
  let quietSince = 0;
  // 显示后等行高静止再开动效：期间的增高由贴底逻辑直接校正，不播放顶起位移；主人往上滚时也不干预滚动位置。
  const awaitQuiet = () => {
    motionFrame = 0;
    if (cancelled || !props.active || messageList.value !== element) return;
    const now = performance.now();
    const size = messageVirtualizer.value.getTotalSize();
    quietStart ||= now;
    if (size !== quietSize) {
      quietSize = size;
      quietSince = now;
    }
    if (now - quietSince < motionQuietMs && now - quietStart < motionLimitMs) {
      motionFrame = requestAnimationFrame(awaitQuiet);
      return;
    }
    motionReady = true;
  };
  const position = async () => {
    motionFrame = 0;
    if (cancelled || !props.active || messageList.value !== element) return;
    const instance = messageVirtualizer.value;
    for (const row of element.querySelectorAll<HTMLDivElement>(".messageRow")) {
      instance.resizeItem(instance.indexFromElement(row), row.offsetHeight);
    }
    syncScroll();
    await nextTick();
    if (cancelled || !props.active || messageList.value !== element) return;
    const items = instance.getVirtualItems();
    const measured = items.every(item => {
      const row = element.querySelector<HTMLDivElement>(`.messageRow[data-index="${item.index}"]`);
      const height = instance.itemSizeCache.get(item.key);
      return row && height !== undefined && Math.abs(row.offsetHeight - height) < 1;
    });
    const atLastRow = !displayedMessages.value.length || items.at(-1)?.index === displayedMessages.value.length - 1;
    if (!element.clientHeight || !atLastRow || !measured || !instance.isAtEnd(1)) {
      motionFrame = requestAnimationFrame(() => { void position(); });
      return;
    }
    // 图片读取、自定义卡片列表等异步内容会在测量后继续改变行高：等行高连续几帧不变且可见区的媒体读完再显示，超时也显示。
    const now = performance.now();
    revealStart ||= now;
    const signature = `${instance.getTotalSize()}|${items.map(item => instance.itemSizeCache.get(item.key)).join(",")}`;
    stableFrames = signature === layoutSignature ? stableFrames + 1 : 0;
    layoutSignature = signature;
    const settled = stableFrames >= revealFrames && (scope.kind !== "bot" || isMobile || customCardToolsReady.value) && !mediaPending(element);
    if (!settled && now - revealStart < revealLimitMs) {
      motionFrame = requestAnimationFrame(() => { void position(); });
      return;
    }
    messageListInitialized.value = true;
    instance.shouldAdjustScrollPositionOnItemSizeChange = undefined;
    motionFrame = requestAnimationFrame(awaitQuiet);
  };
  motionFrame = requestAnimationFrame(() => {
    motionFrame = 0;
    if (messageListInitialized.value) {
      // 切回已打开过的会话：行高已缓存，校正一次位置即可开启动效。
      if (cancelled || !props.active || messageList.value !== element) return;
      syncScroll();
      motionReady = true;
      return;
    }
    void position();
  });
}, { immediate: true, flush: "post" });
const welcomeSuggestions = [
  { label: "搭建创作工作台", description: "把创意串成清晰的节点流程", icon: IconVector, prompt: "帮我搭建一个创作工作台，先和我确认需要的节点与流程。" },
  { label: "梳理故事分镜", description: "拆解故事，安排画面与镜头", icon: IconMovie, prompt: "帮我把故事整理成分镜，先和我确认故事内容、时长和画面风格。" },
  { label: "生成图片素材", description: "为角色和场景寻找视觉方向", icon: IconPhoto, prompt: "帮我生成图片素材，先和我确认画面内容、风格和使用的模型。" },
];
</script>

<style lang="scss">
.agentConversation {
  &.harnessSurface .messageViewport .messageList {
    scrollbar-gutter: auto;
  }

  .messageViewport {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;

    .messageList {
      flex: 1;
      min-height: 0;
      overflow-x: hidden;
      overflow-y: auto;
      overflow-anchor: none;
      scrollbar-gutter: stable;
    }

    // 外层裁剪轨道的位移：变换后的内容也会计入滚动高度，不裁剪时滚动会追着位移走，动画就抵消了。
    .messageSpace {
      position: relative;
      width: 100%;
      overflow: clip;

      .messageTrack {
        position: absolute;
        inset: 0;
      }
    }

    .scrollBottom {
      position: absolute;
      right: 16px;
      bottom: calc(var(--bottomInset, 0px) + 12px);
      z-index: 2;
      // 浮在消息列表之上，fillDefault 叠在不透明的 bgElevated 上，避免滚过操作栏或气泡时透底叠印。
      background: linear-gradient(var(--uiFillDefault), var(--uiFillDefault)), var(--uiBgElevated);
      color: var(--uiTextPrimary);
      box-shadow: var(--uiShadowFloat);

      &:hover:not(:disabled),
      &:active:not(:disabled) {
        background: linear-gradient(var(--uiFillStrong), var(--uiFillStrong)), var(--uiBgElevated);
      }

      &:focus,
      &:focus-visible {
        box-shadow: var(--uiShadowFloat);
      }

      &:focus-visible:not(:disabled) {
        background: var(--uiFocusPlate);
      }
    }

    // “回到最新消息”弹出与收起；写在视口下提高优先级，盖过按钮自带的过渡。
    .scrollBottomPop-enter-active { transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy); }
    .scrollBottomPop-leave-active { transition: opacity var(--uiDurationFast) var(--uiEaseExit), transform var(--uiDurationFast) var(--uiEaseExit); }
    .scrollBottomPop-enter-from, .scrollBottomPop-leave-to { opacity: 0; transform: translateY(10px) scale(0.7); }

    // 定位条在列内时右缘让位；挂到窗口右缘后，窗口够宽（两侧留白不少于 40px）就不再让位。
    &.hasLocator .messageRow { padding-right: 28px; }
    @media (min-width: 900px) { &.hasLocator.locatorAside .messageRow { padding-right: 12px; } }

    // Harness 空对话：欢迎语在消息区里垂直居中、略偏上（与 Antigravity 内核的空态一致），不再顶在上方留出整片空白。
    .messageList:has(> .chatEntry > .harnessWelcome) {
      display: flex;
      flex-direction: column;

      > .chatEntry:has(> .harnessWelcome) {
        flex: 1 0 auto;
        align-items: center;
        padding-bottom: 8%;
      }
    }

    .harnessWelcome {
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace12);
      box-sizing: border-box;
      width: min(100%, 480px);
      margin: 0 auto;
      padding: var(--uiSpace24) var(--uiSpace16);
      text-align: center;
      color: var(--uiTextPrimary);

      .harnessWelcomeIcon {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 48px;
        height: 48px;
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillDefault);
        box-shadow: none;
        color: var(--uiTextPrimary);
      }

      h3 {
        margin: 0;
        font-family: var(--uiFontDisplayFamily);
        font-size: var(--uiFontTitle);
        font-weight: 600;
        line-height: var(--uiLineTitle);
        letter-spacing: -0.012em;
      }

      p {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
      }
    }

    .welcomeMessage {
      display: flex;
      flex-direction: column;
      gap: 18px;
      padding: 28px 16px 16px;
      color: var(--uiTextPrimary);

      .welcomeHeader {
        display: flex;
        align-items: center;
        gap: 12px;

        .welcomeLabel { margin: 0 0 4px; font-size: var(--uiFontLabel); color: var(--uiTextSecondary); }
        h3 { margin: 0; font-size: 18px; font-weight: 600; line-height: 1.4; }
      }

      .welcomeDescription { margin: 0; font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); color: var(--uiTextSecondary); }

      .welcomeSuggestions {
        display: flex;
        flex-direction: column;
        gap: 8px;

        .welcomeSuggestion {
          display: flex;
          align-items: center;
          gap: 12px;
          width: 100%;
          min-width: 0;
          min-height: 44px;
          margin: 0;
          padding: 12px;
          border: 0;
          border-radius: var(--uiRadiusMd);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font: inherit;
          text-align: left;
          white-space: normal;
          line-height: 1.5;
          cursor: pointer;
          touch-action: manipulation;
          transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), color var(--uiDurationInstant) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

          &:hover:not(:disabled) {
            background: var(--uiFillDefault);
            color: var(--uiTextPrimary);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiFocusPlate);
            color: var(--uiTextPrimary);
          }

          &:active:not(:disabled) {
            background: var(--uiFillStrong);
            transform: scale(0.97);
          }

          &:disabled {
            opacity: 0.4;
            cursor: not-allowed;
          }

          @media (max-width: 640px), (pointer: coarse) {
            &:active:not(:disabled) { transform: none; }
          }

          svg { flex-shrink: 0; color: var(--uiTextSecondary); }
          .suggestionContent {
            display: flex;
            flex: 1;
            flex-direction: column;
            gap: 2px;
            min-width: 0;
            strong { font-size: var(--uiFontBodySm); font-weight: 500; color: var(--uiTextPrimary); }
            span { font-size: var(--uiFontLabel); color: var(--uiTextSecondary); }
          }
          .suggestionArrow { color: var(--uiTextTertiary); }
        }
      }

    }

    .botIntro {
      display: flex;
      flex-direction: column;
      align-items: flex-start;
      gap: var(--uiSpace12);
      width: 100%;
      padding: var(--uiSpace24) 12px var(--uiSpace12);
      box-sizing: border-box;

      // 开场依次弹入：招呼、卡片、每条推荐错开出现（流式生成时推荐逐条补上，也逐条入场）。
      .introGreeting, .introCard {
        transform-origin: left top;
        animation: messageRise var(--uiDurationSpringGentle) var(--uiSpringGentle) both;
      }
      .introCard { animation-delay: 90ms; }
      .introStatus { animation: messageFade var(--uiDurationSlow) var(--uiEaseOutExpo) both; }

      .introGreeting {
        margin: 0;
        padding: 10px 16px;
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBody);
        line-height: var(--uiLineBody);
      }

      .introCard {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace4);
        width: min(100%, 560px);
        box-sizing: border-box;
        padding: var(--uiSpace16);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);
        box-shadow: none;

        .introQuestion {
          margin: 0 0 var(--uiSpace8);
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBody);
          font-weight: 600;
        }

        .introOption {
          display: flex;
          align-items: center;
          gap: var(--uiSpace12);
          min-height: 44px;
          padding: 6px 8px;
          border: none;
          border-radius: var(--uiRadiusMd);
          background: transparent;
          color: var(--uiTextPrimary);
          font: inherit;
          font-size: var(--uiFontBody);
          text-align: left;
          cursor: pointer;
          transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
          animation: messageFade var(--uiDurationSlow) var(--uiEaseOutExpo) calc(160ms + var(--optionIndex, 0) * 45ms) both;

          &:hover:not(:disabled), &:focus-visible { outline: none; background: var(--uiFillDefault); }
          &:active:not(:disabled) { transform: scale(0.98); transition-duration: var(--uiDurationInstant); }
          &:focus-visible .optionKey { background: var(--uiBrandTint); color: var(--uiBrandText); }
          &:disabled { color: var(--uiTextDisabled); cursor: not-allowed; }
          &.other { color: var(--uiTextSecondary); }

          .optionKey {
            display: inline-flex;
            flex-shrink: 0;
            align-items: center;
            justify-content: center;
            width: 28px;
            height: 28px;
            border-radius: var(--uiRadiusSm);
            background: var(--uiFillDefault);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontLabel);
          }
        }
      }

      .introStatus {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
      }
    }

    .messageTime {
      padding: var(--uiSpace12) 0 var(--uiSpace16);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      text-align: center;
      font-variant-numeric: tabular-nums;
    }

    .goalRoundDivider {
      display: flex;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace10);
      width: 100%;
      padding: var(--uiSpace4) 0;

      .goalRoundLine {
        flex: 1;
        height: 1px;
        background: var(--uiBorderSubtle);
      }

      .goalRoundBadge {
        display: inline-flex;
        flex-shrink: 0;
        align-items: center;
        gap: var(--uiSpace6);
        padding: var(--uiSpace4) var(--uiSpace10);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontLabel);
        font-weight: 500;
        line-height: var(--uiLineLabel);
        font-variant-numeric: tabular-nums;
        white-space: nowrap;

        > svg {
          flex-shrink: 0;
        }
      }
    }

    .messageRow {
      position: absolute;
      top: 0;
      left: 0;
      width: 100%;
      box-sizing: border-box;
      padding: 0 12px 12px;

      .messageActions {
        display: flex;
        align-items: center;
        gap: 4px;
        margin-top: 4px;
      }

      .browserPreview { align-self: flex-start; margin: var(--uiSpace4) 0; }

      // 动画放在行内部：行自身的 transform 是虚拟列表的定位。这些类只在 bot 对话里出现；时长取 token，减弱动效时归零。
      &.enteringMessage {
        .chatEntry { animation: messageRise var(--uiDurationSpringGentle) var(--uiSpringGentle) both; }
        .chatEntry.assistant > .chatDetail > .messageContent > .botReplyBubble + .botReplyBubble,
        .memberBubbles > .memberBody + .memberBody {
          transform-origin: left bottom;
          animation:
            bubblePopOpacity var(--uiDurationBase) var(--uiEaseOutExpo) calc(var(--bubbleIndex, 0) * 55ms) both,
            bubblePopTransform var(--uiDurationSpringGentle) var(--uiSpringGentle) calc(var(--bubbleIndex, 0) * 55ms) both;
        }
        .messageTime,
        .goalRoundDivider { animation: messageFade var(--uiDurationSlow) var(--uiEaseOutExpo) both; }
        .messageActions { animation: messageFade var(--uiDurationSlow) var(--uiEaseOutExpo) 160ms both; }
      }

      // 本页发出的消息先隐藏一帧，由 messageMotion.ts 从输入框弹出飞上去。
      &.flyingMessage .chatEntry { opacity: 0; }

      // 回复进行中，每段内容（工具行、卡片）出现时各自弹入；分段正文气泡由独立 livePopBubble 驱动，流式刚结束时仍完整走完错峰弹出动画。
      &.streamingMessage .messageContent > *:not(.botReplyBubble) {
        transform-origin: left top;
        animation: partRise var(--uiDurationSpringGentle) var(--uiSpringGentle) both;
      }

      .messageContent > .botReplyBubble.livePopBubble {
        transform-origin: left bottom;
        animation:
          bubblePopOpacity var(--uiDurationBase) var(--uiEaseOutExpo) var(--bubbleDelay, 0ms) both,
          bubblePopTransform var(--uiDurationSpringGentle) var(--uiSpringGentle) var(--bubbleDelay, 0ms) both;
      }

      &.streamingMessage .memberBubbles > .memberBody + .memberBody {
        transform-origin: left bottom;
        animation:
          bubblePopOpacity var(--uiDurationBase) var(--uiEaseOutExpo) calc(var(--bubbleIndex, 0) * 55ms) both,
          bubblePopTransform var(--uiDurationSpringGentle) var(--uiSpringGentle) calc(var(--bubbleIndex, 0) * 55ms) both;
      }

      // 工具行：状态变化时图标重新挂载并弹一下，失败时整行轻轻一晃。只在回复进行中，历史消息重新挂载时不播放。
      &.streamingMessage .botToolLine {
        .lineIcon { animation: iconPop var(--uiDurationSpringSnappy) var(--uiSpringSnappy) both; }
        &[data-status="error"] .lineToggle { animation: lineShake 420ms var(--uiEaseOutExpo); }
      }

      &.userMessage .messageActions {
        justify-content: flex-end;
      }

      &.editingMessage .chatEntry.user .chatDetail {
        width: 100%;
        max-width: 100%;
        padding: 0;
        background: transparent;
      }
    }

    .chatEntry {
      display: flex;
      width: 100%;
      min-width: 0;
      transform-origin: left top;

      .chatDetail {
        width: 100%;
        max-width: 100%;
        min-width: 0;
        padding: 0;
      }

      &.relay .chatDetail {
        width: auto;
        max-width: 85%;
        padding: 8px 12px;
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);

        .relayHeader {
          display: flex;
          align-items: center;
          gap: 6px;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
        }

        .relayPrompt {
          display: -webkit-box;
          overflow: hidden;
          -webkit-box-orient: vertical;
          -webkit-line-clamp: 3;
          color: var(--uiTextSecondary);
        }
      }

      /* 11.4 用户消息：右对齐，最大宽 85%，fillDefault 底板，圆角 md 12，内边距 8 12，字号 13/20 */
      &.user {
        justify-content: flex-end;
        transform-origin: right bottom;

        .chatDetail {
          width: auto;
          max-width: 85%;
          padding: 8px 12px;
          border-radius: var(--uiRadiusMd);
          background: var(--uiChatBubbleUser, var(--uiFillDefault));
          box-shadow: none;
        }
      }
    }

    // §9.4 思考光点：8px 实心点 + 32px 光云，与输入浮岛光云同一呼吸；文字扫光。
    .streamingIndicator {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace10);
      height: 24px;
      padding-left: 2px;

      .thinkingLabel {
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
        font-weight: 500;
        color: var(--uiTextSecondary);
        background: linear-gradient(
          90deg,
          var(--uiTextSecondary) 0%,
          var(--uiTextSecondary) 36%,
          var(--uiTextPrimary) 50%,
          var(--uiTextSecondary) 64%,
          var(--uiTextSecondary) 100%
        );
        background-size: 220% 100%;
        -webkit-background-clip: text;
        background-clip: text;
        -webkit-text-fill-color: transparent;
        animation: aiThinkingShimmer var(--uiDurationShimmer) linear infinite;
      }
    }

    .messageContent {
      display: flex;
      flex-direction: column;
      gap: 6px;
      min-width: 0;
      overflow-wrap: anywhere;
      color: var(--uiTextPrimary);

      .messageReasoning {
        min-width: 0;

        .reasoningToggle {
          display: flex;
          align-items: center;
          gap: 6px;
          width: 100%;
          min-height: 28px;
          padding: 4px 8px;
          border: none;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          text-align: left;
          cursor: pointer;
          transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);

          &:hover,
          &:focus-visible {
            outline: none;
            background: var(--uiFillDefault);
          }

          .expandIcon {
            flex-shrink: 0;
            color: var(--uiTextSecondary);
            transition: transform var(--uiDurationFast) var(--uiEaseStandard);

            &.open { transform: rotate(90deg); }
          }
        }

        .reasoningBody {
          padding: 6px 0 4px 20px;
          color: var(--uiTextSecondary);
          font-family: var(--uiFontMono);
        }

        // 思考还在输出：图标位换成 §9.4 思考光点，标题扫光。
        &.live .reasoningLabel {
          background: linear-gradient(
            90deg,
            var(--uiTextSecondary) 0%,
            var(--uiTextSecondary) 36%,
            var(--uiTextPrimary) 50%,
            var(--uiTextSecondary) 64%,
            var(--uiTextSecondary) 100%
          );
          background-size: 220% 100%;
          -webkit-background-clip: text;
          background-clip: text;
          -webkit-text-fill-color: transparent;
          animation: aiThinkingShimmer var(--uiDurationShimmer) linear infinite;
        }
      }

      .reasoningHeader {
        display: inline-flex;
        align-items: center;
        gap: 6px;
        color: var(--uiTextSecondary);

        .thinkingDuration {
          font-variant-numeric: tabular-nums;
        }
      }

      // 运行中的思考与工具步骤：14px 图标位里的品牌色光点。
      .reasoningPulse,
      .stepPulse {
        position: relative;
        display: inline-grid;
        flex-shrink: 0;
        place-items: center;
        width: 14px;
        height: 14px;

        &::before {
          content: "";
          width: 6px;
          height: 6px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrand);
          animation: aiPulseCore var(--uiDurationPulse) var(--uiEaseInOut) infinite;
        }
      }

      .messageText {
        white-space: pre-wrap;
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);

        .userQuoteList {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace6);
          margin-bottom: var(--uiSpace6);

          &:last-child {
            margin-bottom: 0;
          }
        }

        .userQuoteCard {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace4);
          padding: var(--uiSpace6) var(--uiSpace8);
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillSubtle);
        }

        .userQuoteSource {
          display: flex;
          align-items: flex-start;
          gap: var(--uiSpace6);
          min-width: 0;
          padding-left: var(--uiSpace8);
          border-left: 2px solid var(--uiBorderControl);
        }

        .userQuoteIndex {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          flex-shrink: 0;
          min-width: 20px;
          height: 18px;
          padding: 0 var(--uiSpace4);
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
          font-size: var(--uiFontCaption);
          font-weight: 600;
        }

        .userQuoteBody {
          display: flex;
          flex: 1;
          flex-direction: column;
          align-items: flex-start;
          gap: var(--uiSpace2);
          min-width: 0;
        }

        .userQuoteText {
          display: -webkit-box;
          margin: 0;
          overflow: hidden;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          white-space: pre-wrap;
          overflow-wrap: anywhere;
          -webkit-box-orient: vertical;
          -webkit-line-clamp: 3;

          &.expanded {
            display: block;
            -webkit-line-clamp: unset;
          }
        }

        .userQuoteToggle {
          padding: 0 var(--uiSpace4);
          border: 0;
          border-radius: var(--uiRadiusSm);
          background: transparent;
          color: var(--uiTextTertiary);
          font: inherit;
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          cursor: pointer;
          user-select: none;

          &:hover {
            color: var(--uiTextPrimary);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiFocusPlate);
            color: var(--uiTextPrimary);
          }
        }

        .userQuoteReply {
          display: flex;
          align-items: flex-start;
          gap: var(--uiSpace6);
          padding-top: var(--uiSpace4);
          border-top: 1px solid var(--uiBorderSubtle);
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
        }

        .userQuoteReplyIcon {
          flex-shrink: 0;
          margin-top: 3px;
          color: var(--uiBrandText);
        }

        .userQuoteReplyText {
          flex: 1;
          min-width: 0;
          white-space: pre-wrap;
          word-break: break-word;
        }
      }

      .messageStatus {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }

      .messageError {
        padding: 6px 10px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiDangerTint);
        color: var(--uiDangerText);
        font-size: var(--uiFontLabel);
      }

      .reportHeader {
        display: flex;
        align-items: center;
        gap: 6px;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }

      .messageMarkdown {
        display: block;
        min-width: 0;
        max-width: 100%;
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
      }

      .memberStatusMessage {
        display: flex;
        align-items: flex-start;
        gap: var(--uiSpace8);
        padding: var(--uiSpace4) 0;

        .memberAvatar {
          display: inline-flex;
          flex-shrink: 0;
          padding: 2px;
          margin: -2px;
          border: none;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

          &:hover { transform: scale(1.08); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); transform: scale(1.08); }
        }

        .memberBubbles {
          display: flex;
          flex-direction: column;
          align-items: flex-start;
          gap: var(--uiSpace8);
          min-width: 0;
          max-width: 85%;
        }

        .memberBody {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace4);
          min-width: 0;
          max-width: 100%;
          box-sizing: border-box;
          padding: 8px 12px;
          border-radius: var(--uiRadiusMd);
          background: var(--uiChatBubbleAssistant, var(--uiFillSubtle));
          box-shadow: none;
        }

        .memberName {
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
        }
      }

      .botNoticeGroup {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: var(--uiSpace4);
        width: 100%;
        padding: var(--uiSpace4) 0;

        .noticeGroupToggle {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          gap: 6px;
          max-width: 100%;
          padding: 4px 12px;
          border: none;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font: inherit;
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          cursor: pointer;
          transition: background-color var(--uiDurationInstant) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

          &:hover,
          &:focus-visible {
            outline: none;
            background: var(--uiFillDefault);
            color: var(--uiTextPrimary);
          }

          &:active {
            transform: scale(0.96);
            transition-duration: var(--uiDurationInstant);
          }

          .noticeGroupCount {
            flex-shrink: 0;
            white-space: nowrap;
            font-variant-numeric: tabular-nums;
          }

          .noticeGroupLatest {
            min-width: 0;
            overflow: hidden;
            color: var(--uiTextTertiary);
            text-overflow: ellipsis;
            white-space: nowrap;

            &::before {
              content: "·";
              margin-right: 6px;
            }
          }

          .noticeGroupChevron {
            flex-shrink: 0;
            color: var(--uiTextTertiary);
          }
        }

        &[data-status="error"] .noticeGroupToggle {
          color: var(--uiDangerText);
        }

        .noticeGroupItems {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace2);
          width: 100%;
          animation: messageFade var(--uiDurationBase) var(--uiEaseOutExpo) both;
        }
      }

      // Harness 执行时间线（§11.11）：与思考、单个工具同一种行——无底板，悬停才铺 fillSubtle；左侧 14px 图标位，
      // 尾部是 tabular-nums 的增删行数、耗时与展开箭头；展开的步骤挂在图标中线的 1.5px 竖轨上。
      .harnessTimeline {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace2);
        min-width: 0;

        .harnessTimelineToggle,
        .timelineStepToggle {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          width: 100%;
          min-width: 0;
          min-height: 30px;
          padding: var(--uiSpace4) var(--uiSpace8);
          border: none;
          border-radius: var(--uiRadiusSm);
          background: transparent;
          color: var(--uiTextSecondary);
          font: inherit;
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          text-align: left;
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover {
            background: var(--uiFillSubtle);
            color: var(--uiTextPrimary);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiFocusPlate);
            color: var(--uiTextPrimary);
          }
        }

        .harnessTimelineToggle {
          .timelineLeading {
            display: flex;
            flex: 1;
            align-items: center;
            gap: var(--uiSpace8);
            min-width: 0;
          }

          .timelinePulseDot {
            position: relative;
            flex-shrink: 0;
            width: 6px;
            height: 6px;
            margin-inline: 4px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiBrand);
            animation: aiPulseCore var(--uiDurationPulse) var(--uiEaseInOut) infinite;

            &::after {
              content: "";
              position: absolute;
              inset: 0;
              border-radius: inherit;
              background: color-mix(in oklch, var(--uiBrand) 34%, transparent);
              animation: aiPulseHalo var(--uiDurationPulse) var(--uiEaseOutExpo) infinite;
            }
          }

          .timelineStatusIcon {
            flex-shrink: 0;
            width: 14px;
            height: 14px;

            &.done { color: var(--uiTextTertiary); }
            &.error { color: var(--uiDangerIcon); }
          }

          .timelineTitle {
            flex-shrink: 0;
            font-weight: 500;
            font-variant-numeric: tabular-nums;
            white-space: nowrap;

            &.shimmer {
              background: linear-gradient(
                90deg,
                var(--uiTextSecondary) 0%,
                var(--uiTextSecondary) 36%,
                var(--uiTextPrimary) 50%,
                var(--uiTextSecondary) 64%,
                var(--uiTextSecondary) 100%
              );
              background-size: 220% 100%;
              -webkit-background-clip: text;
              background-clip: text;
              -webkit-text-fill-color: transparent;
              animation: aiThinkingShimmer var(--uiDurationShimmer) linear infinite;
            }
          }

          .processTickerViewport {
            position: relative;
            flex: 1;
            min-width: 0;
            height: var(--uiLineBodySm);
            overflow: hidden;
          }

          .processTickerLine {
            position: absolute;
            inset: 0;
            display: flex;
            align-items: center;
            gap: var(--uiSpace8);
            min-width: 0;
          }

          .timelineLatest {
            min-width: 0;
            overflow: hidden;
            color: var(--uiTextTertiary);
            font-family: var(--uiFontMono);
            font-size: var(--uiFontLabel);
            text-overflow: ellipsis;
            white-space: nowrap;

            &.proseSnippet {
              font-family: var(--uiFontSans);
            }
          }

          .timelineStats {
            display: flex;
            flex-shrink: 0;
            align-items: center;
            gap: var(--uiSpace8);
            white-space: nowrap;
          }
        }

        .timelineChevron,
        .stepChevron {
          flex-shrink: 0;
          color: var(--uiTextTertiary);
          transition: transform var(--uiDurationFast) var(--uiEaseStandard);

          &.open { transform: rotate(90deg); }
        }

        .timelineDiffStats {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 600;
          font-variant-numeric: tabular-nums;

          .diffAdded { color: var(--uiDiffAddText); }
          .diffRemoved { color: var(--uiDiffDelText); }
        }

        .timelineDuration {
          flex-shrink: 0;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-variant-numeric: tabular-nums;
        }

        // 竖轨落在 14px 图标位的中线上（行内边距 8 + 图标半宽 7 - 线宽一半）。
        .harnessTimelineSteps {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace2);
          margin-left: calc(var(--uiSpace8) + 7px - 0.75px);
          padding-left: var(--uiSpace6);
          border-left: 1.5px solid var(--uiBorderDefault);
          animation: messageFade var(--uiDurationBase) var(--uiEaseOutExpo) both;
        }

        .harnessTimelineStep {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace4);
          min-width: 0;

          .timelineStepToggle {
            .stepIcon {
              flex-shrink: 0;
              color: var(--uiTextTertiary);
            }

            .stepName {
              flex-shrink: 0;
              max-width: 40%;
              overflow: hidden;
              font-weight: 500;
              text-overflow: ellipsis;
              white-space: nowrap;
            }

            .stepTarget {
              flex: 1;
              min-width: 0;
              overflow: hidden;
              color: var(--uiTextTertiary);
              font-family: var(--uiFontMono);
              font-size: var(--uiFontLabel);
              text-overflow: ellipsis;
              white-space: nowrap;

              &.proseSnippet {
                font-family: var(--uiFontSans);
              }
            }

            .stepMeta {
              display: flex;
              flex-shrink: 0;
              align-items: center;
              gap: var(--uiSpace8);
              margin-left: auto;
              white-space: nowrap;
            }

            .stepStatus {
              font-size: var(--uiFontCaption);
              line-height: var(--uiLineCaption);
              color: var(--uiDangerText);
            }
          }

          &[data-status="error"] .timelineStepToggle .stepIcon,
          &[data-status="interrupted"] .timelineStepToggle .stepIcon { color: var(--uiDangerIcon); }

          .timelineStepBody {
            min-width: 0;
            padding: 0 0 var(--uiSpace6) var(--uiSpace8);

            &.processThinkingBody {
              color: var(--uiTextSecondary);
              font-size: var(--uiFontBodySm);
              line-height: var(--uiLineBodySm);
            }
          }
        }

        .processSingleThinking {
          min-width: 0;
          padding: var(--uiSpace2) 0 var(--uiSpace4) var(--uiSpace6);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
        }

        .processSingleTool {
          min-width: 0;
          padding: var(--uiSpace2) 0 var(--uiSpace4) var(--uiSpace4);
        }

        .processStatusRoll-enter-active,
        .processStatusRoll-leave-active {
          transition:
            transform var(--uiDurationBase) var(--uiEaseOutExpo),
            opacity var(--uiDurationFast) var(--uiEaseStandard);
        }

        .processStatusRoll-enter-from {
          opacity: 0;
          transform: translateY(100%);
        }

        .processStatusRoll-leave-to {
          opacity: 0;
          transform: translateY(-100%);
        }
      }
    }
  }

  &.harnessSurface {
    .messageViewport {
      // 保持 .messageList 满宽承接左右留空滚轮热区与右缘滚动条，同时把 .messageSpace 居中限宽为阅读列：
      // 宽屏拖拽左右分栏时行宽不变，避免虚拟列表对每条 .messageRow 逐帧触发 ResizeObserver 与 rAF 测量。
      .messageSpace {
        width: min(100%, calc(880px + var(--uiSpace24) * 2));
        margin-inline: auto;
      }

      .messageRow {
        padding: 0 var(--uiSpace24) var(--uiSpace20);

        &.userMessage {
          padding-bottom: var(--uiSpace24);
        }

        .messageActions {
          margin-top: var(--uiSpace6);
        }

        .messageTimestamp {
          padding-inline: var(--uiSpace4);
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          font-variant-numeric: tabular-nums;
          line-height: 1;
          white-space: nowrap;
          user-select: none;
        }
      }

      .messageRow > .chatEntry,
      .messageRow > .goalRoundDivider,
      .messageRow > .messageActions,
      .messageRow > .messageTime {
        width: min(100%, 880px);
        margin-inline: auto;
      }

      // 思考与单个工具调用（toolMessage 的通用行）在 Harness 里与执行时间线同一种行：
      // 图标 + 名称 + 目标靠左，耗时与箭头靠右；展开内容挂在图标中线的竖轨上，思考正文用正文字体。
      .messageContent .messageReasoning {
        .reasoningToggle {
          gap: var(--uiSpace8);
          min-height: 30px;
          padding: var(--uiSpace4) var(--uiSpace8);
          background: transparent;
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);

          &:hover {
            background: var(--uiFillSubtle);
            color: var(--uiTextPrimary);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiFocusPlate);
            color: var(--uiTextPrimary);
          }

          .expandIcon {
            order: 2;
            color: var(--uiTextTertiary);
          }
        }

        .reasoningHeader {
          display: flex;
          flex: 1;
          gap: var(--uiSpace8);
          min-width: 0;
          color: inherit;

          .reasoningIcon { flex-shrink: 0; color: var(--uiTextTertiary); }
          .reasoningLabel { font-weight: 500; }

          .thinkingDuration {
            margin-left: auto;
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
          }
        }

        .reasoningBody,
        &.toolCall:not(.inTimeline) .toolDetails {
          margin-left: calc(var(--uiSpace8) + 7px - 0.75px);
          border-left: 1.5px solid var(--uiBorderDefault);
        }

        .reasoningBody {
          padding: var(--uiSpace2) 0 var(--uiSpace4) var(--uiSpace12);
          color: var(--uiTextSecondary);
          font-family: var(--uiFontSans);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
        }

        &.toolCall:not(.inTimeline) .toolDetails {
          padding: var(--uiSpace4) 0 var(--uiSpace4) var(--uiSpace12);
        }

        .toolHeader {
          gap: var(--uiSpace8);
          color: inherit;

          .toolIcon { flex-shrink: 0; color: var(--uiTextTertiary); }

          .toolName {
            flex-shrink: 0;
            max-width: 40%;
            font-weight: 500;
          }

          .toolState {
            color: var(--uiDangerText);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
          }
        }

        &.toolCall[data-status="error"] .toolHeader .toolIcon,
        &.toolCall[data-status="interrupted"] .toolHeader .toolIcon { color: var(--uiDangerIcon); }
      }
    }
  }
}

// 透明度在前段就到位，位移和缩放按弹簧走完全程（带一点回弹）。
@keyframes messageRise {
  0% { opacity: 0; transform: translateY(16px) scale(0.94); }
  25% { opacity: 1; }
  100% { opacity: 1; transform: none; }
}

// 不用 filter：模糊要逐帧重画整段内容，段里有大图或视频时会掉帧。
@keyframes partRise {
  0% { opacity: 0; transform: translateY(10px) scale(0.96); }
  30% { opacity: 1; }
  100% { opacity: 1; transform: none; }
}

@keyframes messageFade {
  from { opacity: 0; transform: translateY(4px); }
}

@keyframes bubblePopOpacity {
  from { opacity: 0; }
  to { opacity: 1; }
}

@keyframes bubblePopTransform {
  from { transform: translateY(10px) scale(0.97); }
  to { transform: none; }
}

@keyframes iconPop {
  from { opacity: 0; transform: scale(0.4) rotate(-20deg); }
}

@keyframes lineShake {
  20% { transform: translateX(-4px); }
  45% { transform: translateX(3px); }
  70% { transform: translateX(-2px); }
}

@keyframes aiPulseCore {
  0%, 100% { transform: scale(1); opacity: 0.92; }
  50% { transform: scale(1.16); opacity: 1; }
}

@keyframes aiPulseHalo {
  0% { transform: scale(1); opacity: 0.55; }
  70%, 100% { transform: scale(2.5); opacity: 0; }
}

@keyframes aiThinkingShimmer {
  0% { background-position: 100% 0; }
  100% { background-position: -100% 0; }
}

@media (prefers-reduced-motion: reduce) {
  .agentConversation {
    .messageRow.streamingMessage .botToolLine[data-status="error"] .lineToggle,
    .messageRow .messageContent > .botReplyBubble.livePopBubble,
    .messageRow.streamingMessage .memberBubbles > .memberBody + .memberBody,
    .messageRow.enteringMessage .chatEntry.assistant > .chatDetail > .messageContent > .botReplyBubble + .botReplyBubble,
    .messageRow.enteringMessage .memberBubbles > .memberBody + .memberBody { animation: none; }

    .streamingIndicator {
      .thinkingLabel {
        animation: none;
        background: none;
        -webkit-text-fill-color: currentColor;
        color: var(--uiTextSecondary);
      }
    }

    .harnessTimeline .harnessTimelineToggle {
      .timelinePulseDot,
      .timelinePulseDot::after { animation: none; }
      .timelinePulseDot::after { opacity: 0; }

      .timelineTitle.shimmer {
        animation: none;
        background: none;
        -webkit-text-fill-color: currentColor;
        color: var(--uiTextPrimary);
      }

      .processStatusRoll-enter-active,
      .processStatusRoll-leave-active {
        transition: none;
      }
    }
  }
}
</style>

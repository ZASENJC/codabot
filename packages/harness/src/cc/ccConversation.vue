<template>
  <div ref="rootRef" class="ccConversation" @dragenter.capture="onDragEnter" @dragover.capture="onDragOver" @dragleave.capture="onDragLeave" @drop.capture="onDrop">
    <div ref="scrollRef" class="ccScroll" :class="{ draftMode: !session }" @scroll.passive="onListScroll">
      <!-- 草稿态：选执行位置（远程主机 + 远端目录），发出第一条时在那里新开终端运行原版 CLI（§6.2） -->
      <sessionStart
        v-if="!session"
        :kernel="effectiveAdapter"
        :name="brandName"
        remote
        :localTitle="isAgy && !localAgyAvailable ? '配置本机 Antigravity' : `切换到本机 ${brandName}`"
        @switchLocation="isCodex ? emit('switchToLocalCodex') : emit('switchToLocalAgy')">
        <div v-if="!remote.hosts.value.length" class="ccDraftEmpty">
          <actionButton variant="ink" size="medium" @click="emit('openRemote')">
            <icon-plus :size="16" aria-hidden="true" />
            添加远程主机
          </actionButton>
        </div>
        <div v-else class="ccPlace" role="group" aria-label="运行位置">
          <div class="ccPlaceRow">
            <span class="ccPlaceLabel"><icon-server :size="16" aria-hidden="true" />主机</span>
            <select v-model="draftHostId" class="ccSelect" aria-label="远程主机">
              <option v-for="host in remote.hosts.value" :key="host.hostId" :value="host.hostId">
                {{ host.alias }}{{ hostConnected(host.hostId) ? "" : "（未连接）" }}
              </option>
            </select>
            <span v-if="hostConnected(draftHostId)" class="ccConnected">
              <icon-check :size="14" aria-hidden="true" />已连接
            </span>
            <actionButton v-else-if="draftHostId" variant="ink" size="small" :disabled="connector.busy.value" @click="connector.connect(draftHostId)">
              {{ connector.busy.value ? "连接中…" : "连接" }}
            </actionButton>
          </div>
          <div class="ccPlaceRow">
            <span class="ccPlaceLabel"><icon-folder :size="16" aria-hidden="true" />目录</span>
            <input v-model.trim="draftCwd" class="ccInput" placeholder="输入远程目录的绝对路径" spellcheck="false" aria-label="远端目录" :aria-invalid="Boolean(draftHint)" />
            <actionButton variant="secondary" size="small" :disabled="!hostConnected(draftHostId)" @click="pickerOpen = true">浏览</actionButton>
          </div>
          <p v-if="draftHint" class="ccPlaceHint" role="status">{{ draftHint }}</p>
        </div>

        <!-- 接入已有终端与续接远端历史（TV5） -->
        <div v-if="hostConnected(draftHostId)" class="ccResume">
          <section v-if="attachable.length" class="ccResumeGroup" aria-label="可接入的终端">
            <div class="ccResumeHead">运行中的终端</div>
            <button v-for="item in attachable" :key="item.terminalId" type="button" class="ccResumeItem" :disabled="busyResume" @click="attachExisting(item.terminalId)">
              <img :src="brandLogo" class="ccResumeLogo" alt="" aria-hidden="true" />
              <span class="ccResumeName" :title="item.title">{{ item.title }}</span>
              <span class="ccResumeMeta">{{ item.workDir || item.cwd || "" }}</span>
              <span class="ccResumeAction">接入</span>
            </button>
          </section>
          <section v-if="isAgy || draftCwd.startsWith('/')" class="ccResumeGroup" :aria-label="historySectionLabel">
            <div class="ccResumeHead">
              <span>{{ historyState.loading || historyState.error || historyState.items.length ? historySectionLabel : historyEmptyText }}</span>
              <button type="button" class="ccLinkBtn" :disabled="historyState.loading" @click="loadHistory()">刷新</button>
            </div>
            <p v-if="historyState.loading && !historyState.items.length" class="ccResumeNote">正在读取…</p>
            <p v-else-if="historyState.error" class="ccResumeNote error">{{ historyState.error }}</p>
            <button v-for="item in historyState.items.slice(0, historyShown)" :key="item.sessionId" type="button" class="ccResumeItem" :disabled="busyResume" @click="resumeHistory(item)">
              <span class="ccResumeName" :title="item.title || item.sessionId">{{ item.title || `会话 ${item.sessionId.slice(0, 8)}` }}</span>
              <span class="ccResumeMeta" :title="item.cwd || undefined">{{ historyMeta(item) }}</span>
              <span class="ccResumeAction">{{ openSessionMap.has(item.sessionId) ? "打开" : "续接" }}</span>
            </button>
          </section>
        </div>
      </sessionStart>

      <div v-else ref="messageListRef" class="ccMessageList" data-harness-quote-root="1">
        <button v-if="conv?.hasMore" type="button" class="ccOlder" data-quote-skip="1" :disabled="conv.loadingOlder" @click="loadOlder">
          {{ conv.loadingOlder ? "正在载入…" : conv.olderFailed ? "载入失败，重试" : "载入更早的消息" }}
        </button>
        <div v-if="conv?.loading && !conv.entries.length" class="ccCenter" data-quote-skip="1">
          <component :is="spinnerIcon" :size="14" />
          <span>正在读取会话记录…</span>
        </div>
        <p v-else-if="conv?.error" class="ccCenter" data-quote-skip="1">{{ conv.error }}</p>
        <p v-else-if="!view.messages.length && !store.startPhase.value && !ended" class="ccCenter" data-quote-skip="1">
          {{ `${session.cwd} · 发出第一条消息后，会话会出现在这里。` }}
        </p>

        <messageRows
          :messages="rows"
          :busy="working"
          :directory="session.cwd"
          remoteFiles
          :capabilities="{ userCopy: true, assistantCopy: true }" />

        <!-- 排队中：工作中发出的消息，CC 回合结束后自动送达（§6.4）；会话记录还没写排队时用屏幕上的 -->
        <div v-for="(text, index) in pendingQueue" :key="`q${index}`" class="ccQueued" data-quote-skip="1">
          <span class="ccQueuedTag">排队中</span>
          <span class="ccQueuedText">{{ text }}</span>
          <button v-if="canRecall && index === pendingQueue.length - 1" type="button" class="ccLinkBtn muted" :disabled="answering" title="取回到输入框修改" @click="recallQueue">撤回</button>
        </div>
        <div v-if="working && conv?.live?.canBackground" class="ccQueued" data-quote-skip="1">
          <button type="button" class="ccLinkBtn muted" :disabled="answering" title="命令继续在后台跑，先回到对话" @click="moveToBackground">转到后台运行</button>
        </div>

        <!-- 启动时遇终端交互对话框（信任目录、登录等）：留在消息流给出完整说明与跳转按钮 -->
        <div v-if="store.startPhase.value === 'blocked'" class="ccAwait" data-quote-skip="1" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>{{ brandName }} 启动时需要在终端作答（{{ dialogLabel }}），完成后会自动发出第一条消息</span>
          <button type="button" class="ccLinkBtn" @click="openTerminal">去终端</button>
        </div>

        <!-- 等待主人：编号菜单与快捷键权限横幅在中栏作答（权限菜单、子代理权限横幅、提问菜单、模型选择器，TV5），信任、登录、引导类只去终端（§6.5） -->
        <div v-if="dialogCard" class="ccDialog" data-quote-skip="1" role="group" :aria-label="dialogCardLabel">
          <div class="ccDialogHead">
            <component :is="dialogCardIcon" :size="15" :class="{ ccDialogWarnIcon: dialogCard.kind === 'permission' }" aria-hidden="true" />
            <span class="ccDialogKind">{{ dialogCardLabel }}</span>
            <span class="ccSpacer" />
            <button type="button" class="ccLinkBtn muted" @click="openTerminal">去终端</button>
          </div>
          <pre v-if="dialogBodyText" class="ccDialogTitle" :class="{ ccDialogScreen: dialogCard.screen?.length }">{{ dialogBodyText }}</pre>
          <div v-if="isShortcutDialog" class="ccDialogActions" role="group" aria-label="权限操作">
            <actionButton
              v-for="(action, index) in dialogCard.actions"
              :key="action.key"
              :variant="isPrimaryShortcut(action, index) ? 'ink' : 'secondary'"
              size="small"
              :disabled="answering"
              @click="chooseShortcut(action)">
              <span>{{ shortcutActionLabel(action) }}</span>
              <kbd class="ccActionKey">{{ action.key }}</kbd>
            </actionButton>
          </div>
          <div v-else-if="dialogCard.options.length" class="ccDialogOptions" role="list">
            <button
              v-for="(option, index) in dialogCard.options"
              :key="index"
              type="button"
              role="listitem"
              class="ccOption"
              :class="{ current: dialogCard.picker === 'model' && optionParts(option).current }"
              :disabled="answering"
              @click="chooseOption(index)">
              <span class="ccOptionNum">{{ optionNumber(index) }}</span>
              <span class="ccOptionText">{{ optionParts(option).label }}<small v-if="dialogCard.details?.[index]" class="ccOptionDetail">{{ dialogCard.details[index] }}</small></span>
              <span v-if="optionParts(option).desc" class="ccOptionDesc">{{ optionParts(option).desc }}</span>
            </button>
          </div>
          <div v-if="dialogCard.keypad" class="ccDialogKeys" role="group" aria-label="终端按键">
            <actionButton
              v-for="item in panelKeys"
              :key="item.key"
              variant="secondary"
              size="small"
              iconOnly
              :title="item.label"
              :aria-label="item.label"
              :disabled="answering"
              @click="pressPanelKey(item.key)">
              <component :is="item.icon" :size="15" aria-hidden="true" />
            </actionButton>
            <actionButton v-for="hint in panelHints" :key="hint.key" variant="secondary" size="small" :disabled="answering" @click="pressPanelKey(hint.key)">
              <span>{{ hint.key === "Right" ? "下一题" : hint.label }}</span>
              <kbd v-if="hint.key !== 'Right'" class="ccActionKey">{{ hint.key }}</kbd>
            </actionButton>
            <input
              v-model="panelText"
              class="ccPanelInput"
              type="text"
              spellcheck="false"
              placeholder="输入文字，或直接按方向键、回车"
              aria-label="写到终端面板的文字"
              @keydown="onPanelKeydown" />
          </div>
          <div class="ccDialogFoot">
            <span>{{ dialogFootHint }}</span>
            <span class="ccSpacer" />
            <button v-if="!isShortcutDialog" type="button" class="ccLinkBtn muted" :disabled="answering" @click="cancelDialog">{{ dialogCard.screen?.length ? "关闭" : "取消" }}（Esc）</button>
          </div>
        </div>
        <div v-else-if="awaiting && !store.switchingModel.value && !checkingUsage" class="ccAwait" data-quote-skip="1" role="alert">
          <icon-alert-triangle :size="15" aria-hidden="true" />
          <span>需要在终端作答：{{ dialogLabel }}</span>
          <button type="button" class="ccLinkBtn" @click="openTerminal">去终端</button>
        </div>

        <!-- 终端已结束、连接已断开或远端发现的历史会话：记录只读；发消息或「继续会话」即接回仍在运行的远端会话，否则在原目录续接（§6.2） -->
        <div v-if="ended && !store.startPhase.value" class="ccEnded" data-quote-skip="1" role="status">
          <icon-history :size="15" aria-hidden="true" />
          <span>{{ endedHint }}</span>
          <span class="ccSpacer" />
          <template v-if="hostConnected(session.hostId)">
            <button type="button" class="ccLinkBtn" :disabled="sending || openingTerminal" @click="resumeInTerminal()">打开终端</button>
            <button type="button" class="ccLinkBtn" :disabled="sending || openingTerminal" @click="resumeNow()">继续会话</button>
          </template>
          <button v-else type="button" class="ccLinkBtn" :disabled="connector.busy.value" @click="connector.connect(session.hostId)">
            {{ connector.busy.value ? "连接中…" : "连接" }}
          </button>
        </div>
      </div>
    </div>
    <backToLatest :visible="Boolean(session) && !stickToBottom" :pending="pendingBelow" @go="pinToBottom" />

    <!-- 输入框上方一行：进行中的子代理与后台任务，完成通知的正文收在这里，不塞进消息流 -->
    <ccTaskBar
      v-if="session && (tasks.length || (!ended && liveBackground.length))"
      :tasks="tasks"
      :liveBackground="liveBackground"
      :ended="ended"
      :sessionId="session.sessionId"
      :directory="session.cwd"
      :composerExpanded="composerExpanded"
      :metaOf="taskMeta"
      :loadFull="loadFullText"
      @openTerminal="openTerminal" />

    <div v-if="nextDraft" class="ccConflict" :class="{ isWide: composerExpanded }" role="status">
      <span>有 {{ queuedDrafts.length }} 条草稿待取回，仅保存在内存中，退出后丢失。</span>
      <span v-if="nextDraft.deliveryUnknown">下一条是否送达尚未确认。</span>
      <button type="button" class="ccLinkBtn" :disabled="sending || inputDisabled || !!conflict" @click="recoverDraft">
        {{ hasInput ? "暂存当前内容并取回下一条" : "取回草稿" }}
      </button>
    </div>
    <div v-if="deliveryUnknown" class="ccConflict" :class="{ isWide: composerExpanded }" role="alert">
      <span>远端可能已收到这条消息。请先核对会话记录，避免重复发送。</span>
      <button type="button" class="ccLinkBtn" @click="deliveryUnknown = false">已核对记录</button>
    </div>

    <!-- 终端输入框里已有半句（PROMPT_NOT_EMPTY） -->
    <div v-if="conflict" class="ccConflict" :class="{ isWide: composerExpanded }" role="alertdialog" aria-label="终端输入框里有未发送的文字">
      <span>终端输入框里已有未发送的文字。</span>
      <button type="button" class="ccLinkBtn" :disabled="sending" @click="resolveConflict('clear')">清空终端输入框后发送</button>
      <button type="button" class="ccLinkBtn" @click="resolveConflict('terminal')">去终端</button>
      <button type="button" class="ccLinkBtn muted" @click="resolveConflict('cancel')">取消</button>
    </div>

    <transferList
      class="ccTransfers"
      :class="{ isWide: composerExpanded }"
      :items="attachmentUploads.items.value"
      @cancel="attachmentUploads.cancel"
      @dismiss="attachmentUploads.dismiss" />
    <transferList
      class="ccTransfers"
      :class="{ isWide: composerExpanded }"
      :items="transfers.items.value"
      @retry="transfers.retry"
      @cancel="transfers.cancel"
      @dismiss="transfers.dismiss" />

    <!-- 对话框上方像素风格状态进度行（自适应跟随输入浮岛宽度与高度） -->
    <harnessProgress
      :status="progressStatus"
      :timing="working"
      :sessionKey="session?.sessionId ?? ''"
      :toolCount="turnProgress.toolCount"
      :turnStartedAt="turnProgress.turnStartedAt"
      :tps="liveTps"
      :expanded="composerExpanded" />

    <!-- 底部输入浮岛：与 agy 及 Coda Harness messageInput.harnessSurface 同一结构、展开收起与样式（rows/composerStyle.scss） -->
    <div
      ref="composerRef"
      class="ccComposer harnessSurface"
      :class="{
        harnessExpanded: composerExpanded,
        harnessCollapsed: !composerExpanded,
        harnessOverflowVisible: composerOverflowVisible,
      }"
      @pointerdown="onComposerPointerDown"
      @focusin="onComposerFocusIn"
      @focusout="onComposerFocusOut">
      <component :is="glowField" v-if="glowField" class="inputGlowField" :on="true" :live="working" />

      <div class="harnessCardShell">
        <quoteTray
          v-if="draftQuotes.length"
          :quotes="draftQuotes"
          :disabled="inputDisabled || sending"
          @remove="removeDraftQuote"
          @clear="draftQuotes = []"
          @updateReply="updateDraftQuoteReply"
          @submit="onQuoteTraySubmit" />

        <div v-if="attachments.length" class="ccDraftAttachments">
          <span v-for="(file, index) in attachments" :key="index" class="ccDraftChip">
            <component :is="isImageAttachment(file) ? IconPhoto : IconPaperclip" :size="12" aria-hidden="true" />
            <span>{{ file.name || "图片" }}</span>
            <button type="button" class="ccChipRemove" aria-label="移除附件" @click="attachments.splice(index, 1)">×</button>
          </span>
        </div>

        <div v-if="commandChoices.length" class="ccCommands" role="listbox" aria-label="命令">
          <button v-for="(item, index) in commandChoices" :id="`${commandListId}-${index}`" :key="item.name" type="button" role="option" class="ccOption" :class="{ active: index === commandIndex }" :aria-selected="index === commandIndex" @mousemove="hoverCommand($event, item.name)" @mousedown.prevent @click="acceptCommand(item.name)">
            <span class="ccOptionText">{{ item.name }}</span>
            <span class="ccOptionDesc">{{ item.hint }}</span>
          </button>
        </div>

        <div class="senderBody">
          <div class="senderInput ccSenderInput">
            <textarea
              ref="textareaRef"
              v-model="text"
              class="ccTextarea"
              rows="1"
              :placeholder="ghostDisplay ? '' : placeholder"
              :disabled="inputDisabled"
              :aria-label="`发给 ${brandName}`"
              @input="autoGrow"
              @compositionstart="composing = true"
              @compositionend="composing = false"
              @keydown="onKeydown"
              @paste="onPaste" />
            <div v-if="ghostDisplay" class="ccGhostOverlay" aria-hidden="true"><span class="ccGhostBody"><span v-if="ghostDisplay.prefix" class="ccGhostPrefix">{{ ghostDisplay.prefix }}</span><span class="ccGhostText">{{ ghostDisplay.suffix }}</span></span><kbd class="ccGhostTab">Tab</kbd></div>
          </div>

          <div
            class="senderActionsShell harnessActionsDrawer"
            :inert="!composerExpanded ? true : undefined"
            :aria-hidden="!composerExpanded ? 'true' : undefined">
            <div class="senderActionsInner">
              <div class="senderActions">
                <!-- 左侧：+ 功能菜单与模型（新建 / 续接时是启动参数，会话中直接切换，只改本会话） -->
                <div class="harnessLeadingControls">
                  <dropdownMenu
                    trigger="click"
                    placement="top-start"
                    :offset="8"
                    :disabled="inputDisabled"
                    menuClass="harnessPlusMenu"
                    menuLabel="添加附件与功能"
                    @command="onPlusCommand">
                    <actionButton class="harnessPlusButton" iconOnly compactTouch :disabled="inputDisabled" aria-label="更多功能" title="添加文件、去终端">
                      <icon-plus :size="16" aria-hidden="true" />
                    </actionButton>
                    <template #dropdown>
                      <dropdownItem command="file" :icon="IconPaperclip">
                        <span class="harnessPlusItemLabel">添加文件</span>
                      </dropdownItem>
                      <dropdownItem v-if="session" command="files" :icon="IconFolder" :disabled="!hostConnected(session.hostId)">
                        <span class="harnessPlusItemLabel">远端文件</span>
                      </dropdownItem>
                      <dropdownItem v-if="session && !ended" command="terminal" :icon="IconTerminal2">
                        <span class="harnessPlusItemLabel">去终端</span>
                      </dropdownItem>
                      <dropdownItem v-if="session && ended" command="resumeTerminal" :icon="IconTerminal2" :disabled="!hostConnected(session.hostId)">
                        <span class="harnessPlusItemLabel">打开终端</span>
                      </dropdownItem>
                      <dropdownItem v-if="session && ended" command="resume" :icon="IconPlayerPlay" :disabled="!hostConnected(session.hostId)">
                        <span class="harnessPlusItemLabel">继续会话</span>
                      </dropdownItem>
                    </template>
                  </dropdownMenu>

                  <div v-if="isCodex" class="ccModelSlot">
                    <button type="button" class="ccModelTrigger" :disabled="!session || ended"
                      title="在远程终端使用 /model 选择模型和思考强度" @click="openTerminal">
                      <img :src="codexLogo" alt="" class="ccModelIcon ccModelLogo" />
                      <span class="ccModelName">{{ [liveModelRaw || "Codex", conv?.live?.effort || meta.effort].filter(Boolean).join(" · ") }}</span>
                    </button>
                  </div>
                  <div v-else class="ccModelSlot">
                    <popoverPanel
                      v-model:visible="modelPopOpen"
                      trigger="click"
                      placement="top-start"
                      :offset="10"
                      :width="268"
                      :popperStyle="{ padding: 'var(--uiSpace6)' }"
                      :panelLabel="`选择 ${brandName} 模型`">
                      <template #reference>
                        <button
                          type="button"
                          class="ccModelTrigger"
                          :class="{ isOpen: modelPopOpen }"
                          :disabled="!modelSwitchable"
                          :title="modelTitle"
                          :aria-label="`当前模型：${modelName}`">
                          <modelIcon v-if="modelIcon" :model="modelIconName(currentModel || modelName)" :size="15" class="ccModelIcon" />
                          <img v-else :src="brandLogo" class="ccModelIcon ccModelLogo" alt="" aria-hidden="true" />
                          <span class="ccModelName">{{ modelName }}</span>
                          <component :is="spinnerIcon" v-if="store.switchingModel.value" :size="12" class="ccModelChevron" />
                          <icon-chevron-down v-else :size="13" class="ccModelChevron" aria-hidden="true" />
                        </button>
                      </template>
                      <div class="ccOptionMenu" role="radiogroup" :aria-label="`${brandName} 模型列表`">
                        <button
                          v-for="choice in models"
                          :key="choice.value"
                          type="button"
                          role="radio"
                          class="ccOptionRow"
                          :aria-checked="choice.value === currentModel"
                          @click="pickModelChoice(choice.value)">
                          <modelIcon v-if="modelIcon" :model="modelIconName(choice.value)" :size="15" class="ccOptionLeadIcon" />
                          <span class="ccOptionText">
                            <strong>{{ choice.label }}</strong>
                            <span v-if="choice.description">{{ choice.description }}</span>
                          </span>
                          <icon-check v-if="choice.value === currentModel" class="ccOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                        <p class="ccOptionFoot">{{ modelFoot }}</p>
                      </div>
                    </popoverPanel>
                  </div>
                </div>

                <!-- 右侧：思考强度（Coda 同款滑块，仅显示当前模型支持的档位；不支持时隐藏）、上下文用量、权限模式 -->
                <thinkingSlider
                  v-if="!isCodex && thinkingSlider && effortLevels.length"
                  :modelValue="effortValue"
                  :levels="effortLevels"
                  :allowDefault="effortAllowDefault"
                  :active="true"
                  :disabled="!effortSwitchable"
                  @commit="onCommitEffort" />
                <span v-if="session && meta.contextTokens" class="ccUsageChip tabularNums" title="最近一次请求的上下文用量">
                  {{ formatTokens(meta.contextTokens) }}
                </span>
                <popoverPanel
                  v-if="!isCodex && session && !ended && currentMode"
                  v-model:visible="modePopOpen"
                  trigger="click"
                  placement="top-end"
                  :offset="10"
                  :width="288"
                  :popperStyle="{ padding: 'var(--uiSpace6)' }"
                  :panelLabel="`${brandName} 权限模式`">
                  <template #reference>
                    <actionButton
                      class="ccActionIconBtn"
                      :class="{ isWarn: currentMode === 'bypassPermissions' }"
                      iconOnly
                      compactTouch
                      :disabled="awaiting || switching"
                      :title="`权限：${modeLabel(currentMode)}`"
                      :aria-label="`权限：${modeLabel(currentMode)}`">
                      <component :is="modeIcon(currentMode)" :size="18" aria-hidden="true" />
                    </actionButton>
                  </template>
                  <div class="ccOptionMenu ccPermissionMenu" role="radiogroup" :aria-label="`${brandName} 权限模式`">
                    <button
                      v-for="mode in modeChoices"
                      :key="mode"
                      type="button"
                      role="radio"
                      class="ccOptionRow"
                      :class="{ ccOptionWarn: mode === 'bypassPermissions' }"
                      :aria-checked="mode === currentMode"
                      :disabled="switching"
                      @click="onModeCommand(mode)">
                      <component :is="modeIcon(mode)" class="ccOptionLeadIcon" :size="16" aria-hidden="true" />
                      <span class="ccOptionText">
                        <strong>{{ modeLabel(mode) }}</strong>
                        <span>{{ modeHint(mode) }}</span>
                      </span>
                      <icon-check v-if="mode === currentMode" class="ccOptionCheck" :size="15" aria-hidden="true" />
                    </button>
                    <p class="ccOptionFoot">与在终端里按 Shift+Tab 切换等效</p>
                  </div>
                </popoverPanel>
              </div>
            </div>
          </div>

          <!-- 右下角发送 / 停止按钮簇（与 Coda Harness harnessSendCluster 一致）：工作中回车即排队 -->
          <div class="harnessSendCluster">
            <actionButton
              v-if="working && hasSendableDraft"
              class="sendButton stopButton"
              variant="brand"
              iconOnly
              compactTouch
              aria-label="停止"
              title="停止（Esc）"
              @click="onStop">
              <icon-player-stop-filled :size="14" aria-hidden="true" />
            </actionButton>
            <actionButton
              class="sendButton"
              :variant="working && !hasSendableDraft ? 'brand' : 'ink'"
              iconOnly
              compactTouch
              :disabled="sending"
              :aria-label="sendLabel"
              :title="sendLabel"
              @click="onSendClusterClick">
              <icon-player-stop-filled v-if="working && !hasSendableDraft" :size="14" aria-hidden="true" />
              <icon-arrow-up v-else :size="16" aria-hidden="true" />
            </actionButton>
          </div>
        </div>

        <input ref="fileInputRef" type="file" multiple class="ccHiddenInput" @change="onPickFiles" />
      </div>
    </div>

    <!-- 拖入文件时盖住会话区：上方放进会话目录，下方（输入框所在处）附到消息 -->
    <div v-if="dropping" class="ccDrop" role="status">
      <div v-for="zone in dropping.zones" :key="zone" class="ccDropZone" :class="[zone, { over: zone === dropping.over }]">
        <component :is="zone === 'directory' ? IconFolder : IconPaperclip" :size="22" aria-hidden="true" />
        <span>{{ zone === "directory" ? "放进会话目录" : "附到消息" }}</span>
        <small dir="ltr">{{ zone === "directory" ? sessionDir : "发送时上传" }}</small>
      </div>
    </div>

    <connectDialog
      :flow="connector.flow.value"
      :busy="connector.busy.value"
      :hostLabel="hostLabel(connector.flow.value?.hostId)"
      :goalLabel="hostLabel(connector.viaGoalId.value)"
      :canForget="connector.flow.value?.kind === 'changed' && Boolean(remote.hosts.value.find(item => item.hostId === connector.flow.value?.hostId)?.fingerprint)"
      @close="connector.close()"
      @trust="connector.trust($event)"
      @answer="connector.answer($event)"
      @forget="connector.forgetFingerprint()" />
    <dirTreePicker
      v-if="draftHostId && hostConnected(draftHostId)"
      v-model="pickerOpen"
      :title="`选择远端目录（${hostLabel(draftHostId)}）`"
      :source="remoteDirSource(draftHostId)"
      :initialPath="draftCwd || undefined"
      @pick="draftCwd = $event" />
  </div>
</template>

<script setup lang="ts">
// 中栏 Claude Code 内核视图（设计 harnessTermViewDesign §6）：会话来自远端终端里原版 CC 的会话记录（结构层）与屏幕（实时层），
// 输入按真人输入经 `compose` 写进终端；工作中回车即走 CC 原生排队，停止发 `Escape`，对话框到终端作答。
// 输入浮岛与 agy 同一套结构与样式：新建与续接时选模型与思考强度作启动参数，会话中直接切换（只改本会话）。
import { computed, defineComponent, h, nextTick, onBeforeUnmount, onMounted, provide, reactive, ref, shallowReactive, useId, watch } from "vue";
import {
  IconAlertTriangle,
  IconArrowBarToRight,
  IconArrowDown,
  IconArrowLeft,
  IconArrowRight,
  IconArrowUp,
  IconCheck,
  IconChevronDown,
  IconCornerDownLeft,
  IconCpu,
  IconFolder,
  IconServer,
  IconHistory,
  IconListCheck,
  IconMessageQuestion,
  IconPaperclip,
  IconPhoto,
  IconPlayerPlay,
  IconPlayerStopFilled,
  IconPlus,
  IconShieldBolt,
  IconShieldCheck,
  IconShieldOff,
  IconShieldQuestion,
  IconSpace,
  IconTerminal2,
} from "@tabler/icons-vue";
import {
  harnessCcEfforts,
  type HarnessCcAdapter,
  type HarnessCcEffort,
  type HarnessCcHistory,
  type HarnessConvLive,
  type HarnessConvLiveDialogAction,
  type HarnessConvLiveTask,
} from "@coda/contracts/harnessRemote";
import { useHost, type HarnessQuoteItem } from "../host";
import backToLatest from "../backToLatest.vue";
import sessionStart from "../sessionStart.vue";
import antigravityLogo from "../acp/antigravityLogo.svg";
import connectDialog from "../remote/connectDialog.vue";
import { useConnectFlow } from "../remote/connectFlow";
import dirTreePicker from "../remote/files/dirTreePicker.vue";
import { remoteDirSource } from "../remote/files/dirSources";
import { requestFileReveal } from "../remote/files/fileReveal";
import { baseName, isUnder } from "../remote/files/filesFormat";
import { useFileTransfers } from "../remote/files/fileTransfers";
import transferList from "../remote/files/transferList.vue";
import { errorMessage, isTransferCancelled, uploadFiles } from "../remote/remoteApi";
import { useRemoteSession } from "../remote/remoteSession";
import { normalizePath, pathWithin } from "../remote/sync/syncFormat";
import { useSyncStore } from "../remote/sync/syncStore";
import { dirsOf } from "../remote/terminalTree";
import { blobUploadLimitBytes, useTerminalUploads } from "../remote/terminalUpload";
import { insertTextareaText, replaceTextareaText, useAutoGrowTextarea, useComposerExpand } from "../rows/composerExpand";
import { useBottomFollow } from "../rows/useBottomFollow";
import harnessProgress from "../rows/harnessProgress.vue";
import { classifySpinnerStatus, classifyToolStatus, inspectCurrentTurn, type HarnessProgressStatus } from "../rows/harnessProgress";
import messageRows from "../rows/messageRows.vue";
import quoteTray from "../rows/quoteTray.vue";
import { formatQuotedPrompt, maxAttachedQuotes, quoteDedupKey } from "../rows/quoteReply";
import { subagentSlotKey } from "../rows/subagentSlot";
import { toolOutputSlotKey } from "../rows/toolOutputSlot";
import { isSlashDraft, matchCcCommands } from "./ccCommands";
import { useChatDrop } from "./chatDrop";
import ccSubagent from "./ccSubagent.vue";
import { useReadingAnchor } from "./readingAnchor";
import ccTaskBar from "./ccTaskBar.vue";
import type { AcpMessagePart, AcpToolCall } from "@coda/contracts/harnessAcp";
import type { RowMessage } from "../rows/toolMeta";
import { buildCcMessages, isLiveTextCommitted, isLiveToolSettled, mergeLiveTasks, normalizeText, share, type CcConversationView, type CcTaskItem } from "./ccMessages";
import {
  modelChoices,
  modelEffortLevels,
  modelLabel,
  parseModelOption,
  rememberModelEfforts,
  rememberModels,
  sessionAdapter,
  type CcAttachment,
  type CcLaunchChoice,
  type CcDraft,
  type CcSendResult,
  type CcStore,
} from "./ccSession";
import claudeCodeLogo from "./claudeCodeLogo.svg";
import codexLogo from "../acp/codexLogo.svg";

const props = withDefaults(
  defineProps<{
    /** 本机工程目录（左栏归属）。 */
    directory: string;
    store: CcStore;
    /** 草稿态目标 CLI（已有会话按会话自身 `adapter` 决定）。 */
    adapter?: HarnessCcAdapter;
    /** 草稿态本机位置的按钮提示。 */
    localAgyAvailable?: boolean;
  }>(),
  { adapter: "claudeCode", localAgyAvailable: false },
);

const emit = defineEmits<{
  /** 打开右栏远程面并切到该终端。 */
  openTerminal: [hostId: string, terminalId: string];
  /** 打开右栏远程面（添加主机）。 */
  openRemote: [];
  /** 打开右栏的「远端文件」（看哪里由 `requestFileReveal` 决定）。 */
  showRemoteFiles: [];
  /** 从远程 Antigravity 草稿态切换到本机 Antigravity (ACP)。 */
  switchToLocalAgy: [];
  switchToLocalCodex: [];
  sessionCreated: [sessionId: string];
  /** 草稿态选中的远程主机变化，供顶栏账号额度控件同步。 */
  draftHostChange: [hostId: string];
}>();

const {
  toast,
  components: { spinnerIcon, glowField, dropdownMenu, dropdownItem, actionButton, popoverPanel, thinkingSlider, modelIcon },
} = useHost();
const remote = useRemoteSession();
const syncStore = useSyncStore();
const connector = useConnectFlow(remote);

const rootRef = ref<HTMLElement>();
const scrollRef = ref<HTMLElement>();
const messageListRef = ref<HTMLElement>();
const composerRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();
const fileInputRef = ref<HTMLInputElement>();
const text = ref("");
const composing = ref(false);
const dismissedSuggestion = ref("");
const attachments = ref<CcAttachment[]>([]);
const draftQuotes = ref<HarnessQuoteItem[]>([]);
const modelPopOpen = ref(false);
const modePopOpen = ref(false);
// 发送中按会话记（上传附件、等新会话启动最长约 90 秒）：切到别的会话照常可发
const sending = computed(() => props.store.sendingKeys.has(props.store.activeSessionId.value));
const pickerOpen = ref(false);
// 草稿的执行位置（主机与远端目录）。模型与思考强度的 computed 会在 setup 中被 watch 立即求值并读到它，必须先于这些声明
const draftHostId = ref("");
const draftCwd = ref("");
/** 一次中栏发送：`terminalId` 在发起时定下，`uploaded` 是已传到远端的附件（冲突后重发不再上传）。 */
interface CcOutgoing {
  text: string;
  rawText: string;
  quotes?: HarnessQuoteItem[];
  files: CcAttachment[];
  terminalId: string;
  uploaded?: string[];
}
const conflict = ref<CcOutgoing | null>(null);
const { following: stickToBottom, scrollToEnd, pinToBottom, onScroll } = useBottomFollow({
  scrollRef,
  contentRef: messageListRef,
  onReachTop: () => {
    if (conv.value?.hasMore && !conv.value.olderFailed) void loadOlder();
  },
});
const readingAnchor = useReadingAnchor({ scrollRef, contentRef: messageListRef, following: stickToBottom });

function onListScroll() {
  onScroll();
  readingAnchor.onScroll();
}

/** 载入更早的一页，插入前后阅读位置不动。 */
async function loadOlder() {
  let restore: (() => void) | undefined;
  await props.store.loadOlder(() => {
    restore = readingAnchor.holdForInsert();
  });
  await nextTick();
  restore?.();
}

const session = computed(() => props.store.activeSession.value);
const effectiveAdapter = computed<HarnessCcAdapter>(() => (session.value ? sessionAdapter(session.value) : props.adapter));
const isAgy = computed(() => effectiveAdapter.value === "agy");
const isCodex = computed(() => effectiveAdapter.value === "codex");
const brandName = computed(() => (isCodex.value ? "Codex" : isAgy.value ? "Antigravity" : "Claude Code"));
const brandLogo = computed(() => (isCodex.value ? codexLogo : isAgy.value ? antigravityLogo : claudeCodeLogo));
const historySectionLabel = computed(() => (isAgy.value ? "主机上的最近会话" : "目录中的最近会话"));
const historyEmptyText = computed(() => (isAgy.value ? "这台主机暂无历史会话" : "此目录暂无历史会话"));
const draftSlotKey = computed(() => props.store.activeSessionId.value || (effectiveAdapter.value === "claudeCode" ? "" : `draft:${effectiveAdapter.value}`));
const terminal = computed(() => props.store.activeTerminal.value);
const conv = computed(() => props.store.activeConversation.value);
const view = computed<CcConversationView>(previous => buildCcMessages(conv.value?.entries ?? [], previous));
const meta = computed(() => conv.value?.meta ?? {});
const working = computed(() => terminal.value?.agent.state === "working");
const checkingUsage = computed(() => props.store.isCheckingUsage(session.value?.hostId));
const awaiting = computed(() => terminal.value?.agent.state === "awaitingHuman" && props.store.startPhase.value !== "blocked");
const idle = computed(() => terminal.value?.agent.state === "idle" && !ended.value);
const ended = computed(() => Boolean(session.value) && (!terminal.value || terminal.value.status === "ended"));
/** 连接断开而非 CLI 退出：远端会话可能仍在运行，发消息或打开终端先接回它。 */
const detached = computed(() => Boolean(session.value && props.store.isDetached(session.value)));

// —— 实时层（§5.3）：屏幕上会话记录里还没有的进行中内容，合进消息列表末尾；会话记录到达后按规范化文本去掉 ——

const live = computed(() => (working.value ? conv.value?.live ?? null : null));
const liveBackground = computed<string[]>(previous => {
  const next = ended.value ? [] : conv.value?.live?.background ?? [];
  if (previous && previous.length === next.length && previous.every((item, index) => item === next[index])) return previous;
  return next;
});
const liveTasks = computed<HarnessConvLiveTask[]>(previous => {
  const next = ended.value ? [] : conv.value?.live?.tasks ?? [];
  if (
    previous &&
    previous.length === next.length &&
    previous.every(
      (item, index) =>
        item.kind === next[index]!.kind &&
        item.status === next[index]!.status &&
        item.title === next[index]!.title &&
        item.subagentType === next[index]!.subagentType &&
        item.activity === next[index]!.activity &&
        item.elapsed === next[index]!.elapsed,
    )
  ) {
    return previous;
  }
  return next;
});
// 将运行中工具与排队消息从 `live` 整体对象拆出并按值稳定引用，避免转圈耗时 60ms 跳动时触发 `rows` 与列表整页重算。
const liveTool = computed<HarnessConvLive["tool"] | null>(previous => {
  const next = live.value?.tool ?? null;
  if (!next) return null;
  if (previous && previous.title === next.title && previous.lines.length === next.lines.length && previous.lines.every((line, index) => line === next.lines[index])) {
    return previous;
  }
  return next;
});
const liveQueued = computed<string[]>(previous => {
  const next = live.value?.queued ?? [];
  if (previous && previous.length === next.length && previous.every((item, index) => item === next[index])) return previous;
  return next;
});
// 同步远端 Claude Code 空输入框里的幽灵自动补全建议，输入框为空或输入了前缀时淡色展示，按 Tab 填入。
const liveSuggestion = computed(() => (idle.value && !isAgy.value && !awaiting.value ? conv.value?.live?.suggestion?.trim() ?? "" : ""));
const activeSuggestion = computed(() => (liveSuggestion.value && liveSuggestion.value !== dismissedSuggestion.value ? liveSuggestion.value : ""));
const ghostDisplay = computed(() => {
  const suggestion = activeSuggestion.value;
  if (!suggestion || inputDisabled.value || composing.value || draftQuotes.value.length) return null;
  const draft = text.value;
  if (!draft) return { prefix: "", suffix: suggestion, full: suggestion };
  if (draft.includes("\n") || draft.length >= suggestion.length) return null;
  if (!suggestion.toLowerCase().startsWith(draft.toLowerCase())) return null;
  const suffix = suggestion.slice(draft.length);
  return { prefix: draft, suffix, full: `${draft}${suffix}` };
});
watch(liveSuggestion, next => {
  if (next !== dismissedSuggestion.value) dismissedSuggestion.value = "";
});

/** 当前回合（最后一条用户消息之后）会话记录里的正文，规范化后用于比对。 */
const turnTexts = computed(() => {
  const messages = view.value.messages;
  let start = messages.length;
  while (start > 0 && messages[start - 1]!.role !== "user") start -= 1;
  return messages.slice(start).flatMap(item => (item.parts ?? []).flatMap(part => (part.type === "text" ? [normalizeText(part.text)] : [])));
});

const liveText = computed(() => {
  const text = live.value?.text;
  if (!text) return "";
  return isLiveTextCommitted(text, turnTexts.value) ? "" : text;
});

function lastRunningTool(messages: RowMessage[]): AcpToolCall | undefined {
  const last = messages.at(-1);
  if (!last || last.role !== "assistant" || last.note) return undefined;
  return [...(last.parts ?? [])].reverse().find((part): part is Extract<AcpMessagePart, { type: "tool" }> => part.type === "tool" && part.tool.status === "in_progress")?.tool;
}

/** 消息列表 + 实时内容：运行中工具的输出尾部填进会话记录里那个还没结果的调用，正在生成的正文接在末尾。 */
const rows = computed<RowMessage[]>(() => {
  const messages = view.value.messages;
  const tool = liveTool.value;
  const streamText = liveText.value;
  if (!tool && !streamText) return messages;
  const extra: AcpMessagePart[] = [];
  let out = messages;
  const running = tool ? lastRunningTool(messages) : undefined;
  if (tool && running) {
    const last = messages.at(-1)!;
    const parts = (last.parts ?? []).map(part => (part.type === "tool" && part.tool === running ? { type: "tool" as const, tool: { ...running, output: tool.lines.join("\n") } } : part));
    out = [...messages.slice(0, -1), { ...last, parts }];
  } else if (tool && !isLiveToolSettled(tool, messages)) {
    extra.push({ type: "tool", tool: { toolCallId: "live:tool", name: tool.title || "运行中", title: tool.title, kind: "execute", status: "in_progress", args: {}, output: tool.lines.join("\n") } });
  }
  if (streamText) extra.push({ type: "text", text: streamText });
  if (!extra.length) return out;
  const last = out.at(-1);
  if (last && last.role === "assistant" && !last.note) return [...out.slice(0, -1), { ...last, parts: [...(last.parts ?? []), ...extra] }];
  return [...out, { id: "live", role: "assistant", text: "", parts: extra, createdAt: Date.now() }];
});

const pendingQueue = computed(() => (working.value ? (view.value.pending.length ? view.value.pending : liveQueued.value) : []));
const spinnerVerb = computed(() => (working.value ? live.value?.spinner?.verb ?? "" : ""));
const liveTps = computed(() => {
  if (props.store.startPhase.value || props.store.switchingModel.value) return null;
  if (!working.value && !awaiting.value) return null;
  return props.store.liveTps(session.value?.sessionId);
});
const turnProgress = computed(() => {
  if (!working.value) return { toolCount: 0, runningTool: undefined, lastPart: undefined, turnStartedAt: undefined };
  return inspectCurrentTurn(rows.value);
});

const dialogLabels: Record<string, string> = {
  trust: "信任目录",
  signIn: "登录",
  onboarding: "初次引导",
  resume: "续接选择",
  permission: "权限确认",
  unknownDialog: "终端里的对话框",
};
const dialogLabel = computed(() => dialogLabels[terminal.value?.agent.dialog ?? "unknownDialog"] ?? "终端里的对话框");

// —— 对话框卡片（TV5）：选项与指纹来自实时层；信任目录、登录、引导类只在终端作答 ——

const terminalOnlyDialogs = new Set(["trust", "signIn", "onboarding"]);
const answering = ref(false);

const dialogCard = computed(() => {
  if (!awaiting.value || checkingUsage.value) return null;
  const dialog = conv.value?.live?.dialog;
  // 自己在直接切换模型时，选择器是后端开的、马上会关，不弹卡片
  if (dialog?.picker === "model" && props.store.switchingModel.value) return null;
  const hasInteractive = Boolean(dialog?.options.length || dialog?.actions?.length || dialog?.screen?.length);
  return dialog && !terminalOnlyDialogs.has(dialog.kind) && hasInteractive ? dialog : null;
});
// 上翻时「回到最新消息」按钮的提示：下方有没有等主人处理的授权或提问。
const pendingBelow = computed(() => {
  if (!awaiting.value || props.store.switchingModel.value || checkingUsage.value) return undefined;
  return (dialogCard.value?.kind ?? terminal.value?.agent.dialog) === "permission" ? "permission" : "question";
});
const isShortcutDialog = computed(() => Boolean(dialogCard.value?.actions?.length && !dialogCard.value?.options.length));

// 终端里打开过的模型选择器：记下这台主机的模型列表与当前高亮模型支持的思考强度档位
watch(dialogCard, dialog => {
  const hostId = session.value?.hostId;
  if (dialog?.picker !== "model" || !hostId) return;
  rememberModels(hostId, dialog.options, effectiveAdapter.value);
  if (dialog.effortLevels !== undefined && dialog.selected !== undefined) {
    const highlighted = parseModelOption(dialog.options[dialog.selected] ?? "").value;
    rememberModelEfforts(hostId, highlighted, dialog.effortLevels, effectiveAdapter.value);
  }
});

/** 拆解 `agy` 快捷键权限横幅首行（如 `self needs approval for Bash`），让标题栏与命令正文分工清晰。 */
const parsedApproval = computed(() => {
  const dialog = dialogCard.value;
  if (!dialog || !isShortcutDialog.value || !dialog.title) return null;
  const lines = dialog.title.split("\n");
  const firstIdx = lines.findIndex(line => line.trim().length > 0);
  if (firstIdx < 0) return null;
  const head = lines[firstIdx]!.trim();
  const match = /^(.+?)\s+needs?\s+approval(?:\s+for\s+(.+))?$/i.exec(head);
  if (!match) return null;
  const subject = match[1]?.trim() ?? "";
  const tool = match[2]?.trim() ?? "";
  const body = lines.slice(firstIdx + 1).join("\n").trim();
  return { subject, tool, body };
});

const dialogCardLabel = computed(() => {
  const dialog = dialogCard.value;
  if (!dialog) return "";
  if (dialog.picker === "model") return "切换模型";
  if (parsedApproval.value) {
    const { subject, tool } = parsedApproval.value;
    if (subject && tool) return `权限确认 · ${subject} 请求 ${tool}`;
    if (subject) return `权限确认 · ${subject}`;
  }
  if (dialog.screen?.length) return "终端面板";
  if (dialog.kind === "permission") return "权限确认";
  if (/^Ask\b/.test(dialog.title)) return `${brandName.value} 的提问`;
  return dialogLabels[dialog.kind] ?? "需要你选择";
});

const dialogBodyText = computed(() => {
  const dialog = dialogCard.value;
  if (!dialog) return "";
  if (dialog.screen?.length) return dialog.screen.join("\n");
  if (parsedApproval.value?.body) return parsedApproval.value.body;
  return dialog.title;
});

const dialogFootHint = computed(() => {
  const dialog = dialogCard.value;
  if (!dialog) return "";
  if (isShortcutDialog.value) return "与在终端里按对应快捷键等效；拒绝或查看更多可点「在终端管理」";
  if (dialog.picker === "model") return isAgy.value ? "在远端 agy 终端中按回车切换模型" : "只改本会话，不改新会话的默认模型";
  if (dialog.keypad) return "按键与文字直接写到终端，画面同步刷新";
  return "与在终端里按对应数字等效；画面变了会提示重选";
});

const dialogCardIcon = computed(() => {
  const dialog = dialogCard.value;
  if (dialog?.picker === "model") return IconCpu;
  return dialog?.kind === "permission" ? IconShieldCheck : IconMessageQuestion;
});

function isPrimaryShortcut(action: HarnessConvLiveDialogAction, index: number): boolean {
  const actions = dialogCard.value?.actions ?? [];
  const approveIdx = actions.findIndex(item => /^(?:approv|allow)/i.test(item.label.trim()));
  return approveIdx >= 0 ? index === approveIdx : index === 0;
}

function shortcutActionLabel(action: HarnessConvLiveDialogAction): string {
  const lower = action.label.trim().toLowerCase();
  if (lower === "approve all") return "全部批准";
  if (lower.startsWith("approv") || lower.startsWith("allow")) return "批准";
  if (lower.startsWith("manag") || lower.startsWith("man…")) return "在终端管理";
  if (lower.startsWith("deny") || lower.startsWith("reject")) return "拒绝";
  if (lower.startsWith("cancel")) return "取消";
  return action.label;
}

async function chooseShortcut(action: HarnessConvLiveDialogAction) {
  const dialog = dialogCard.value;
  if (!dialog || answering.value) return;
  const opensTerminal = /^man(?:ag|…)/i.test(action.label.trim());
  answering.value = true;
  try {
    const result = await props.store.answer(action.key, dialog.fingerprint);
    if (!result.ok) {
      dialogFailed(result);
      return;
    }
    if (opensTerminal) openTerminal();
  } finally {
    answering.value = false;
  }
}

/** 选项文字：模型选择器一行是「名称  说明」（两个以上空格分隔，当前模型带 `✔` 或 `(current)`），其余整行就是选项。 */
function optionParts(option: string): { label: string; desc: string; current: boolean } {
  const parsed = parseModelOption(option);
  return { label: parsed.value, desc: parsed.description, current: parsed.current };
}

async function chooseOption(index: number) {
  const dialog = dialogCard.value;
  if (!dialog || answering.value) return;
  const label = optionParts(dialog.options[index] ?? "").label;
  // 第 10 项之后没有数字键；需要打字的选项选中后在下方输入框里写
  if (dialog.picker !== "model" && optionNumber(index) > 9) {
    toast.info("这一项没有数字键，请在终端里选择");
    openTerminal();
    return;
  }
  const typed = /^(?:\[.\]\s*)?(type something|chat about this)/i.test(label);
  answering.value = true;
  try {
    const result = dialog.picker === "model" ? await props.store.pickModel(index, dialog.fingerprint) : await props.store.answer(String(optionNumber(index)), dialog.fingerprint);
    if (!result.ok) dialogFailed(result);
    else if (typed) void nextTick(() => document.querySelector<HTMLInputElement>(".ccPanelInput")?.focus());
  } finally {
    answering.value = false;
  }
}

// —— 终端面板：没有编号的列表、多选与多页提问用按键操作，画面随实时层刷新 ——

const optionNumber = (index: number) => dialogCard.value?.numbers?.[index] ?? index + 1;
const panelText = ref("");
const panelKeys = [
  { key: "Up", label: "上", icon: IconArrowUp },
  { key: "Down", label: "下", icon: IconArrowDown },
  { key: "Left", label: "左", icon: IconArrowLeft },
  { key: "Right", label: "右", icon: IconArrowRight },
  { key: "Tab", label: "Tab", icon: IconArrowBarToRight },
  { key: "Space", label: "空格", icon: IconSpace },
  { key: "Enter", label: "回车", icon: IconCornerDownLeft },
];
const panelHints = computed(() => (dialogCard.value?.hints ?? []).filter(item => !["Enter", "Tab", "Space", "Escape"].includes(item.key)));

async function panelAction(run: (fingerprint: string) => ReturnType<typeof props.store.answer>) {
  const dialog = dialogCard.value;
  if (!dialog || answering.value) return false;
  answering.value = true;
  try {
    const result = await run(dialog.fingerprint);
    if (!result.ok) dialogFailed(result);
    return result.ok;
  } finally {
    answering.value = false;
  }
}

function pressPanelKey(key: string) {
  return panelAction(fingerprint => props.store.answer(key, fingerprint));
}

const panelKeyNames: Record<string, string> = {
  ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right", Enter: "Enter", Backspace: "Backspace", Escape: "Escape", " ": "Space",
};

/** 输入框空着时方向键、回车等直接按到终端；写了文字则回车把文字写过去。 */
function onPanelKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (panelText.value) {
    if (event.key !== "Enter") return;
    event.preventDefault();
    const value = panelText.value;
    void panelAction(fingerprint => props.store.typeInto(value, fingerprint)).then(ok => {
      if (ok && panelText.value === value) panelText.value = "";
    });
    return;
  }
  const key = panelKeyNames[event.key];
  if (!key || event.ctrlKey || event.metaKey || event.altKey) return;
  event.preventDefault();
  event.stopPropagation();
  void pressPanelKey(key);
}

const canRecall = computed(() => !isAgy.value && !isCodex.value);

async function recallQueue() {
  const texts = [...pendingQueue.value];
  if (!texts.length || answering.value) return;
  answering.value = true;
  try {
    const result = await props.store.recallQueued();
    if (!result.ok) {
      toast.warning(result.message);
      return;
    }
    text.value = [...texts, text.value].filter(Boolean).join("\n");
    expandComposer(true);
    void nextTick(autoGrow);
  } finally {
    answering.value = false;
  }
}

async function moveToBackground() {
  if (answering.value) return;
  answering.value = true;
  try {
    const result = await props.store.toBackground();
    if (!result.ok) toast.warning(result.message);
  } finally {
    answering.value = false;
  }
}

async function cancelDialog() {
  const dialog = dialogCard.value;
  if (!dialog || answering.value) return;
  answering.value = true;
  try {
    const result = await props.store.answer("Escape", dialog.fingerprint);
    if (!result.ok) dialogFailed(result);
  } finally {
    answering.value = false;
  }
}

function dialogFailed(result: Extract<CcSendResult, { ok: false }>) {
  if (result.code === "DIALOG_CHANGED") toast.warning("终端里的对话框已经变了，请按最新的选项再选一次");
  else toast.error(result.message);
}

// —— 状态条切换（TV5） ——

const switching = ref(false);
const currentMode = computed(() => conv.value?.live?.mode ?? meta.value.permissionMode ?? "");
const modeChoices = computed(() => {
  const base = ["default", "acceptEdits", "plan", "auto"];
  return currentMode.value && !base.includes(currentMode.value) ? [...base, currentMode.value] : base;
});

async function onModeCommand(mode: string) {
  modePopOpen.value = false;
  if (mode === currentMode.value || switching.value) return;
  switching.value = true;
  try {
    const result = await props.store.setMode(mode);
    if (!result.ok) toast.error(result.code === "MODE_UNAVAILABLE" ? `终端里没有「${modeLabel(mode)}」这个模式（可能未启用）` : result.message);
  } finally {
    switching.value = false;
  }
}

// —— 模型与思考强度：新建与续接时是启动参数（`--model` / `--effort`），会话中直接切换（§6.6） ——

/** 新建或续接时用的启动参数：新建按本工程上次的选择，续接按该会话上次的选择。 */
const launchKey = (directory: string, adapter: HarnessCcAdapter) =>
  `coda.harness.${adapter === "claudeCode" ? "cc" : adapter}.launch:${directory}`;
const launch = reactive<CcLaunchChoice>({});

function restoreLaunch() {
  const current = session.value;
  let saved: CcLaunchChoice = {};
  if (current) saved = { model: current.model, effort: harnessCcEfforts.find(e => e === current.effort) };
  else {
    try {
      saved = JSON.parse(localStorage.getItem(launchKey(props.directory, effectiveAdapter.value)) ?? "{}") as CcLaunchChoice;
    } catch {
      saved = {};
    }
  }
  launch.model = typeof saved.model === "string" && saved.model ? saved.model : undefined;
  launch.effort = harnessCcEfforts.find(e => e === saved.effort);
}

watch(() => [props.directory, props.store.activeSessionId.value, effectiveAdapter.value] as const, restoreLaunch, { immediate: true });

function rememberLaunch() {
  if (!session.value) localStorage.setItem(launchKey(props.directory, effectiveAdapter.value), JSON.stringify({ model: launch.model, effort: launch.effort }));
}

/** 会话中（终端开着）：模型与强度直接切换；否则是启动参数。 */
const liveSession = computed(() => Boolean(session.value) && !ended.value);
const models = computed(() => {
  const list = modelChoices(session.value?.hostId ?? draftHostId.value, effectiveAdapter.value);
  if (!isAgy.value) return list;
  if (liveSession.value) return list.filter(choice => !isDefaultModel(choice.value));
  return list.some(choice => isDefaultModel(choice.value))
    ? list
    : [{ value: "Default", label: "默认", description: "按 Antigravity 自己的默认模型" }, ...list];
});
const isDefaultModel = (value: string | undefined) => !value || /^(default|默认)\b/i.test(value);
const modelKey = (value: string) => {
  const cleaned = value.toLowerCase().replace(/-\d{8}$/, "").replace(/-(?:low|medium|high|xhigh|max)$/, "");
  if (cleaned.includes("orchestrator")) return "orchestrator";
  return (isAgy.value ? cleaned : cleaned.replace(/^claude-/, "")).replace(/[^a-z0-9]/g, "");
};
function modelIconName(value: string) {
  if (!isAgy.value) return "claude";
  return /\b(?:claude|opus|sonnet|haiku)\b/i.test(value) ? "claude" : "gemini";
}

/** 列表里与 `target`（别名、模型全名或选择器名称）对应的一项：名称一致优先，其次按开头。 */
function findModel(target: string | undefined) {
  if (isDefaultModel(target)) return models.value.find(choice => isDefaultModel(choice.value));
  const want = modelKey(target!);
  return models.value.find(choice => modelKey(choice.value) === want) ?? models.value.find(choice => modelKey(choice.value).startsWith(want) || want.startsWith(modelKey(choice.value)));
}

const liveModelRaw = computed(() => conv.value?.live?.model || meta.value.model);
const currentModel = computed(() => (liveSession.value ? findModel(liveModelRaw.value) : findModel(launch.model))?.value ?? "");
const modelName = computed(() => {
  if (liveSession.value) return modelLabel(liveModelRaw.value, effectiveAdapter.value) || modelLabel(session.value?.model, effectiveAdapter.value) || "模型";
  const choice = findModel(launch.model);
  if (!launch.model || (choice && isDefaultModel(choice.value))) return "默认模型";
  return choice?.label ?? modelLabel(launch.model, effectiveAdapter.value);
});
const modelSwitchable = computed(() =>
  liveSession.value ? idle.value && !switching.value && !props.store.switchingModel.value && !inputDisabled.value : !inputDisabled.value,
);
const modelTitle = computed(() => {
  if (!liveSession.value) return session.value ? "续接时用的模型" : "新会话用的模型";
  if (!idle.value) return `${brandName.value} 空闲时才能切换模型`;
  return isAgy.value ? "切换模型（经 /model）" : "切换模型（只改本会话）";
});
const modelFoot = computed(() => {
  if (liveSession.value) return isAgy.value ? "在远端 agy 终端里经 /model 切换模型与思考强度" : "直接切换，只改本会话，不改新会话的默认模型";
  return session.value
    ? `续接时以所选模型启动；默认即 ${brandName.value} 自己的默认模型`
    : `新会话以所选模型启动；默认即 ${brandName.value} 自己的默认模型`;
});

async function pickModelChoice(value: string) {
  modelPopOpen.value = false;
  if (!liveSession.value) {
    launch.model = isDefaultModel(value) ? undefined : value;
    const supported = modelEffortLevels(session.value?.hostId ?? draftHostId.value, launch.model, effectiveAdapter.value);
    if (launch.effort && !supported.includes(launch.effort)) launch.effort = undefined;
    rememberLaunch();
    return;
  }
  if (value === currentModel.value) return;
  await switchTo({ model: value });
}

const effortModelRef = computed(() => (liveSession.value ? liveModelRaw.value || session.value?.model : launch.model));
const baseEffortLevels = computed<HarnessCcEffort[]>(() =>
  modelEffortLevels(session.value?.hostId ?? draftHostId.value, effortModelRef.value, effectiveAdapter.value),
);
/** 会话中的强度未知（新会话第一条回复之前且页脚未给出）时，滑块先停在「默认」；不支持思考的模型不沿用旧值。 */
const liveEffort = computed(() => {
  const fromFooter = conv.value?.live?.effort?.toLowerCase();
  if (conv.value?.live?.model && !fromFooter && !baseEffortLevels.value.length) return undefined;
  const raw = fromFooter ?? meta.value.effort?.toLowerCase();
  return harnessCcEfforts.find(e => e === raw);
});
const effortLevels = computed<HarnessCcEffort[]>(() => {
  const base = baseEffortLevels.value;
  const current = liveSession.value ? liveEffort.value : undefined;
  if (current && !base.includes(current)) {
    return harnessCcEfforts.filter(level => base.includes(level) || level === current);
  }
  return base;
});
const effortValue = computed(() => {
  if (liveSession.value) return liveEffort.value ?? "";
  return launch.effort && effortLevels.value.includes(launch.effort) ? launch.effort : "";
});
const effortAllowDefault = computed(() => !liveSession.value || !liveEffort.value);
const effortSwitchable = computed(() => modelSwitchable.value);

watch(
  () => [liveSession.value, effortLevels.value] as const,
  ([isLive, supported]) => {
    if (!isLive && launch.effort && !supported.includes(launch.effort)) {
      launch.effort = undefined;
      rememberLaunch();
    }
  },
);

async function onCommitEffort(value: string) {
  const effort = effortLevels.value.find(e => e === value);
  if (!liveSession.value) {
    launch.effort = effort;
    rememberLaunch();
    return;
  }
  if (!effort || effort === liveEffort.value) return;
  await switchTo({ effort });
}

async function switchTo(target: { model?: string; effort?: HarnessCcEffort }) {
  stickToBottom.value = true;
  const result = await props.store.switchModel(target);
  if (result.ok) return;
  switch (result.code) {
    case "AGENT_BUSY": toast.warning(`${brandName.value} 正在工作，回合结束后再切换`); break;
    case "EFFORT_UNAVAILABLE": toast.warning(result.message || "所选模型不支持这个思考强度"); break;
    case "PROMPT_NOT_EMPTY": toast.warning("终端输入框里有未发送的文字，先清空或发出后再切换"); break;
    default: toast.error(result.message);
  }
}

// —— 权限模式 ——

function modeHint(mode: string) {
  if (mode === "default") return "编辑文件与执行命令前都先问你";
  if (mode === "acceptEdits") return "文件编辑自动接受，命令仍会询问";
  if (mode === "plan") return "只读分析并给出计划，不改文件";
  if (mode === "auto") return `由 ${brandName.value} 判断，安全的操作自动放行`;
  if (mode === "bypassPermissions") return "不再询问，所有操作直接放行";
  return "";
}

function modeIcon(mode: string) {
  if (mode === "bypassPermissions") return IconShieldOff;
  if (mode === "plan") return IconListCheck;
  if (mode === "auto") return IconShieldBolt;
  if (mode === "acceptEdits") return IconShieldCheck;
  return IconShieldQuestion;
}

// —— 子代理（TV5）：工具行展开时显示子代理自己的会话记录 ——

const subagentView = defineComponent({
  props: { agentId: { type: String, required: true }, running: Boolean, hidePrompt: Boolean },
  setup(slotProps) {
    return () => h(ccSubagent, { ...slotProps, store: props.store, directory: session.value?.cwd });
  },
});

const tasks = computed(() => mergeLiveTasks(view.value.tasks, liveTasks.value, ended.value));
// 按工具调用取任务：只更新有变化的键，屏幕上的用时逐秒跳动时不牵动其他消息。
const taskByTool = shallowReactive(new Map<string, CcTaskItem>());
watch(tasks, list => {
  const stale = new Set(taskByTool.keys());
  for (const item of list) {
    if (!item.toolUseId) continue;
    stale.delete(item.toolUseId);
    taskByTool.set(item.toolUseId, share(taskByTool.get(item.toolUseId), item));
  }
  for (const id of stale) taskByTool.delete(id);
}, { immediate: true });

/** 任务详情右上角的一行：类型、模型与强度、工作区、步数、用量；子代理的记录读到后补上实际模型。 */
function taskMeta(item: CcTaskItem): string[] {
  const own = item.agentId ? props.store.subagentOf(item.agentId) : undefined;
  const model = own?.meta?.model || item.model;
  const steps = item.usage?.toolUses ?? own?.entries.filter(entry => entry.kind === "toolUse").length;
  const tokens = item.usage?.tokens ?? own?.meta?.contextTokens;
  return [
    item.subagentType,
    model && [modelLabel(model, effectiveAdapter.value) || model, own?.meta?.effort].filter(Boolean).join(" "),
    item.workspace,
    steps ? `${steps} 步` : "",
    tokens ? `${tokens >= 1000 ? `${(tokens / 1000).toFixed(tokens >= 100_000 ? 0 : 1)}k` : tokens} tokens` : "",
    item.kind === "background" ? item.outputFile : "",
  ].filter((part): part is string => Boolean(part));
}

// 会话记录里长输出只带开头：展开工具后按条目位置取回全文
const truncatedResults = computed(() => {
  const found = new Map<string, { offset: number; index: number }>();
  for (const entry of conv.value?.entries ?? []) {
    if (entry.kind === "toolResult" && entry.truncated) found.set(entry.toolUseId, { offset: entry.offset, index: Number(entry.id.split(":").at(-1)) || 0 });
  }
  return found;
});

async function loadFullText(at?: { offset: number; index: number }): Promise<string> {
  if (!at) return "";
  try {
    const entry = await props.store.loadConversationItem(at.offset, at.index);
    if (entry?.kind === "toolResult") return entry.text;
    return entry?.kind === "taskNotification" ? entry.result ?? "" : "";
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "读取完整输出失败");
    return "";
  }
}

provide(toolOutputSlotKey, {
  truncated: id => !ended.value && truncatedResults.value.has(id),
  load: id => loadFullText(truncatedResults.value.get(id)),
});

provide(subagentSlotKey, {
  agentOf: toolCallId => props.store.agentIds.value.get(toolCallId) ?? taskByTool.get(toolCallId)?.agentId,
  taskOf: toolCallId => taskByTool.get(toolCallId),
  metaOf: toolCallId => {
    const item = taskByTool.get(toolCallId);
    return item ? taskMeta(item) : [];
  },
  get loadResult() {
    return ended.value ? undefined : (toolCallId: string) => loadFullText(taskByTool.get(toolCallId)?.fullEntry);
  },
  view: subagentView,
});

const progressStatus = computed<HarnessProgressStatus | null>(() => {
  switch (props.store.startPhase.value) {
    case "connecting": return { kind: "running", text: "正在连接主机…" };
    case "opening": return { kind: "running", text: `正在启动 ${brandName.value}…` };
    case "waiting": return { kind: "thinking", text: `等待 ${brandName.value} 就绪…` };
    case "blocked": return { kind: "asking", text: `等待在终端作答（${dialogLabel.value}）…` };
    case "sending": return { kind: "writing", text: "正在发出消息…" };
  }
  if (props.store.switchingModel.value) return { kind: "thinking", text: "正在切换模型…" };
  const card = dialogCard.value;
  if (card) {
    if (card.picker === "model") return { kind: "asking", text: "等你选模型…" };
    if (card.kind === "permission") return { kind: "asking", text: "等你授权…" };
    return { kind: "asking", text: "等你回答…" };
  }
  if (awaiting.value && !checkingUsage.value) {
    return { kind: "asking", text: `需要在终端作答（${dialogLabel.value}）…` };
  }
  if (!working.value) return null;
  const { runningTool, lastPart } = turnProgress.value;
  if (runningTool) return classifyToolStatus(runningTool);
  if (liveText.value) return { kind: "writing", text: "正在回复…" };
  if (lastPart?.type === "thinking" && !lastPart.endedAt) return { kind: "thinking", text: "正在思考…" };
  if (spinnerVerb.value) return classifySpinnerStatus(spinnerVerb.value);
  if (lastPart?.type === "text" && lastPart.text) return { kind: "writing", text: "正在回复…" };
  return { kind: "thinking", text: "正在思考…" };
});

const inputDisabled = computed(() => Boolean(session.value) && Boolean(props.store.startPhase.value));
const hasQuoteReply = computed(() => draftQuotes.value.some(item => Boolean(item.reply?.trim())));
const hasSendableDraft = computed(() => Boolean(text.value.trim() || attachments.value.length || hasQuoteReply.value));
const hasDraftContent = computed(() => Boolean(hasSendableDraft.value || draftQuotes.value.length));
/** 能发出：新建要选好执行位置，续接要主机连着。 */
const sendReady = computed(() => {
  const current = session.value;
  if (!current) return draftReady.value;
  return ended.value ? hostConnected(current.hostId) : true;
});
const deliveryUnknown = ref(false);
const canSend = computed(() => !conflict.value && !deliveryUnknown.value && !sending.value && !inputDisabled.value && hasSendableDraft.value && sendReady.value);
const offlinePlaceholder = computed(() => (detached.value ? "连接已断开，连接主机后可接回" : "终端已结束，连接主机后可续接"));
const placeholder = computed(() => {
  if (draftQuotes.value.length) {
    if (session.value && ended.value && !hostConnected(session.value.hostId)) return offlinePlaceholder.value;
    if (hasQuoteReply.value) return working.value ? "可选：补充整体说明，回车排队发送…" : "可选：补充整体说明…";
    if (working.value) return "针对引用内容输入回复，或在上方逐条填写，回车排队发送…";
    return "针对引用内容输入回复，或在上方逐条填写…";
  }
  if (!session.value) {
    if (!draftHostId.value) return "先添加远程主机";
    if (!hostConnected(draftHostId.value)) return "连接主机后即可发送";
    if (!draftCwd.value.startsWith("/")) return "先选择远程目录";
    return `向 ${brandName.value} 发送指令…`;
  }
  if (ended.value && !hostConnected(session.value.hostId)) return offlinePlaceholder.value;
  if (ended.value) return detached.value ? "发消息即接回这个会话…" : "发消息即续接这个会话…";
  if (working.value) return isCodex.value ? "发送给远端 Codex…" : isAgy.value ? "回车排队发送…" : "回车排队，CC 本回合结束后送达…";
  return `发给 ${brandName.value}（/ 开头为斜杠命令）`;
});
const sendLabel = computed(() => {
  if (working.value && !hasSendableDraft.value) return "停止（Esc）";
  if (working.value) return "排队发送";
  if (!session.value || !ended.value) return "发送";
  return detached.value ? "接回并发送" : "续接并发送";
});

// —— 草稿：执行位置 ——

const locationKey = (directory: string) => `coda.harness.cc.location:${directory}`;

function hostConnected(hostId: string) {
  return remote.hostStates.value[hostId]?.status === "connected";
}

function hostLabel(hostId: string | undefined) {
  return remote.hosts.value.find(item => item.hostId === hostId)?.alias ?? "";
}

function findOuterBinding(hostId?: string) {
  return syncStore.list.value
    .filter(item => (!hostId || item.binding.hostId === hostId) && pathWithin(props.directory, item.binding.localDirectory))
    .sort((a, b) => normalizePath(b.binding.localDirectory).length - normalizePath(a.binding.localDirectory).length)[0]?.binding;
}

/** 当前工程在该主机上的同步绑定远端路径，没有就用主机的默认远端目录。 */
function defaultCwd(hostId: string): string {
  const binding = findOuterBinding(hostId);
  if (binding) {
    const dirNorm = normalizePath(props.directory);
    const localNorm = normalizePath(binding.localDirectory);
    const rest = dirNorm.slice(localNorm.length).replace(/^\/+/, "");
    return rest ? `${binding.remotePath.replace(/\/+$/, "")}/${rest}` : binding.remotePath;
  }
  return remote.hosts.value.find(item => item.hostId === hostId)?.defaultRemoteDir ?? "";
}

function restoreLocation() {
  let saved: { hostId?: string; cwd?: string } = {};
  try {
    saved = JSON.parse(localStorage.getItem(locationKey(props.directory)) ?? "{}");
  } catch {
    saved = {};
  }
  const hosts = remote.hosts.value;
  const bound = findOuterBinding()?.hostId ?? syncStore.forProject(props.directory)[0]?.binding.hostId;
  const hostId = [saved.hostId, bound, remote.selectedHostId.value, hosts[0]?.hostId].find(id => id && hosts.some(item => item.hostId === id)) ?? "";
  draftHostId.value = hostId;
  draftCwd.value = saved.hostId === hostId && saved.cwd ? saved.cwd : defaultCwd(hostId);
}

watch(() => [props.directory, remote.hosts.value.length] as const, restoreLocation, { immediate: true });
watch(
  draftHostId,
  (hostId, previous) => {
    if (previous && hostId !== previous) draftCwd.value = defaultCwd(hostId);
    emit("draftHostChange", hostId);
  },
  { immediate: true },
);

const draftReady = computed(() => hostConnected(draftHostId.value) && draftCwd.value.startsWith("/"));
const draftHint = computed(() =>
  draftCwd.value && !draftCwd.value.startsWith("/") ? "路径须以 / 开头" : "",
);

// —— 接入已有终端与续接远端历史（TV5） ——

const busyResume = ref(false);
const historyShown = 8;
const historyState = reactive<{ key: string; loading: boolean; error: string; items: HarnessCcHistory["items"] }>({ key: "", loading: false, error: "", items: [] });
const attachable = computed(() => (draftHostId.value ? props.store.attachableTerminals(draftHostId.value, effectiveAdapter.value) : []));
const openSessionMap = computed(() => {
  const map = new Map<string, string>();
  for (const item of props.store.sessions.value) {
    if (!props.store.isOpen(item)) continue;
    map.set(item.sessionId, item.sessionId);
    if (item.lastSessionId) map.set(item.lastSessionId, item.sessionId);
  }
  return map;
});

async function loadHistory() {
  const hostId = draftHostId.value;
  const cwd = draftCwd.value;
  const adapter = effectiveAdapter.value;
  if (!hostConnected(hostId)) return;
  if (adapter !== "agy" && !cwd.startsWith("/")) return;
  const key = `${adapter}:${hostId}:${adapter === "agy" ? "" : cwd}`;
  if (historyState.key !== key) historyState.items = [];
  Object.assign(historyState, { key, loading: true, error: "" });
  try {
    const result = await props.store.history(hostId, cwd || "/", adapter);
    if (historyState.key === key) historyState.items = result.items;
  } catch (error) {
    if (historyState.key === key) historyState.error = error instanceof Error ? error.message : "读取历史会话失败";
  } finally {
    if (historyState.key === key) historyState.loading = false;
  }
}

let historyTimer: ReturnType<typeof setTimeout> | undefined;
watch(
  () => [session.value ? "" : draftHostId.value, draftCwd.value, hostConnected(draftHostId.value), effectiveAdapter.value] as const,
  ([hostId, cwd, connected, adapter]) => {
    if (historyTimer) clearTimeout(historyTimer);
    if (!hostId || !connected || (adapter !== "agy" && !cwd.startsWith("/"))) return;
    historyTimer = setTimeout(() => void loadHistory(), 400);
  },
  { immediate: true },
);

function rememberLocation() {
  localStorage.setItem(locationKey(props.directory), JSON.stringify({ hostId: draftHostId.value, cwd: draftCwd.value }));
}

async function attachExisting(terminalId: string) {
  busyResume.value = true;
  try {
    const sessionId = await props.store.attachTerminal(terminalId, props.directory);
    if (sessionId) emit("sessionCreated", sessionId);
  } finally {
    busyResume.value = false;
  }
}

async function resumeHistory(item: HarnessCcHistory["items"][number]) {
  const openId = openSessionMap.value.get(item.sessionId);
  if (openId) {
    props.store.select(openId);
    emit("sessionCreated", openId);
    return;
  }
  // agy 历史按主机列出、可来自其他目录：优先回到会话原目录续接，避免工具改动落到当前目录。
  const targetCwd = item.cwd?.startsWith("/") ? item.cwd : draftCwd.value.startsWith("/") ? draftCwd.value : "";
  if (!targetCwd) {
    toast.warning("请先填写或浏览选择远端目录再续接");
    return;
  }
  if (!draftCwd.value.startsWith("/")) draftCwd.value = targetCwd;
  busyResume.value = true;
  try {
    rememberLocation();
    stickToBottom.value = true;
    const created = await props.store.create({
      hostId: draftHostId.value,
      cwd: targetCwd,
      adapter: effectiveAdapter.value,
      project: props.directory,
      text: "",
      resume: item.sessionId,
      title: item.title || undefined,
      launch: { ...launch },
    });
    if (created) emit("sessionCreated", created);
  } finally {
    busyResume.value = false;
  }
}

function historyMeta(item: HarnessCcHistory["items"][number]) {
  const time = formatTime(item.modifiedAt);
  if (isAgy.value && item.cwd) {
    const folder = item.cwd.split("/").filter(Boolean).at(-1);
    if (folder) return `${folder} · ${time}`;
  }
  return time;
}

function formatTime(ms: number) {
  return new Date(ms).toLocaleString([], { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });
}

// —— 发送 ——

const maxAttachments = 20;
// 与后端单终端上传配额一致：超过后，后传的文件会把同一条消息里先传的淘汰掉
const attachmentTotalLimitBytes = 1024 * 1024 * 1024;

// 逐个上传：选择或粘贴的文件经内存传，拖入的按本机路径流式传；返回顺序与附件一致
async function uploadAll(terminalId: string, files: CcAttachment[]): Promise<string[]> {
  const uploaded: string[] = [];
  let total = 0;
  for (const [index, file] of files.entries()) {
    const source = file instanceof File
      ? { blobs: [{ name: file.name || `image-${Date.now()}-${index + 1}.png`, data: await readBase64(file) }] }
      : { paths: [file.path] };
    const result = await uploadFiles(terminalId, { ...source, paste: false });
    for (const item of result.files) {
      total += item.size;
      uploaded.push(item.remotePath);
    }
    if (total > attachmentTotalLimitBytes) throw new Error("附件合计超过 1 GiB");
  }
  return uploaded;
}

function isImageAttachment(file: CcAttachment) {
  return !file.name || /\.(png|jpe?g|gif|webp)$/i.test(file.name);
}

function readBase64(file: File) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(reader.error ?? new Error("读取文件失败"));
    reader.onload = () => resolve(String(reader.result).replace(/^data:[^,]*,/, ""));
    reader.readAsDataURL(file);
  });
}

async function submit(clearPrompt = false, pending?: CcOutgoing) {
  if (conflict.value || sending.value || inputDisabled.value || deliveryUnknown.value) return;
  const rawText = pending?.rawText ?? text.value;
  const quotes = pending ? (pending.quotes ?? []) : draftQuotes.value.map(item => ({ ...item }));
  const message = pending?.text ?? formatQuotedPrompt(rawText, quotes);
  const files = pending?.files ?? [...attachments.value];
  const hasPerQuoteReply = quotes.some(item => Boolean(item.reply?.trim()));
  if (!rawText.trim() && !files.length && !hasPerQuoteReply) {
    if (!pending && quotes.length) {
      toast.info("请输入针对引用内容的回复");
      textareaRef.value?.focus();
    }
    return;
  }
  const sendingKey = props.store.activeSessionId.value;
  props.store.sendingKeys.add(sendingKey);
  try {
    if (!session.value) {
      await createAndSend(message, rawText, quotes, files);
      return;
    }
    if (ended.value) {
      await resumeNow(message, rawText, quotes, files);
      return;
    }
    // 发送目标在发起时定下：上传附件期间左栏切到别的会话，仍发给这个会话的终端
    const sessionKey = props.store.activeSessionId.value;
    const terminalId = pending?.terminalId ?? terminal.value?.terminalId;
    if (!terminalId || !props.store.validTarget(sessionKey, terminalId)) {
      if (pending) restoreDraft(sessionKey, editableDraft(pending));
      toast.warning("原终端已关闭或会话已变化，消息未发送");
      return;
    }
    if (!pending) {
      text.value = "";
      attachments.value = [];
      draftQuotes.value = [];
    }
    let uploaded = pending?.uploaded;
    if (!uploaded) {
      try {
        uploaded = await uploadAll(terminalId, files);
      } catch (error) {
        // 自己取消的不算出错，内容照样放回输入框
        if (!isTransferCancelled(error)) toast.error(errorMessage(error, "上传附件失败"));
        restoreDraft(sessionKey, { text: rawText, files, quotes });
        return;
      }
    }
    stickToBottom.value = true;
    const outgoing: CcOutgoing = { text: message, rawText, quotes, files, terminalId, uploaded };
    handleResult(sessionKey, await props.store.send(message, { sessionId: sessionKey, terminalId, uploaded, clearPrompt }), outgoing);
  } finally {
    props.store.sendingKeys.delete(sendingKey);
  }
}

// 草稿按会话分开（§6.4）：切会话时存下输入框里的文字、附件与引用，切回来还原；新建草稿的键为空串。存在 store 里，切内核卸掉本组件也不丢
const drafts = props.store.drafts;

// 组件已卸掉（左栏选了 Coda 或 agy 会话，CC 的当前会话不变）：之后到达的失败回调只能存进 store 里的草稿
let unmounted = false;

const hasInput = computed(() => Boolean(text.value || attachments.value.length || draftQuotes.value.length));
const queuedDrafts = computed(() => props.store.unsent.get(draftSlotKey.value) ?? []);
const nextDraft = computed(() => queuedDrafts.value[0]);

watch(hasInput, present => {
  if (!present) deliveryUnknown.value = false;
}, { flush: "sync" });

function currentDraft(): CcDraft {
  return { text: text.value, files: [...attachments.value], quotes: draftQuotes.value.map(item => ({ ...item })), deliveryUnknown: deliveryUnknown.value };
}

function editableDraft(pending: CcOutgoing): CcDraft {
  return { text: pending.rawText, files: [...pending.files], quotes: pending.quotes?.map(item => ({ ...item })) };
}

function loadDraft(draft?: CcDraft) {
  text.value = draft?.text ?? "";
  attachments.value = [...(draft?.files ?? [])];
  draftQuotes.value = draft?.quotes?.map(item => ({ ...item })) ?? [];
  deliveryUnknown.value = Boolean(draft?.deliveryUnknown);
}

function queueDraft(key: string, draft: CcDraft) {
  const queue = props.store.unsent.get(key);
  if (queue) queue.push(draft);
  else props.store.unsent.set(key, [draft]);
}

function recoverDraft() {
  if (sending.value || inputDisabled.value || conflict.value || !nextDraft.value) return;
  const key = draftSlotKey.value;
  const queue = queuedDrafts.value;
  if (hasInput.value) queue.push(currentDraft());
  loadDraft(queue.shift());
  if (!queue.length) props.store.unsent.delete(key);
  focusInput();
}

function restoreDraft(key: string, draft: CcDraft) {
  const target = props.store.draftTarget(key);
  if (target === undefined) return;
  key = target;
  if (!unmounted && draftSlotKey.value === key && !hasInput.value && !conflict.value) {
    loadDraft(draft);
    return;
  }
  queueDraft(key, draft);
  toast.info(draft.deliveryUnknown ? "送达情况未知，已保留草稿，请先核对记录" : "未发出的内容已单独保留，可在原会话中取回");
}

function leaveDraft(key: string) {
  const next = props.store.draftTarget(key);
  if (next === undefined) return;
  if (next !== key) {
    if (hasInput.value) queueDraft(next, currentDraft());
    if (conflict.value) queueDraft(next, editableDraft(conflict.value));
    return;
  }
  if (hasInput.value) drafts.set(key, currentDraft());
  if (conflict.value) queueDraft(key, editableDraft(conflict.value));
}

async function createAndSend(message: string, rawText: string, quotes: HarnessQuoteItem[], files: CcAttachment[]) {
  if (!draftReady.value) return;
  const sessionKey = draftSlotKey.value;
  rememberLocation();
  text.value = "";
  attachments.value = [];
  draftQuotes.value = [];
  stickToBottom.value = true;
  const sessionId = await props.store.create({
    hostId: draftHostId.value,
    cwd: draftCwd.value,
    adapter: effectiveAdapter.value,
    project: props.directory,
    text: message,
    launch: { ...launch },
    upload: files.length ? terminalId => uploadAll(terminalId, files) : undefined,
    onUnsent: (created, deliveryUnknown) => restoreDraft(created, { text: rawText, files, quotes, deliveryUnknown }),
  });
  if (sessionId) emit("sessionCreated", sessionId);
  else restoreDraft(sessionKey, { text: rawText, files, quotes });
}

/** 续接已结束的会话（§6.2）：在原主机与目录续接，带上当前选的模型与思考强度；原会话还在远端运行时由 store 改为接回。有消息就在就绪后发出。 */
async function resumeNow(message = "", rawText = message, quotes: HarnessQuoteItem[] = [], files: CcAttachment[] = []) {
  const current = session.value;
  if (!current || !hostConnected(current.hostId)) return;
  const sessionKey = draftSlotKey.value;
  if (message || files.length) {
    text.value = "";
    attachments.value = [];
    draftQuotes.value = [];
  }
  stickToBottom.value = true;
  const sessionId = await props.store.resume(current.sessionId, {
    text: message,
    launch: { ...launch },
    upload: files.length ? terminalId => uploadAll(terminalId, files) : undefined,
    onUnsent: message || files.length ? (created, deliveryUnknown) => restoreDraft(created, { text: rawText, files, quotes, deliveryUnknown }) : undefined,
  });
  if (sessionId) emit("sessionCreated", sessionId);
  else if (message || files.length) restoreDraft(sessionKey, { text: rawText, files, quotes });
}

function handleResult(sessionKey: string, result: CcSendResult, original: CcOutgoing) {
  const here = !unmounted && draftSlotKey.value === sessionKey;
  if (result.ok) {
    if (result.outcome.tookControl) toast.info("已从 Harness 收回这个终端的控制权");
    return;
  }
  if (result.code === "PROMPT_NOT_EMPTY" && here && !conflict.value && props.store.validTarget(sessionKey, original.terminalId)) {
    // 附件已传到远端：选「清空终端输入框后发送」时带着原附件重发，不再上传
    conflict.value = original;
    return;
  }
  if (result.code === "AWAITING_HUMAN") {
    toast.warning(
      dialogCard.value
        ? `${brandName.value} 正在等待确认（${dialogLabel.value}），请先处理后再发送`
        : `${brandName.value} 正在等待在终端作答（${dialogLabel.value}），请先去终端处理`,
    );
  } else if (result.code === "SESSION_LIMIT") {
    toast.warning({ message: result.message, duration: 6000, showClose: true });
  } else {
    toast.error(result.message);
  }
  restoreDraft(sessionKey, { ...editableDraft(original), deliveryUnknown: result.deliveryUnknown });
}

function resolveConflict(action: "clear" | "terminal" | "cancel") {
  const pending = conflict.value;
  conflict.value = null;
  if (!pending) return;
  if (action === "clear" && !sending.value && !inputDisabled.value && !deliveryUnknown.value && props.store.validTarget(draftSlotKey.value, pending.terminalId)) {
    void submit(true, pending);
  } else {
    restoreDraft(draftSlotKey.value, editableDraft(pending));
    if (action === "terminal") openTerminal();
  }
}

async function onStop() {
  const result = await props.store.stop();
  if (!result.ok) toast.error(result.message);
}

function acceptSuggestion() {
  const full = ghostDisplay.value?.full;
  if (!full) return;
  expandComposer(true);
  if (!replaceTextareaText(textareaRef.value, full)) text.value = full;
  void nextTick(() => {
    autoGrow();
    const el = textareaRef.value;
    if (el) el.setSelectionRange(full.length, full.length);
  });
}

const commandListId = useId();
const activeCommand = ref("");
const commandsDismissed = ref(false);
const commandChoices = computed(() => (inputDisabled.value || draftQuotes.value.length || commandsDismissed.value ? [] : matchCcCommands(session.value?.adapter ?? effectiveAdapter.value, text.value)));
const commandIndex = computed(() => Math.max(0, commandChoices.value.findIndex(item => item.name === activeCommand.value)));
watch(text, () => {
  activeCommand.value = "";
  commandsDismissed.value = false;
}, { flush: "sync" });

// 候选弹出在静止的鼠标下面时不算选中。
function hoverCommand(event: MouseEvent, name: string) {
  if (event.movementX || event.movementY) activeCommand.value = name;
}

// 方向键选、回车或 Tab 填入、Esc 收起。没打斜杠时只是顺带认出来的，只有 Tab 填入，回车照常发送。
// 自定义命令不在候选里：打的不是候选名的开头、也没选过时，回车照原样发送。
function onCommandKey(event: KeyboardEvent): boolean {
  const choices = commandChoices.value;
  if (!choices.length || event.shiftKey || event.ctrlKey || event.metaKey || event.altKey) return false;
  const slash = isSlashDraft(text.value);
  const { name } = choices[commandIndex.value]!;
  const chosen = slash && (activeCommand.value || name.startsWith(`/${text.value.slice(1).toLowerCase()}`));
  if (event.key === "Tab" || (chosen && event.key === "Enter")) acceptCommand(name);
  else if (slash && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
    const next = (commandIndex.value + (event.key === "ArrowDown" ? 1 : -1) + choices.length) % choices.length;
    activeCommand.value = choices[next]!.name;
    document.getElementById(`${commandListId}-${next}`)?.scrollIntoView({ block: "nearest" });
  } else if (slash && event.key === "Escape") commandsDismissed.value = true;
  else return false;
  event.preventDefault();
  return true;
}

function acceptCommand(name: string) {
  if (!replaceTextareaText(textareaRef.value, name)) text.value = name;
  void nextTick(() => {
    autoGrow();
    textareaRef.value?.focus();
  });
}

function onKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (onCommandKey(event)) return;
  if (event.key === "Tab" && !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && ghostDisplay.value) {
    event.preventDefault();
    acceptSuggestion();
    return;
  }
  if (event.key === "Enter" && event.altKey && !event.shiftKey && !event.ctrlKey && !event.metaKey) {
    event.preventDefault();
    insertTextareaText(textareaRef.value, "\n");
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
    event.preventDefault();
    if (canSend.value) void submit();
    else if (!sending.value && !inputDisabled.value && sendReady.value && draftQuotes.value.length && !hasSendableDraft.value) {
      toast.info("请输入针对引用内容的回复");
    }
  } else if (event.key === "Escape") {
    // 工作中按 Esc 停止，与终端里的 Claude Code / agy 一致；输入框里已写的草稿保留，停下后可直接发送。
    if (working.value) {
      event.preventDefault();
      void onStop();
    } else if (!text.value && activeSuggestion.value) {
      event.preventDefault();
      dismissedSuggestion.value = activeSuggestion.value;
    } else if (collapseComposerIfIdle()) {
      event.preventDefault();
    }
  }
}

function addFiles(files: CcAttachment[]) {
  const accepted = files.filter(file => !(file instanceof File) || file.size <= blobUploadLimitBytes);
  if (accepted.length < files.length) {
    toast.warning("选择或粘贴的单个文件不能超过 25 MiB；桌面应用中可把更大的文件拖进输入框（至多 200 MiB）");
  }
  const room = Math.max(0, maxAttachments - attachments.value.length);
  if (accepted.length > room) toast.warning(`单条消息至多附加 ${maxAttachments} 个文件`);
  attachments.value = [...attachments.value, ...accepted.slice(0, room)];
}

function onPaste(event: ClipboardEvent) {
  const files = [...(event.clipboardData?.files ?? [])];
  if (!files.length) return;
  event.preventDefault();
  addFiles(files);
}

// —— 传到会话目录 ——

const transfers = useFileTransfers(remote, "chat");
const attachmentUploads = useTerminalUploads(remote, () => terminal.value);
/** 会话现在所在的目录：终端里换过目录就用新的。 */
const sessionDir = computed(() => (terminal.value && dirsOf(terminal.value)[0]) || session.value?.cwd || "");

const { dropping, onDragEnter, onDragOver, onDragLeave, onDrop } = useChatDrop(rootRef, {
  zones: () => [
    ...(session.value && hostConnected(session.value.hostId) ? ["directory" as const] : []),
    ...(inputDisabled.value ? [] : ["message" as const]),
  ],
  onPaths(zone, paths) {
    if (zone === "directory") uploadToDirectory(paths);
    else attach(paths.map(path => ({ name: baseName(path), path })));
  },
  onFiles: attach,
});

function attach(files: CcAttachment[]) {
  addFiles(files);
  expandComposer(true);
}

/** 作为正式文件传到会话目录，传完把路径填进输入框，接着就能说要拿它们做什么。 */
function uploadToDirectory(paths: string[]) {
  const key = draftSlotKey.value;
  const dir = sessionDir.value;
  void transfers.upload(session.value!.hostId, dir, paths, ({ done }) => {
    if (unmounted || draftSlotKey.value !== key || inputDisabled.value) return;
    // 以后端返回的路径为准：会话目录可能是 `~` 开头或带结尾斜杠；文件夹取它自己那一层
    const added = paths.flatMap(path => {
      const file = done.find(item => isUnder(item.localPath, path));
      return file ? [file.remotePath.slice(0, file.remotePath.length + path.length - file.localPath.length)] : [];
    });
    if (added.length) appendInput(added.map(path => (/\s/.test(path) ? `"${path}"` : path)).join(" "));
  });
}

/** 正在输入就写在光标处（可撤销），否则接在末尾，不抢走别处的焦点。 */
function appendInput(value: string) {
  const el = textareaRef.value;
  const typing = el && document.activeElement === el;
  const before = typing ? text.value.slice(0, el.selectionStart) : text.value;
  const spaced = `${before && !/\s$/.test(before) ? " " : ""}${value} `;
  if (!typing || !insertTextareaText(el, spaced)) text.value += spaced;
  expandComposer(false);
}

function onPlusCommand(command: string | number) {
  expandComposer(false);
  if (command === "file") fileInputRef.value?.click();
  else if (command === "files") {
    requestFileReveal({ hostId: session.value!.hostId, path: sessionDir.value, kind: "dir" });
    emit("showRemoteFiles");
  } else if (command === "terminal") openTerminal();
  else if (command === "resumeTerminal") void resumeInTerminal();
  else if (command === "resume") void resumeNow();
}

function onSendClusterClick() {
  if (working.value && !hasSendableDraft.value) {
    void onStop();
    return;
  }
  if (!composerExpanded.value) {
    expandComposer(true);
    return;
  }
  if (canSend.value) void submit();
  else if (!sending.value && !inputDisabled.value && sendReady.value && draftQuotes.value.length && !hasSendableDraft.value) {
    toast.info("请输入针对引用内容的回复");
    textareaRef.value?.focus();
  } else textareaRef.value?.focus();
}

const {
  expanded: composerExpanded,
  overflowVisible: composerOverflowVisible,
  expand: expandComposer,
  collapseIfIdle: collapseComposerIfIdle,
  onPointerDown: onComposerPointerDown,
  onFocusIn: onComposerFocusIn,
  onFocusOut: onComposerFocusOut,
} = useComposerExpand({
  composerRef,
  textareaRef,
  keepOpen: () => hasDraftContent.value || modelPopOpen.value || modePopOpen.value || Boolean(dropping.value),
  popoverOpen: () => modelPopOpen.value || modePopOpen.value,
  disabled: () => inputDisabled.value,
});

function onPickFiles(event: Event) {
  const input = event.target as HTMLInputElement;
  addFiles([...(input.files ?? [])]);
  input.value = "";
}

const autoGrow = useAutoGrowTextarea(textareaRef, text);

function openTerminal() {
  const current = session.value;
  if (current?.terminalId) emit("openTerminal", current.hostId, current.terminalId);
}

const openingTerminal = ref(false);

/** 已结束或远端历史会话「打开终端」（`TV-D19`）：接回仍在运行的远端会话，否则在原目录续接（不带消息，沿用所选模型与思考强度），并在右栏打开它。 */
async function resumeInTerminal() {
  const current = session.value;
  if (!current || openingTerminal.value || !hostConnected(current.hostId)) return;
  openingTerminal.value = true;
  stickToBottom.value = true;
  try {
    const target = await props.store.openInTerminal(current.sessionId, { ...launch });
    if (!target) return;
    if (target.sessionId !== current.sessionId) emit("sessionCreated", target.sessionId);
    emit("openTerminal", target.hostId, target.terminalId);
  } finally {
    openingTerminal.value = false;
  }
}

// —— 已结束会话的提示条（`TV-D16` / `TV-D20`） ——

function formatSyncTime(ms: number) {
  return new Date(ms).toLocaleString("zh-CN", { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" });
}

const endedHint = computed(() => {
  const current = session.value;
  if (!current) return "";
  const indexed = props.store.isIndexed(current.sessionId);
  const cachedAt = conv.value?.cachedAt ?? 0;
  const cached = cachedAt ? `本机缓存的记录（同步于 ${formatSyncTime(cachedAt)}）` : "";
  if (hostConnected(current.hostId)) {
    if (cached) return `远端读不到这个会话的记录，显示的是${cached}。`;
    if (detached.value) return "连接已断开，远端会话可能仍在运行。发消息或打开终端会先接回它。";
    return indexed ? "终端已结束。发消息即在原目录续接这个会话。" : "远端历史会话（只读）。发消息即在原目录续接这个会话。";
  }
  const host = hostLabel(current.hostId) || "主机";
  if (cached && conv.value?.cacheBehind) return `${host} 未连接，正在离线查看${cached}；更早的记录本机还没同步到，连上后可往前翻、可续接。`;
  if (cached) return `${host} 未连接，正在离线查看${cached}；${detached.value ? "远端会话可能仍在运行，连上后可接回" : "连上后可续接"}。`;
  if (detached.value) return `连接已断开，远端会话可能仍在运行；连上 ${host} 后可查看记录并接回。`;
  return `${indexed ? "终端已结束" : "远端历史会话"}，${host} 未连接；连上后可查看记录并续接。`;
});

// —— 状态条文字 ——

const modeLabels: Record<string, string> = {
  default: "逐项确认",
  acceptEdits: "自动接受编辑",
  plan: "计划模式",
  bypassPermissions: "跳过确认",
  auto: "自动模式",
};

function modeLabel(mode: string) {
  return modeLabels[mode] ?? mode;
}

function formatTokens(value: number) {
  return value >= 1000 ? `${(value / 1000).toFixed(value >= 100_000 ? 0 : 1)}k` : String(value);
}

// —— 贴底跟随 ——

watch(
  () => props.store.activeSessionId.value,
  () => {
    pinToBottom();
  },
  { immediate: true, flush: "post" },
);

watch(
  () => [conv.value?.path, conv.value?.generation, conv.value?.loading] as const,
  ([path, _generation, loading], [prevPath, _prevGeneration, prevLoading]) => {
    if (!stickToBottom.value) return;
    if ((!loading && prevLoading) || (path && path !== prevPath)) pinToBottom();
  },
  { flush: "post" },
);

watch(
  () => [conv.value?.entries.length, view.value.tasks.length, liveBackground.value.length, pendingQueue.value.length, working.value, awaiting.value, dialogCard.value?.fingerprint ?? "", props.store.startPhase.value, liveText.value.length, liveTool.value?.lines.length],
  () => {
    if (stickToBottom.value) scrollToEnd();
  },
  { flush: "post" },
);

watch(draftSlotKey, (next, previous) => {
  pinToBottom();
  dismissedSuggestion.value = "";
  if (previous && props.store.replacements.get(previous) === next) {
    if (conflict.value) queueDraft(next, editableDraft(conflict.value));
    conflict.value = null;
    const saved = drafts.get(next);
    if (saved) {
      if (hasInput.value) queueDraft(next, saved);
      else loadDraft(saved);
    }
  } else {
    leaveDraft(previous);
    conflict.value = null;
    loadDraft(drafts.get(next));
  }
  drafts.delete(next);
}, { flush: "sync" });

watch(() => conflict.value && props.store.validTarget(draftSlotKey.value, conflict.value.terminalId), valid => {
  if (valid === false && conflict.value) resolveConflict("cancel");
});

function removeDraftQuote(id: string) {
  if (inputDisabled.value || sending.value) return;
  draftQuotes.value = draftQuotes.value.filter(item => item.id !== id);
}

function updateDraftQuoteReply(id: string, reply: string) {
  if (inputDisabled.value || sending.value) return;
  const target = draftQuotes.value.find(item => item.id === id);
  if (target) target.reply = reply;
}

function onQuoteTraySubmit() {
  if (canSend.value) void submit();
  else if (!sending.value && !inputDisabled.value && sendReady.value && draftQuotes.value.length && !hasSendableDraft.value) {
    toast.info("请输入针对引用内容的回复");
  }
}

function addQuote(quote: HarnessQuoteItem): boolean {
  if (inputDisabled.value) {
    toast.warning("当前远程会话正在启动中，请稍后再试");
    return false;
  }
  const key = quoteDedupKey(quote);
  const incomingReply = quote.reply?.trim() || "";
  const exactExisting = draftQuotes.value.find(
    item => quoteDedupKey(item) === key && (item.reply?.trim() || "") === incomingReply,
  );
  if (exactExisting) {
    toast.info("该片段已在引用列表中");
    return true;
  }
  const emptyExisting = incomingReply
    ? draftQuotes.value.find(item => quoteDedupKey(item) === key && !item.reply?.trim())
    : undefined;
  if (emptyExisting) {
    emptyExisting.reply = incomingReply;
    toast.info("已更新该引用的回复");
    return true;
  }
  if (draftQuotes.value.length >= maxAttachedQuotes) {
    toast.info(`单次最多附带 ${maxAttachedQuotes} 条引用`);
    return false;
  }
  draftQuotes.value = [...draftQuotes.value, { ...quote, ...(incomingReply ? { reply: incomingReply } : {}) }];
  return true;
}

function focusInput() {
  expandComposer(true);
}

function fillPrompt(prompt: string, options?: { append?: boolean }): boolean {
  if (inputDisabled.value) return false;
  if (!options?.append) draftQuotes.value = [];
  text.value = options?.append && text.value.trim()
    ? `${text.value.trimEnd()}\n\n${prompt}`
    : prompt;
  expandComposer(true);
  return true;
}

onMounted(() => {
  // 切内核回来：还原这个会话离开时的草稿
  const key = draftSlotKey.value;
  const saved = drafts.get(key);
  if (saved) {
    drafts.delete(key);
    loadDraft(saved);
  }
  autoGrow();
});

onBeforeUnmount(() => {
  unmounted = true;
  props.store.cancelPendingSelect();
  leaveDraft(draftSlotKey.value);
});

const draftRevision = computed(() => {
  if (!hasInput.value && !conflict.value) return;
  // 订阅文字、文件和引用的实际内容，宿主只读标记。
  currentDraft();
  return Symbol();
});
defineExpose({ focusInput, fillPrompt, addQuote, scrollToBottom: pinToBottom, hasDraft: () => hasInput.value || !!conflict.value, draftRevision });
</script>

<style lang="scss" scoped>
@use "../rows/composerStyle" as composer;

.ccConversation {
  position: relative;
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
}

.ccScroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: var(--uiSpace16) var(--uiSpace24) var(--uiSpace8);

  &.draftMode {
    display: flex;
    flex-direction: column;
    padding-bottom: var(--uiSpace16);
  }
}

.ccMessageList {
  --rowGap: var(--uiSpace20);

  display: flex;
  flex-direction: column;
  gap: var(--rowGap);
  max-width: 880px;
  width: 100%;
  margin: 0 auto;
}

.ccDraftEmpty {
  display: flex;
  justify-content: center;
}

.ccPlace {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  container-type: inline-size;

  .ccPlaceRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    min-width: 0;

    @container (max-width: 300px) {
      flex-wrap: wrap;
      .ccPlaceLabel { width: 100%; }
    }
  }

  .ccPlaceLabel,
  .ccConnected {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }

  .ccConnected { color: var(--uiSuccessText); }

  .ccSelect,
  .ccInput {
    flex: 1;
    min-width: 0;
    height: var(--uiControlSm);
    box-sizing: border-box;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgSurface);
    color: var(--uiTextPrimary);
    font: inherit;

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .ccInput { font-family: var(--uiFontMono); }
  .ccPlaceHint { margin: 0; color: var(--uiWarningText); }
}

.ccLinkBtn {
  flex-shrink: 0;
  padding: 2px var(--uiSpace6);
  border: none;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiBrandText, var(--uiBrand));
  font: inherit;
  font-size: var(--uiFontLabel);
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillSubtle); }
  &:disabled { color: var(--uiTextTertiary); cursor: default; }
  &.muted { color: var(--uiTextSecondary); }
}

.ccCenter {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace8);
  margin: 0;
  padding: var(--uiSpace24) 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.ccOlder {
  align-self: center;
  padding: 2px var(--uiSpace10);
  border: none;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;
}

.ccQueued {
  display: flex;
  align-items: baseline;
  justify-content: flex-end;
  gap: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
}

.ccQueuedTag {
  flex-shrink: 0;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}

.ccQueuedText {
  max-width: 70%;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.ccAwait,
.ccConflict {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiWarningTint, var(--uiFillSubtle));
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
}

.ccDrop {
  position: absolute;
  inset: var(--uiSpace8);
  z-index: 20;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  pointer-events: none;
}

.ccDropZone {
  display: flex;
  flex: 3 1 0;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace4);
  min-height: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusLg);
  background: linear-gradient(var(--uiFillSubtle), var(--uiFillSubtle)), color-mix(in srgb, var(--uiBgElevated) 94%, transparent);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBody);

  &.directory { flex-grow: 2; }

  &.over {
    background: color-mix(in srgb, var(--uiBrandTint) 95%, transparent);
    color: var(--uiTextPrimary);
  }

  small {
    max-width: 100%;
    overflow: hidden;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.ccConflict,
.ccTransfers {
  box-sizing: border-box;
  flex-shrink: 0;
  width: calc(100% - 48px);
  max-width: 440px;
  margin: var(--uiSpace8) auto 0;
  transition: max-width 220ms cubic-bezier(0.22, 1, 0.36, 1);

  &.isWide {
    max-width: 660px;
    transition: max-width 250ms cubic-bezier(0.22, 1, 0.36, 1);
  }
}

.ccDialog {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
}

.ccDialogHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  color: var(--uiTextSecondary);
}

.ccDialogKind {
  color: var(--uiTextPrimary);
  font-weight: 600;
}

.ccDialogWarnIcon {
  flex-shrink: 0;
  color: var(--uiWarningIcon);
}

.ccDialogActions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
}

.ccActionKey {
  display: inline-flex;
  align-items: center;
  margin-left: var(--uiSpace6);
  padding: 1px 5px;
  border-radius: var(--uiRadiusXs, 4px);
  background: color-mix(in srgb, currentColor 14%, transparent);
  color: inherit;
  font-family: var(--uiFontMono);
  font-size: 11px;
  font-weight: 500;
  line-height: 1.3;
  opacity: 0.85;
}

.ccDialogTitle {
  margin: 0;
  max-height: 160px;
  overflow: auto;
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption, 12px);
  line-height: 1.5;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.ccDialogScreen {
  max-height: min(46vh, 420px);
  overflow: auto;
  white-space: pre;
  overflow-wrap: normal;
}

.ccDialogKeys {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace6);
}

.ccPanelInput {
  flex: 1 1 200px;
  min-width: 0;
  padding: var(--uiSpace4) var(--uiSpace8);
  border: 1px solid var(--uiBorderSubtle, transparent);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault, transparent);
  color: var(--uiTextPrimary);
  font: inherit;

  &:focus-visible { outline: 2px solid var(--uiFocusRing, var(--uiBrand)); outline-offset: -1px; }
}

.ccOptionDetail {
  display: block;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
}

.ccCommands {
  display: flex;
  flex-direction: column;
  max-height: 220px;
  overflow: auto;
  padding: var(--uiSpace6);
}

.ccDialogOptions {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.ccOption {
  display: flex;
  align-items: baseline;
  gap: var(--uiSpace8);
  width: 100%;
  padding: var(--uiSpace6) var(--uiSpace8);
  border: none;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;

  &:hover:not(:disabled, [role="option"]),
  &.active { background: var(--uiFillDefault, var(--uiFillSubtle)); }
  &:focus-visible { outline: 2px solid var(--uiFocusRing, var(--uiBrand)); outline-offset: -2px; }
  &:disabled { color: var(--uiTextTertiary); cursor: default; }
  &.current .ccOptionText { color: var(--uiBrandText, var(--uiBrand)); }
}

.ccOptionNum {
  flex-shrink: 0;
  width: 14px;
  color: var(--uiTextTertiary);
  font-variant-numeric: tabular-nums;
}

.ccOptionText { overflow-wrap: anywhere; }

.ccOptionDesc {
  margin-left: auto;
  padding-left: var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  white-space: nowrap;
}

.ccDialogFoot {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
}

.ccResume {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  width: 100%;
  margin-top: var(--uiSpace8);
  text-align: left;
}

.ccResumeGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.ccResumeHead {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--uiSpace8) var(--uiSpace4);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}

.ccResumeItem {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace6) var(--uiSpace8);
  border: none;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  text-align: left;
  cursor: pointer;

  &:hover:not(:disabled) { background: var(--uiFillSubtle); }
  &:hover:not(:disabled) .ccResumeAction { opacity: 1; }
  &:disabled { color: var(--uiTextTertiary); cursor: default; }
}

.ccResumeLogo {
  flex-shrink: 0;
  width: 14px;
  height: 14px;
}

.ccResumeName {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ccResumeMeta {
  flex-shrink: 0;
  margin-left: auto;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  font-variant-numeric: tabular-nums;
}

.ccResumeAction {
  flex-shrink: 0;
  color: var(--uiBrandText, var(--uiBrand));
  font-size: var(--uiFontLabel);
  opacity: 0.7;
}

.ccResumeNote {
  margin: 0;
  padding: 0 var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);

  &.error { color: var(--uiDangerText); }
}

.ccEnded {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);

  > svg { flex-shrink: 0; color: var(--uiTextTertiary); }
}

.ccSpacer { flex: 1; }

// 底部输入浮岛：与 agy 及 Coda Harness messageInput.harnessSurface 同一套样式（rows/composerStyle.scss）。
.ccConversation .ccComposer.harnessSurface {
  @include composer.surface("cc");

  .ccModelLogo {
    width: 15px;
    height: 15px;
  }

  .ccSenderInput {
    display: grid;
    grid-template-columns: minmax(0, 1fr);

    > .ccTextarea,
    > .ccGhostOverlay {
      grid-area: 1 / 1;
      margin: 0;
      font-family: inherit;
      font-size: 14px;
      font-weight: 400;
      line-height: 22px;
      letter-spacing: normal;
      overflow-wrap: break-word;
    }

    > .ccTextarea {
      position: relative;
      z-index: 2;
    }

    > .ccGhostOverlay {
      position: relative;
      z-index: 1;
      box-sizing: border-box;
      width: 100%;
      min-width: 0;
      max-height: 164px;
      overflow: hidden;
      pointer-events: none;
      user-select: none;
    }

    .ccGhostPrefix {
      color: transparent;
    }

    .ccGhostText {
      color: var(--uiTextTertiary);
      opacity: 0.72;
    }

    .ccGhostTab {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      flex-shrink: 0;
      height: 18px;
      padding: 0 5px;
      border: 1px solid var(--uiBorderDefault);
      border-radius: var(--uiRadiusXs, 4px);
      background: var(--uiFillSubtle);
      color: var(--uiTextTertiary);
      font-family: var(--uiFontMono);
      font-size: 11px;
      font-weight: 500;
      line-height: 1;
      opacity: 0.85;
    }
  }

  &.harnessCollapsed .ccSenderInput > .ccGhostOverlay {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 42px;
    padding: 10px 44px 10px 14px;

    .ccGhostBody {
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }

  &.harnessExpanded .ccSenderInput > .ccGhostOverlay {
    display: block;
    min-height: 36px;
    padding: 10px 14px 4px 14px;
    white-space: pre-wrap;

    .ccGhostTab {
      margin-left: 6px;
      vertical-align: 1px;
    }
  }
}

@include composer.optionMenu("cc");

@media (prefers-reduced-motion: reduce) {
  .ccConflict,
  .ccTransfers {
    transition: none;
  }

  .ccConversation .ccComposer.harnessSurface {
    @include composer.surfaceStill;
  }
}
</style>

<template>
  <main ref="pageRef" class="harnessPage" :class="{ standalone: isStandaloneApp }" data-density="dense">
    <div v-if="hasInsetTitlebar && pageVisible" class="windowDragRegion harnessDragRegion electrobun-webkit-app-region-drag" aria-hidden="true" />

    <!-- 三栏工作区（已打开工程或新手引导预览） -->
    <div
      v-if="hasWorkspace"
      ref="workspaceRef"
      class="harnessWorkspace"
      :class="{
        narrow: effectiveNarrow,
        standalone: isStandaloneApp,
        swapped: centerRightSwapped,
        maximized: !effectiveNarrow && inspectorMaximized,
        chatDrawerOpen: !effectiveNarrow && inspectorMaximized && maximizedChatOpen,
        isResizing: resizingSide !== null,
      }">
      <!-- 左右侧边栏缩放展开按钮：始终固定在工作区最左侧 / 最右侧，不随侧栏收放或中右互换位移 -->
      <button
        type="button"
        class="workspaceSidebarToggle left electrobun-webkit-app-region-no-drag"
        :aria-expanded="leftSidebarOpen"
        :aria-label="leftToggleLabel"
        :title="leftToggleTitle"
        @click="toggleLeftSidebar">
        <icon-layout-sidebar :size="16" aria-hidden="true" />
        <span v-if="!leftSidebarOpen && hasListedUnread" class="sidebarUnreadDot" aria-hidden="true" />
      </button>
      <button
        type="button"
        class="workspaceSidebarToggle right electrobun-webkit-app-region-no-drag"
        :aria-expanded="rightSidebarOpen"
        :aria-label="rightSidebarOpen ? '收起右栏' : '展开右栏'"
        :title="rightToggleTitle"
        @click="toggleRightSidebar">
        <icon-layout-sidebar-right :size="16" aria-hidden="true" />
      </button>

      <!-- 桌面停靠左栏 / 窄屏左侧抽屉 -->
      <template v-if="!effectiveNarrow">
        <div
          ref="leftDockRef"
          class="leftDockWrap"
          :class="{ isCollapsed: leftDockHidden }"
          :style="leftDockStyle"
          :inert="leftDockHidden || undefined"
          :aria-hidden="leftDockHidden || undefined">
          <div class="dockInner" :style="leftDockInnerStyle">
            <harnessLeftRail
              :isGuidePreview="isGuidePreview && !currentDirectory"
              :currentDirectory="displayDirectory"
              :projects="displayProjects"
              :pinnedProjects="pinnedProjects"
              :pinnedSessions="pinnedSessions"
              :sessionsByDirectory="displaySessionsByDirectory"
              :loadingDirectories="loadingDirectories"
              :hasMoreDirectories="hasMoreSessionsByDirectory"
              :loadingMoreDirectories="loadingMoreSessionsByDirectory"
              :canRemoveProject="Boolean(workspaceStore.removeProject)"
              :worktreeProjects="worktreeRail"
              :switchingDirectory="switchingDirectory"
              :pickingDirectory="pickingDirectory"
              :history="displayHistory"
              :activeSessionFile="displaySessionFile"
              :activeSessionName="displaySessionName"
              :parentFile="activeKernel === 'codacli' ? agentState.parentFile : undefined"
              :subAgents="activeKernel === 'codacli' ? agentState.subAgents : []"
              :runningFiles="displayRunningFiles"
              :unreadSessionKeys="unreadSessionKeys"
              :loadingSessions="agentState.loading || agentState.historyLoading"
              :initialized="agentState.initialized"
              reserveLeft
              @openSearch="openSearchModal"
              @openSettings="settingsVisible = true"
              @pickDirectory="pickProjectDirectory"
              @selectProject="selectProjectDirectory"
              @removeProject="onRemoveProject"
              @archiveProject="onArchiveProject"
              @reorderProject="onReorderProject"
              @togglePinProject="onTogglePinProject"
              @togglePinSession="onTogglePinSession"
              @newChat="onNewChat"
              @newChatInProject="onNewChatInProject"
              @refreshSessions="onRefreshSessions"
              @selectSession="onSelectSession"
              @selectProjectSession="onSelectProjectSession"
              @expandProjectMore="onExpandProjectMore"
              @renameProjectSession="onRenameProjectSession"
              @archiveProjectSession="onArchiveProjectSession"
              @removeProjectSession="onRemoveProjectSession"
              @openSessionTerminal="onOpenSessionTerminal"
              @closeSessionTerminal="onCloseSessionTerminal" />
          </div>
        </div>
        <div
          class="columnResizer left"
          :class="{ active: resizingSide === 'left', isCollapsed: leftDockHidden }"
          role="separator"
          aria-orientation="vertical"
          aria-label="调整左侧工程与会话栏宽度（双击恢复默认）"
          :aria-valuemin="minLeftWidth"
          :aria-valuemax="maxLeftWidth"
          :aria-valuenow="effectiveColumnWidths.left"
          :aria-hidden="leftDockHidden || undefined"
          :tabindex="leftDockHidden ? -1 : 0"
          title="拖拽调整左栏宽度，双击恢复默认"
          @pointerdown="onResizerPointerDown('left', $event)"
          @pointermove="onResizerPointerMove"
          @pointerup="finishResize"
          @pointercancel="finishResize"
          @lostpointercapture="finishResize()"
          @dblclick="resetColumnWidth('left')"
          @keydown="onResizerKeydown('left', $event)" />
      </template>
      <template v-else>
        <transition name="harnessDrawerLeft">
          <div
            v-if="leftDrawerOpen"
            class="drawerBackdrop left"
            role="presentation"
            @click.self="leftDrawerOpen = false">
            <div class="drawerSheet left" role="dialog" aria-label="工程与会话导航抽屉">
              <harnessLeftRail
                :isGuidePreview="isGuidePreview && !currentDirectory"
                :currentDirectory="displayDirectory"
                :projects="displayProjects"
                :pinnedProjects="pinnedProjects"
                :pinnedSessions="pinnedSessions"
                :sessionsByDirectory="displaySessionsByDirectory"
                :loadingDirectories="loadingDirectories"
                :hasMoreDirectories="hasMoreSessionsByDirectory"
                :loadingMoreDirectories="loadingMoreSessionsByDirectory"
                :canRemoveProject="Boolean(workspaceStore.removeProject)"
                :worktreeProjects="worktreeRail"
                :switchingDirectory="switchingDirectory"
                :pickingDirectory="pickingDirectory"
                :history="displayHistory"
                :activeSessionFile="displaySessionFile"
                :activeSessionName="displaySessionName"
                :parentFile="activeKernel === 'codacli' ? agentState.parentFile : undefined"
                :subAgents="activeKernel === 'codacli' ? agentState.subAgents : []"
                :runningFiles="displayRunningFiles"
                :unreadSessionKeys="unreadSessionKeys"
                :loadingSessions="agentState.loading || agentState.historyLoading"
                :initialized="agentState.initialized"
                showCollapseButton
                @collapse="leftDrawerOpen = false"
                @openSearch="() => { leftDrawerOpen = false; openSearchModal(); }"
                @openSettings="() => { leftDrawerOpen = false; settingsVisible = true; }"
                @pickDirectory="pickProjectDirectory"
                @selectProject="onSelectProjectFromDrawer"
                @removeProject="onRemoveProject"
                @archiveProject="onArchiveProject"
                @reorderProject="onReorderProject"
                @togglePinProject="onTogglePinProject"
                @togglePinSession="onTogglePinSession"
                @newChat="onNewChatFromDrawer"
                @newChatInProject="onNewChatInProjectFromDrawer"
                @refreshSessions="onRefreshSessions"
                @selectSession="onSelectSessionFromDrawer"
                @selectProjectSession="onSelectProjectSessionFromDrawer"
                @expandProjectMore="onExpandProjectMore"
                @renameProjectSession="onRenameProjectSession"
                @archiveProjectSession="onArchiveProjectSession"
                @removeProjectSession="onRemoveProjectSession"
                @openSessionTerminal="onOpenSessionTerminalFromDrawer"
                @closeSessionTerminal="onCloseSessionTerminal" />
            </div>
          </div>
        </transition>
      </template>

      <!-- 中栏与右栏共用一个底板：中栏直接铺在共用底板上，右栏自带圆角分割底板并带轻微明度区隔 -->
      <div class="workspacePlate">
        <!-- 中栏：Harness 核心编程对话舞台（可与右侧检视栏互换，放大态可作为保活抽屉滑出） -->
        <section
          ref="centerDockRef"
          class="centerDockWrap"
          :class="{ dockedRight: !effectiveNarrow && centerRightSwapped && !rightCollapsed && !inspectorMaximized }"
          :style="centerDockStyle"
          :inert="centerDockHidden || undefined"
          :aria-hidden="centerDockHidden || undefined">
        <div class="centerDockInner">
          <header
            class="stageTopBar electrobun-webkit-app-region-drag"
            :class="{ reserveLeft: stageReserveLeft, reserveRight: stageReserveRight }">
            <div class="barLeft">
              <button
                v-if="agentState.parentFile"
                type="button"
                class="barIconBtn"
                aria-label="返回父 Agent"
                title="返回父 Agent"
                @click="agentView?.backToParent?.()">
                <icon-arrow-left :size="16" aria-hidden="true" />
              </button>
              <span
                v-if="!leftSidebarOpen && displayProjectName"
                class="stageProjectPill"
                :title="displayDirectory">
                <icon-folder :size="13" aria-hidden="true" />
                <span>{{ displayProjectName }}</span>
              </span>
              <!-- 镜像标签只留云图标与状态点，主机、远端路径、写入方与同步状态在悬停提示里 -->
              <span
                v-if="currentMirror"
                class="mirrorTag compact"
                role="img"
                :aria-label="currentMirrorTitle"
                :title="currentMirrorTitle">
                <icon-cloud :size="13" aria-hidden="true" />
                <span class="mirrorDot" :data-tone="toneOf(currentDirectory)" aria-hidden="true" />
              </span>
              <!-- 本机 ACP 内核（Antigravity / DeepSeek Harness）且镜像存在待审改动时，在顶栏收为紧凑提示胶囊，点击看说明并直达审阅（A-D9） -->
              <popoverPanel
                v-if="!isGuidePreview && currentDirectory && isAcpKernel(activeKernel) && mirrorPendingCount > 0"
                v-model:visible="mirrorReviewPopoverOpen"
                class="mirrorReviewTrigger electrobun-webkit-app-region-no-drag"
                trigger="click"
                placement="bottom-start"
                :offset="6"
                :width="320"
                panelLabel="待审远端改动提醒">
                <template #reference>
                  <button
                    type="button"
                    class="mirrorReviewPill electrobun-webkit-app-region-no-drag"
                    :aria-label="`当前镜像工作区有 ${mirrorPendingCount} 项待审远端改动；${activeAcpLabel} 不受 Coda 信任门拦截`"
                    :title="`当前镜像工作区有 ${mirrorPendingCount} 项待审远端改动；${activeAcpLabel} 不受 Coda 信任门拦截，点击查看或前往审阅`">
                    <icon-alert-triangle :size="12" aria-hidden="true" />
                    <span class="mirrorReviewLabel">待审</span>
                    <span class="tabularNums">{{ mirrorPendingCount }}</span>
                  </button>
                </template>
                <div class="mirrorReviewPopover">
                  <div class="mirrorReviewHead">
                    <icon-alert-triangle class="mirrorReviewIcon" :size="15" aria-hidden="true" />
                    <span>待审远端改动</span>
                    <span class="mirrorReviewCount tabularNums">{{ mirrorPendingCount }} 项</span>
                  </div>
                  <p class="mirrorReviewDesc">
                    远端改动命中了可执行配置或 Agent 指令文件清单。{{ activeAcpLabel }}（{{ activeAcpStore?.vendor }}）在独立子进程中执行本地命令并读取工作区指令，不受 Coda 信任门拦截；建议先审阅确认{{ activeAcpStore?.vendor === "agy" && !acpStore.status.value?.sandbox ? "，或为 agy 开启终端沙盒" : "" }}。
                  </p>
                  <div class="mirrorReviewActions">
                    <actionButton variant="ink" size="small" @click="openMirrorReview">前往审阅</actionButton>
                    <actionButton variant="ghost" size="small" @click="mirrorReviewPopoverOpen = false">知道了</actionButton>
                  </div>
                </div>
              </popoverPanel>
              <sessionServices
                v-if="activeKernel === 'codacli' && !isGuidePreview && currentDirectory"
                :directory="currentDirectory"
                :sessionFile="agentState.parentFile || agentState.sessionFile"
                :busy="Boolean(agentState.sessionFile && agentState.runningFiles.includes(agentState.sessionFile))" />
              <textInput
                v-if="editingTitle && !agentState.parentFile"
                ref="titleInputRef"
                v-model="titleDraft"
                class="stageTitleInput"
                size="small"
                :maxlength="80"
                aria-label="对话名称"
                @keydown.enter="commitTitleEdit"
                @keydown.esc.prevent="editingTitle = false"
                @blur="commitTitleEdit" />
              <span
                v-else
                class="stageTitle electrobun-webkit-app-region-no-drag"
                :class="{ editable: Boolean(activeKernel === 'codacli' && agentState.sessionFile && !agentState.parentFile && currentDirectory) }"
                :title="displaySessionName"
                :tabindex="activeKernel === 'codacli' && agentState.sessionFile && !agentState.parentFile && currentDirectory ? 0 : -1"
                @dblclick="startTitleEdit"
                @keydown.enter.prevent="startTitleEdit">
                {{ displaySessionName || "新对话" }}
              </span>
            </div>

            <div class="barRight">
              <popoverPanel
                v-if="agentState.subAgents.length"
                v-model:visible="subAgentsVisible"
                trigger="click"
                placement="bottom-end"
                :width="320"
                panelLabel="子 Agent">
                <template #reference>
                  <button
                    type="button"
                    class="barPillBtn"
                    :aria-label="`子 Agent，共 ${agentState.subAgents.length} 个`"
                    title="子 Agent">
                    <icon-users-group :size="14" aria-hidden="true" />
                    <span class="tabularNums">{{ agentState.subAgents.length }}</span>
                  </button>
                </template>
                <div class="subAgentPopover">
                  <div class="subAgentHead">子 Agent <span class="tabularNums">{{ agentState.subAgents.length }}</span></div>
                  <ul class="subAgentPopList">
                    <li v-for="sub in agentState.subAgents" :key="sub.file">
                      <button
                        type="button"
                        class="subAgentPopItem"
                        :class="{ selected: sub.file === agentState.sessionFile }"
                        @click="selectSubAgentFromPopover(sub.file)">
                        <span class="subPopDot" :data-status="sub.status" aria-hidden="true" />
                        <span class="subPopInfo">
                          <span class="subPopNameRow">
                            <span class="subPopName" :title="sub.name">{{ sub.name }}</span>
                            <span v-if="sub.context === 'fork'" class="subPopForkTag" :title="forkSourceTitle(sub)">分叉</span>
                          </span>
                          <span v-if="sub.context === 'fork' && sub.forkedFrom" class="subPopForkSource" :title="forkSourceTitle(sub)">分叉自 {{ formatForkSource(sub.forkedFrom) }}</span>
                          <span v-if="sub.result || sub.task" class="subPopSummary">{{ sub.result || sub.task }}</span>
                        </span>
                        <icon-check v-if="sub.file === agentState.sessionFile" :size="14" class="subPopCheck" aria-hidden="true" />
                      </button>
                    </li>
                  </ul>
                </div>
              </popoverPanel>

              <button
                v-if="reconnectTarget"
                type="button"
                class="reconnectCapsule"
                :aria-label="`连接 ${reconnectTarget.hostAlias}`"
                :title="`${reconnectTarget.hostAlias} 未连接，连上后才能检测和同步两端改动；点击连接（停止过的同步保持停止）`"
                @click="reconnectMirror(reconnectTarget.binding.hostId)">
                <icon-plug-connected :size="13" aria-hidden="true" />
                <!-- 主机名已在左侧镜像标签里，这里不再重复，免得顶栏变窄时挤到左侧上面 -->
                <span>连接主机</span>
              </button>

              <!-- 会话面板顶栏内核滑块切换（Coda 文字，其余内核只显示标志；Antigravity 段常驻，支持本机 ACP 与远程 TUI 切换，远程 Claude Code 段常驻），
                   置于分支选择旁并保持同等胶囊尺度（harnessTermViewDesign §6.1） -->
              <div
                v-if="!isGuidePreview && currentDirectory && !agentState.parentFile"
                ref="kernelSwitchRef"
                class="kernelSwitcher"
                :class="{ ready: kernelThumbReady }"
                role="group"
                aria-label="选择会话内核">
                <span
                  v-if="kernelThumbReady"
                  class="kernelSwitchThumb"
                  :style="kernelThumbStyle"
                  aria-hidden="true" />
                <button
                  ref="codaSwitchBtnRef"
                  type="button"
                  class="kernelSwitchBtn"
                  :class="{ active: activeKernel === 'codacli' }"
                  :aria-pressed="activeKernel === 'codacli'"
                  :title="kernelSwitchTitle('codacli')"
                  @click="selectKernel('codacli')">
                  Coda
                </button>
                <button
                  ref="agySwitchBtnRef"
                  type="button"
                  class="kernelSwitchBtn logo"
                  :class="{ active: activeKernel === 'acp:agy' || activeKernel === 'tui:agy' }"
                  :aria-pressed="activeKernel === 'acp:agy' || activeKernel === 'tui:agy'"
                  aria-label="Antigravity"
                  :title="kernelSwitchTitle(activeKernel === 'acp:agy' || activeKernel === 'tui:agy' ? activeKernel : agySwitchTarget)"
                  @click="selectAgyKernel()">
                  <img :src="antigravityLogo" class="kernelLogo" alt="" aria-hidden="true" />
                  <span
                    v-if="acpAuthRequired && (activeKernel === 'acp:agy' || agySwitchTarget === 'acp:agy')"
                    class="kernelWarnDot"
                    title="尚未登录官方 Antigravity 账号"
                    aria-hidden="true" />
                </button>
                <button
                  ref="ccSwitchBtnRef"
                  type="button"
                  class="kernelSwitchBtn logo"
                  :class="{ active: activeKernel === 'tui:claudeCode' }"
                  :aria-pressed="activeKernel === 'tui:claudeCode'"
                  aria-label="Claude Code"
                  :title="kernelSwitchTitle('tui:claudeCode')"
                  @click="selectKernel('tui:claudeCode')">
                  <img :src="claudeCodeLogo" class="kernelLogo" alt="" aria-hidden="true" />
                </button>
                <!-- DeepSeek Harness 段：本机探测到 dsh 才出现（探测只读状态，不拉起进程） -->
                <button
                  v-if="dshKernelVisible"
                  ref="dshSwitchBtnRef"
                  type="button"
                  class="kernelSwitchBtn logo"
                  :class="{ active: activeKernel === 'acp:dsh' }"
                  :aria-pressed="activeKernel === 'acp:dsh'"
                  aria-label="DeepSeek Harness"
                  :title="kernelSwitchTitle('acp:dsh')"
                  @click="selectKernel('acp:dsh')">
                  <img :src="deepseekLogo" class="kernelLogo" alt="" aria-hidden="true" />
                  <span
                    v-if="dshStore.versionBlocked.value"
                    class="kernelWarnDot"
                    title="本机 DeepSeek Harness 的版本暂未经 Coda 验证"
                    aria-hidden="true" />
                </button>
                <!-- 本机 Codex 段：本机探测到 codex 才出现（探测只读状态，不拉起进程） -->
                <button
                  v-if="codexKernelVisible"
                  ref="codexSwitchBtnRef"
                  type="button"
                  class="kernelSwitchBtn logo"
                  :class="{ active: activeKernel === 'acp:codex' }"
                  :aria-pressed="activeKernel === 'acp:codex'"
                  aria-label="Codex"
                  :title="kernelSwitchTitle('acp:codex')"
                  @click="selectKernel('acp:codex')">
                  <img :src="codexLogo" class="kernelLogo monochrome" alt="" aria-hidden="true" />
                  <span
                    v-if="codexAuthRequired"
                    class="kernelWarnDot"
                    title="尚未登录本机 Codex 账号（也可使用 Coda 模型）"
                    aria-hidden="true" />
                </button>
              </div>

              <!-- 外部内核账号额度胶囊（本机 Antigravity / Codex、远程 Antigravity、远程 Claude Code） -->
              <accountQuotaPopover
                v-if="!isGuidePreview && currentDirectory && !agentState.parentFile && activeQuotaKernel"
                :kernel="activeQuotaKernel"
                :acpAvailable="activeQuotaAcpAvailable"
                :acpAuthRequired="activeQuotaAcpAuthRequired"
                :acpTier="activeQuotaAcpTier"
                :hostId="activeQuotaHostId"
                :hostAlias="activeQuotaHostAlias"
                :hostConnected="activeQuotaHostConnected"
                :terminalId="activeQuotaTerminalId"
                :activeModel="activeQuotaModel"
                :ccStore="ccStore" />

              <gitBranchPicker
                v-if="gitSummary.isRepo"
                :directory="displayDirectory"
                :branch="gitSummary.branch || 'HEAD'"
                :changedCount="gitSummary.changedCount"
                variant="stage"
                placement="bottom-end"
                showDiffLink
                :isGuidePreview="isGuidePreview && !currentDirectory"
                :beforeCheckout="beforeBranchCheckout"
                @switched="onBranchSwitched"
                @openDiff="openGitInspector" />

              <!-- 远程面快捷切换：未在远程面时一键打开远程面，已在远程面时再点切回本地检视面；右栏收放统一交由最右侧固定按钮 -->
              <button
                v-if="!isGuidePreview"
                type="button"
                class="barIconBtn remoteToggle"
                :class="{ active: remoteFaceOpen }"
                :aria-label="remoteFaceOpen ? '切回本地检视（文件、变更与记忆）' : `远程终端（VPS），已连接 ${remoteSession.connectedCount.value} 台`"
                :aria-pressed="remoteFaceOpen"
                :title="remoteFaceOpen ? '切回本地检视（文件、变更与记忆）' : '远程终端（VPS）'"
                @click="toggleRemoteInspector">
                <icon-server :size="16" aria-hidden="true" />
                <span v-if="remoteSession.connectedCount.value" class="remoteCount" aria-hidden="true">{{ remoteSession.connectedCount.value }}</span>
                <span v-if="overallTone" class="mirrorDot overall" :data-tone="overallTone" aria-hidden="true" />
              </button>
            </div>
          </header>

          <div class="stageMain">
            <div v-if="currentDirectory" ref="piStageRef" class="piStage">
              <agent
                ref="agentView"
                v-show="activeKernel === 'codacli'"
                v-model="agentVisible"
                hideMenu
                @stateChange="onAgentStateChange"
                @turnSettled="onAgentTurnSettled" />
              <acpConversation
                v-if="activeAcpStore"
                :key="activeAcpStore.vendor"
                ref="acpViewRef"
                :directory="currentDirectory"
                :store="activeAcpStore"
                :slashActions="sessionSlashActions"
                @openFile="onOpenFileFromAcp"
                @openSettings="openSettingsPanel"
                @switchToCoda="selectKernel('codacli')"
                @switchToRemoteAgy="selectKernel('tui:agy', true)" />
              <ccConversation
                v-if="isRemoteTuiKernel(activeKernel)"
                ref="ccViewRef"
                :directory="currentDirectory"
                :store="ccStore"
                :adapter="activeKernel === 'tui:agy' ? 'agy' : 'claudeCode'"
                :localAgyAvailable="acpKernelAvailable"
                @openTerminal="openCcTerminal"
                @openRemote="openRemoteForCc"
                @switchToLocalAgy="selectKernel('acp:agy', true)"
                @draftHostChange="ccDraftHostId = $event" />
              <selectionQuoteMenu
                :root="piStageRef"
                :active="pageVisible && !centerDockHidden && !leftDrawerOpen && !rightDrawerOpen && !searchModalVisible && !settingsVisible && Boolean(currentDirectory)"
                :contextKey="quoteContextKey"
                @quote="onQuoteReply" />
            </div>

            <!-- 无工程且处于新手引导预览时的中栏只读示例 -->
            <div v-else class="harnessPreviewStage" aria-hidden="true">
              <div class="previewTimelineRail">
                <div class="previewStep">
                  <span class="stepDot" />
                  <span>读取 <code>routes/mod.rs</code></span>
                  <em>0.08s</em>
                </div>
                <div class="previewStep">
                  <span class="stepDot" />
                  <span>编辑 <code>routes/fetchModels.rs</code>（+38 / -6）</span>
                  <em>0.24s</em>
                </div>
                <div class="previewStep">
                  <span class="stepDot okDot" />
                  <span>执行 <code>cargo check --locked -p coda-runtime</code></span>
                  <em>1.82s</em>
                </div>
              </div>

              <div class="previewDiffCard">
                <div class="previewDiffHead">
                  <span>crates/codaRuntime/src/routes/fetchModels.rs</span>
                  <span class="diffStat"><em class="addCount">+38</em> <em class="delCount">-6</em></span>
                </div>
                <div class="previewDiffBody">
                  <div class="diffLine"><span>42</span><code>let inferred = compat::resolve(id);</code></div>
                  <div class="diffLine delLine"><span>43</span><code>- out.push(json!({ "id": id }));</code></div>
                  <div class="diffLine addLine"><span>43</span><code>+ if let Some(cw) = compat::contextWindow(entry) {</code></div>
                  <div class="diffLine addLine"><span>44</span><code>+   model.insert("contextWindow".into(), json!(cw));</code></div>
                  <div class="diffLine addLine"><span>45</span><code>+ }</code></div>
                </div>
              </div>

              <div class="previewTerminal">
                <div class="termCmd"><code>$ cargo check --locked -p coda-runtime</code></div>
                <div class="termPass">Finished `dev` profile in 1.82s · exit code 0</div>
              </div>
            </div>
          </div>
        </div>
        </section>

        <!-- 桌面停靠右栏（位于共用底板内，自带圆角分割底板；跨 1100px 断点与窄屏抽屉共保活同一检视实例） -->
        <div
          v-show="!effectiveNarrow"
          class="columnResizer right"
          :class="{ active: resizingSide === 'right', isCollapsed: rightResizerHidden }"
          role="separator"
          aria-orientation="vertical"
          :aria-label="centerRightSwapped ? '调整右侧对话栏宽度（双击恢复默认）' : '调整右侧检视栏宽度（双击恢复默认）'"
          :aria-valuemin="minRightSlotWidth"
          :aria-valuemax="maxRightWidth"
          :aria-valuenow="effectiveColumnWidths.right"
          :aria-hidden="rightResizerHidden || undefined"
          :tabindex="rightResizerHidden ? -1 : 0"
          :title="centerRightSwapped ? '拖拽调整右侧对话栏宽度，双击恢复默认' : '拖拽调整右栏宽度，双击恢复默认'"
          @pointerdown="onResizerPointerDown('right', $event)"
          @pointermove="onResizerPointerMove"
          @pointerup="finishResize"
          @pointercancel="finishResize"
          @lostpointercapture="finishResize()"
          @dblclick="resetColumnWidth('right')"
          @keydown="onResizerKeydown('right', $event)" />
        <div
          v-show="!effectiveNarrow"
          ref="rightDockRef"
          class="rightDockWrap"
          :class="{ isCollapsed: rightDockHidden }"
          :style="rightDockStyle"
          :inert="rightDockHidden || undefined"
          :aria-hidden="rightDockHidden || undefined">
          <div class="dockInner rightSplitPlate" :style="rightDockInnerStyle">
            <Teleport defer :to="narrowDrawerSlotRef" :disabled="!effectiveNarrow || !narrowDrawerSlotRef">
              <harnessInspectorPanel
                ref="rightInspectorRef"
                v-model:activeTab="inspectorTab"
                v-model:browserSessionId="browserTabSessionId"
                :directory="displayDirectory"
                :browserTabOpen="browserTabOpen"
                :browserActive="pageVisible && (effectiveNarrow ? rightDrawerOpen : !rightDockHidden)"
                :browserAttention="browserAttention"
                :browserControl="browserControl"
                :browserRunning="browserRunning"
                :canSwap="!effectiveNarrow"
                :swapped="!effectiveNarrow && centerRightSwapped"
                :canMaximize="!effectiveNarrow"
                :maximized="!effectiveNarrow && inspectorMaximized"
                :chatDrawerOpen="!effectiveNarrow && maximizedChatOpen"
                :streaming="isAnySessionRunning"
                :reserveLeft="inspectorReserveLeft"
                :reserveRight="inspectorReserveRight"
                :isGuidePreview="isGuidePreview && !currentDirectory"
                :closable="effectiveNarrow"
                :panelOpen="rightSidebarOpen"
                :beforeCheckout="beforeBranchCheckout"
                :windowDrag="!effectiveNarrow"
                @closeBrowserTab="closeBrowserTab"
                @collapse="collapseRight"
                @toggleSwap="toggleCenterRightSwap"
                @toggleMaximize="toggleInspectorMaximize"
                @toggleChatDrawer="maximizedChatOpen = !maximizedChatOpen"
                @gitSummary="onGitSummary" />
            </Teleport>
          </div>
        </div>
      </div>

      <!-- 窄屏右侧抽屉（常驻挂载以保留 Teleport 目标节点，收起时不卸载面板） -->
      <transition name="harnessDrawerRight">
        <div
          v-show="effectiveNarrow && rightDrawerOpen"
          class="drawerBackdrop right"
          role="presentation"
          @click.self="void closeRightDrawer()">
          <div ref="narrowDrawerSlotRef" class="drawerSheet right" role="dialog" aria-label="代码文件与变更检视抽屉" />
        </div>
      </transition>
    </div>

    <!-- 空态：尚未打开任何工程文件夹。左侧是顶栏 + 居中引导，右侧是与工作区右栏同形制的远程侧边栏卡片（同一套外边距） -->
    <div v-else class="piEmptyShell">
      <div class="emptyMain">
        <header class="emptyHeader electrobun-webkit-app-region-drag">
          <div class="emptyHeaderLeft">
            <button
              v-if="!isStandaloneApp"
              class="exitHomeButton"
              type="button"
              aria-label="退出 Coda Harness"
              title="退出 Coda Harness"
              @click="exitPage">
              <icon-arrow-left :size="14" aria-hidden="true" />
              <span>退出 Harness</span>
            </button>
            <div v-else class="standaloneBrand">
              <component :is="harnessMark" v-if="harnessMark" :size="20" />
              <svg v-else class="harnessMarkFallback" style="--markSize: 20px" viewBox="0 0 24 24" aria-hidden="true">
                <rect class="markTile" x="1" y="1" width="22" height="22" rx="6.5" />
                <line class="markSlash" x1="6" y1="17.5" x2="9.25" y2="6.5" />
                <line class="markSlash" x1="10.25" y1="17.5" x2="13.5" y2="6.5" />
                <rect class="markCursor" x="14.25" y="14.25" width="4.75" height="4.25" rx="1.4" />
              </svg>
              <span class="standaloneTitle">Coda Harness</span>
            </div>
          </div>
          <div class="emptyHeaderRight">
            <button
              class="iconActionButton remoteToggle"
              :class="{ active: emptyRemoteOpen }"
              type="button"
              :aria-label="`远程终端（VPS），已连接 ${remoteSession.connectedCount.value} 台`"
              :aria-pressed="emptyRemoteOpen"
              title="远程终端（VPS）"
              @click="toggleEmptyRemote">
              <icon-server :size="16" aria-hidden="true" />
              <span v-if="remoteSession.connectedCount.value" class="remoteCount" aria-hidden="true">{{ remoteSession.connectedCount.value }}</span>
              <span v-if="overallTone" class="mirrorDot overall" :data-tone="overallTone" aria-hidden="true" />
            </button>
            <button
              class="iconActionButton"
              type="button"
              :disabled="pickingDirectory"
              aria-label="打开项目文件夹"
              title="打开项目文件夹"
              @click="pickProjectDirectory">
              <icon-folder-plus :size="16" aria-hidden="true" />
            </button>
            <button
              class="iconActionButton"
              type="button"
              aria-label="设置"
              title="设置"
              @click="settingsVisible = true">
              <icon-settings :size="16" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div class="piEmpty">
          <div class="emptyColumn">
            <div class="emptyIntro">
              <component :is="harnessMark" v-if="harnessMark" :size="48" />
              <svg v-else class="harnessMarkFallback" style="--markSize: 48px" viewBox="0 0 24 24" aria-hidden="true">
                <rect class="markTile" x="1" y="1" width="22" height="22" rx="6.5" />
                <line class="markSlash" x1="6" y1="17.5" x2="9.25" y2="6.5" />
                <line class="markSlash" x1="10.25" y1="17.5" x2="13.5" y2="6.5" />
                <rect class="markCursor" x="14.25" y="14.25" width="4.75" height="4.25" rx="1.4" />
              </svg>
              <h1 class="emptyTitle">Coda Harness</h1>
              <p class="emptySubtitle">打开本地项目文件夹，在三栏编程工作台里对话、审阅 Git Diff 并直接编辑代码</p>
            </div>
            <actionButton
              variant="ink"
              size="medium"
              compactTouch
              :loading="pickingDirectory"
              @click="pickProjectDirectory">
              <icon-folder-open v-if="!pickingDirectory" :size="14" aria-hidden="true" />
              <span>打开项目文件夹</span>
            </actionButton>
            <actionButton
              variant="secondary"
              size="medium"
              compactTouch
              @click="openRemoteAdd">
              <icon-server :size="14" aria-hidden="true" />
              <span>连接远程 VPS</span>
            </actionButton>
            <section v-if="projectList.length" class="recentSection" aria-label="最近工程">
              <span class="recentLabel">最近工程</span>
              <div class="recentList" @pointerleave="activeRecentDirectory = null">
                <button
                  v-for="item in projectList"
                  :key="item.directory"
                  type="button"
                  class="recentItem"
                  :class="{ isActive: activeRecentDirectory === item.directory }"
                  :disabled="switchingDirectory"
                  :title="item.directory"
                  @pointerenter="activeRecentDirectory = item.directory"
                  @focus="activeRecentDirectory = item.directory"
                  @blur="clearActiveRecent(item.directory)"
                  @click="activateDirectory(item.directory)">
                  <span class="recentName">{{ item.name }}</span>
                  <span
                    v-if="mirrorOf(item.directory)"
                    class="mirrorTag"
                    :title="`镜像自 ${mirrorOf(item.directory)?.hostAlias}：${mirrorOf(item.directory)?.binding.remotePath}`">
                    <icon-cloud :size="12" aria-hidden="true" />
                    <span class="mirrorHost">{{ mirrorOf(item.directory)?.hostAlias }}</span>
                    <span class="mirrorDot" :data-tone="toneOf(item.directory)" :title="toneText(item.directory)" aria-hidden="true" />
                  </span>
                  <span class="recentPath" dir="ltr">{{ formatShortPath(item.directory) }}</span>
                </button>
              </div>
            </section>
          </div>
        </div>
      </div>
      <rightSidebar
        v-if="emptyRemoteOpen && !effectiveNarrow"
        v-model:view="emptyRemoteTab"
        windowDrag
        @close="emptyRemoteOpen = false" />
    </div>

    <component
      :is="modalDialog"
      v-if="!hasWorkspace && emptyRemoteOpen && effectiveNarrow"
      :modelValue="true"
      class="workDialog harnessRemoteDialog"
      width="540px"
      alignCenter
      @update:modelValue="(val: boolean) => { if (!val) emptyRemoteOpen = false; }">
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-server :size="16" aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">{{ emptyRemoteTab === "files" ? "远端文件（VPS）" : "远程终端（VPS）" }}</span>
      </template>
      <div class="harnessRemoteDialogBody">
        <rightSidebar v-model:view="emptyRemoteTab" floating />
      </div>
    </component>

    <workspacePicker ref="directoryPickerRef" hideTrigger />
    <archiveDialog @archived="onWorktreeArchived" />
    <approvalStack v-if="!isGuidePreview" />
    <harnessSearchModal
      ref="searchModalRef"
      v-model="searchModalVisible"
      :projects="displayProjects"
      :currentDirectory="displayDirectory"
      :sessionsByDirectory="displaySessionsByDirectory"
      :pinnedSessions="pinnedSessions"
      :activeSessionFile="displaySessionFile"
      :isGuidePreview="isGuidePreview && !currentDirectory"
      :actions="availableActions"
      :leftCollapsed="!leftSidebarOpen"
      :rightCollapsed="!rightSidebarOpen"
      :inspectorMaximized="!effectiveNarrow && inspectorMaximized"
      :centerRightSwapped="centerRightSwapped"
      :effectiveNarrow="effectiveNarrow"
      @selectSession="onSelectProjectSession"
      @selectProject="selectProjectDirectory"
      @openFile="onOpenFileFromSearch"
      @runCommand="onSearchCommand" />
    <settings v-if="pageVisible" v-model="settingsVisible" :panel="settingsPanel" />
  </main>
</template>

<script setup lang="ts">
import { computed, getCurrentInstance, nextTick, onBeforeUnmount, onMounted, provide, reactive, ref, toRef, watch } from "vue";
import { onBeforeRouteLeave, useRoute } from "vue-router";
import axios from "axios";
import {
  IconAlertTriangle,
  IconArrowLeft,
  IconCheck,
  IconCloud,
  IconFolder,
  IconFolderOpen,
  IconFolderPlus,
  IconLayoutSidebar,
  IconLayoutSidebarRight,
  IconPlugConnected,
  IconServer,
  IconSettings,
  IconUsersGroup,
} from "@tabler/icons-vue";
import { clamp, formatShortPath, projectBaseName } from "./format";
import {
  useHost,
  type AgentHandle,
  type HarnessAgentHistory,
  type HarnessAgentState,
  type HarnessProject,
  type HarnessPulseTarget,
  type HarnessQuoteItem,
  type WorkspacePickerHandle,
} from "./host";
import type { AgentSubAgent } from "@coda/contracts/agent/types";
import type { AcpVendor, HarnessKernelId } from "@coda/contracts/harnessAcp";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";
import acpConversation from "./acp/acpConversation.vue";
import {
  acpVendorLabels,
  acpVendorOfKernel,
  createAcpSessionStore,
  isAcpFileKey,
  isAcpKernel,
  parseAcpFileKey,
  type AcpSessionStore,
} from "./acp/acpSession";
import antigravityLogo from "./acp/antigravityLogo.svg";
import codexLogo from "./acp/codexLogo.svg";
import deepseekLogo from "./acp/deepseekLogo.svg";
import ccConversation from "./cc/ccConversation.vue";
import {
  createCcStore,
  parseTuiFileKey,
  sessionAdapter,
  tuiFileKey,
  type BoundWorkspaceEntry,
  type RemoteHistoryTarget,
} from "./cc/ccSession";
import claudeCodeLogo from "./cc/claudeCodeLogo.svg";
import harnessLeftRail from "./leftRail/harnessLeftRail.vue";
import harnessSearchModal from "./harnessSearchModal.vue";
import { availableSlashActions, type HarnessCommandId } from "./slashActions";
import { installScrollReveal } from "./scrollReveal";
import sessionServices from "./sessionServices.vue";
import rightSidebar from "./remote/rightSidebar.vue";
import { closeTerminal, errorMessage as remoteErrorMessage } from "./remote/remoteApi";
import { createRemoteSession, remoteSessionKey, type RemotePanelView } from "./remote/remoteSession";
import archiveDialog from "./remote/sync/archiveDialog.vue";
import approvalStack from "./remote/toolkit/approvalStack.vue";
import { listToolkitGrants } from "./remote/toolkit/toolkitApi";
import { normalizePath, samePath, stateLabel, syncTone, type SyncTone } from "./remote/sync/syncFormat";
import { useWorktreeGroups } from "./remote/sync/worktreeGroups";
import { useSyncStore } from "./remote/sync/syncStore";
import { useLinkStore } from "./remote/link/linkStore";
import harnessInspectorPanel, { type HarnessInspectorTab } from "./rightInspector/harnessInspectorPanel.vue";
import accountQuotaPopover from "./quota/accountQuotaPopover.vue";
import selectionQuoteMenu from "./rows/selectionQuoteMenu.vue";
import { formatQuotedPrompt } from "./rows/quoteReply";
import gitBranchPicker from "./rightInspector/gitBranchPicker.vue";
import type { GitSummary } from "./rightInspector/gitDiffInspector.vue";
import { fetchGitStatus, isAbortError } from "./gitApi";

const {
  remote,
  browser: browserBridge,
  workspace: workspaceStore,
  pendingDirectory,
  pendingPulseTarget,
  pendingNewsDraft,
  useWorkspaceFiles,
  leaseClientId,
  hasInsetTitlebar,
  isStandaloneApp = false,
  narrowScreen,
  pane,
  appMode,
  useMenuCommand,
  appShortcutHint,
  agentScopeKey,
  toast,
  confirmDialog,
  exitHarness,
  staysInBackground,
  registerLeaveGuard,
  components: { agent, settings, actionButton, modalDialog, popoverPanel, textInput, workspacePicker, harnessMark },
} = useHost();

// ACT: 复用宿主的内置 Agent 组件；同一会话被其他页面同时打开时，由服务端会话锁保证不并发写入。
const hasRouter = Boolean(getCurrentInstance()?.appContext.config.globalProperties.$router);
const route = hasRouter ? useRoute() : undefined;
const isGuidePreview = computed(() => route?.query.guidePreview === "1");

const previewProjects = [
  { name: "coda-runtime", directory: "~/Code/coda/crates/codaRuntime" },
  { name: "design-tokens", directory: "~/Code/coda/packages/tokens" },
  { name: "worker-collab", directory: "~/Code/coda/apps/workspace" },
];
const previewHistory: HarnessAgentHistory[] = [
  { file: "preview-1.jsonl", name: "修复模型上下文窗口推断", modified: new Date(Date.now() - 180_000).toISOString(), messageCount: 6 },
  { file: "preview-2.jsonl", name: "梳理三栏代码与 Diff 检视", modified: new Date(Date.now() - 3_600_000).toISOString(), messageCount: 4 },
];

const projectOrderStorageKey = "coda.harness.projectOrder";
const pinnedProjectsStorageKey = "coda.harness.pinnedProjects";
const pinnedSessionsStorageKey = "coda.harness.pinnedSessions";
const archivedSessionsStorageKey = "coda.harness.archivedSessions";

function loadSavedStringArray(key: string): string[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === "string" && item.length > 0) : [];
  } catch {
    return [];
  }
}

function saveStringArray(key: string, values: readonly string[]) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(key, JSON.stringify(values));
  } catch { /* 忽略存储异常 */ }
}

function loadSavedStringMap(key: string): Record<string, string[]> {
  if (typeof localStorage === "undefined") return {};
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const clean: Record<string, string[]> = {};
    for (const [dir, list] of Object.entries(parsed)) {
      if (typeof dir === "string" && Array.isArray(list)) {
        const files = list.filter((item): item is string => typeof item === "string" && item.length > 0);
        if (files.length) clean[dir] = files;
      }
    }
    return clean;
  } catch {
    return {};
  }
}

function saveStringMap(key: string, map: Record<string, string[]>) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(key, JSON.stringify(map));
  } catch { /* 忽略存储异常 */ }
}

const projectList = toRef(workspaceStore, "projectList");
const stableProjectOrder = ref<string[]>(loadSavedStringArray(projectOrderStorageKey));
const pinnedProjects = ref<string[]>(loadSavedStringArray(pinnedProjectsStorageKey));
const pinnedSessions = ref<Record<string, string[]>>(loadSavedStringMap(pinnedSessionsStorageKey));
const archivedExternalSessions = ref<Record<string, string[]>>(loadSavedStringMap(archivedSessionsStorageKey));
const archiveToasts = new Map<string, { close(): void }>();
const sessionsByDirectory = reactive<Record<string, HarnessAgentHistory[]>>({});
const loadingDirectories = reactive<Record<string, boolean>>({});
const sessionLoadSeq = new Map<string, number>();

type PendingProjectAction =
  | { kind: "select"; directory: string; file: string }
  | { kind: "newChat"; directory: string };
const pendingProjectAction = ref<PendingProjectAction | null>(null);

function consumePendingDirectory(): string {
  if (!pendingDirectory?.value) return "";
  const dir = pendingDirectory.value;
  pendingDirectory.value = undefined;
  return dir;
}

const initialPendingDirectory = consumePendingDirectory();
const currentDirectory = ref(initialPendingDirectory || workspaceStore.project?.directory || projectList.value[0]?.directory || "");

watch(
  [projectList, currentDirectory],
  () => {
    const present = new Set<string>();
    const incoming: string[] = [];
    for (const item of projectList.value) {
      if (!present.has(item.directory)) {
        present.add(item.directory);
        incoming.push(item.directory);
      }
    }
    if (currentDirectory.value && !present.has(currentDirectory.value)) {
      present.add(currentDirectory.value);
      incoming.push(currentDirectory.value);
    }
    // 已有工程严格保持原有视觉顺序，切换项目不重排；新添加工程追加到末尾。
    const nextOrder = stableProjectOrder.value.filter(dir => present.has(dir));
    const existing = new Set(nextOrder);
    for (const dir of incoming) {
      if (!existing.has(dir)) {
        nextOrder.push(dir);
        existing.add(dir);
      }
    }
    const changed = nextOrder.length !== stableProjectOrder.value.length
      || nextOrder.some((dir, idx) => dir !== stableProjectOrder.value[idx]);
    if (changed) {
      stableProjectOrder.value = nextOrder;
      saveStringArray(projectOrderStorageKey, nextOrder);
    }
    const nextPinned = pinnedProjects.value.filter(dir => present.has(dir));
    if (nextPinned.length !== pinnedProjects.value.length) {
      pinnedProjects.value = nextPinned;
      saveStringArray(pinnedProjectsStorageKey, nextPinned);
    }
  },
  { immediate: true, deep: true },
);

const worktreeGroups = useWorktreeGroups();
const displayProjects = computed<readonly HarnessProject[]>(() => {
  if (!projectList.value.length && !currentDirectory.value) {
    return isGuidePreview.value ? [...previewProjects] : [];
  }
  const byDir = new Map<string, HarnessProject>();
  for (const item of projectList.value) {
    byDir.set(item.directory, item);
  }
  if (currentDirectory.value && !byDir.has(currentDirectory.value)) {
    byDir.set(currentDirectory.value, {
      directory: currentDirectory.value,
      name: projectBaseName(currentDirectory.value),
    });
  }
  const ordered: HarnessProject[] = [];
  const seen = new Set<string>();
  for (const dir of stableProjectOrder.value) {
    const item = byDir.get(dir);
    if (item && !seen.has(dir)) {
      ordered.push(item);
      seen.add(dir);
    }
  }
  for (const item of byDir.values()) {
    if (!seen.has(item.directory)) {
      ordered.push(item);
      seen.add(item.directory);
    }
  }
  const pinnedSet = new Set(pinnedProjects.value);
  const sorted = pinnedSet.size
    ? [...ordered.filter(item => pinnedSet.has(item.directory)), ...ordered.filter(item => !pinnedSet.has(item.directory))]
    : ordered;
  return worktreeGroups.group(sorted);
});

// 工作树工程（设计 §3.4）：左栏把工作树工程缩进排在主工程之后，并标出分支。
const worktreeRail = computed(() => worktreeGroups.railMarks(displayProjects.value));

const piStageRef = ref<HTMLElement>();
const activeKernel = ref<HarnessKernelId>("codacli");
const preferredAgyKernel = ref<"acp:agy" | "tui:agy" | null>(null);
const isRemoteTuiKernel = (kernel: HarnessKernelId) => kernel === "tui:claudeCode" || kernel === "tui:agy";
const acpViewRef = ref<{
  focusInput?: () => void;
  fillPrompt?: (prompt: string, options?: { append?: boolean }) => boolean;
  addQuote?: (quote: HarnessQuoteItem) => boolean;
  scrollToBottom?: () => void;
}>();
const ccViewRef = ref<{
  hasDraft: () => boolean;
  draftRevision?: symbol;
  focusInput?: () => void;
  fillPrompt?: (prompt: string, options?: { append?: boolean }) => boolean;
  addQuote?: (quote: HarnessQuoteItem) => boolean;
  scrollToBottom?: () => void;
}>();
const quoteContextKey = computed(() => `${currentDirectory.value}\0${activeKernel.value}\0${displaySessionFile.value}`);

async function onQuoteReply(quote: HarnessQuoteItem, done?: (accepted: boolean) => void) {
  let accepted = false;
  try {
    if (isAcpKernel(activeKernel.value)) {
      if (acpViewRef.value?.addQuote) accepted = acpViewRef.value.addQuote(quote);
      else toast.warning(`当前 ${activeAcpLabel.value} 会话尚未就绪，请稍后再试`);
      return;
    }
    if (isRemoteTuiKernel(activeKernel.value)) {
      if (ccViewRef.value?.addQuote) accepted = ccViewRef.value.addQuote(quote);
      else toast.warning("当前远程会话正在启动中，请稍后再试");
      return;
    }
    if (agentView.value?.addQuote) {
      accepted = Boolean(await agentView.value.addQuote(quote));
      if (!accepted && (agentState.loading || agentState.historyLoading || !agentState.initialized)) {
        toast.warning("当前会话尚未就绪，请稍后再试");
      }
      return;
    }
    // 兼容旧版宿主：尚无 addQuote 时退回预填 Markdown 引用块。
    const fallback = `${formatQuotedPrompt("", [quote])}\n\n`;
    accepted = Boolean(await agentView.value?.fillPrompt?.(fallback, { append: true }));
    if (!accepted) {
      toast.warning("当前会话暂不可引用回复，请稍后再试");
    }
  } finally {
    done?.(accepted);
  }
}
const kernelSwitchRef = ref<HTMLElement>();
const codaSwitchBtnRef = ref<HTMLButtonElement>();
const agySwitchBtnRef = ref<HTMLButtonElement>();
const ccSwitchBtnRef = ref<HTMLButtonElement>();
const dshSwitchBtnRef = ref<HTMLButtonElement>();
const codexSwitchBtnRef = ref<HTMLButtonElement>();
const kernelThumbLeft = ref(0);
const kernelThumbWidth = ref(0);
const kernelThumbReady = ref(false);
const kernelThumbStyle = computed(() => ({
  width: `${kernelThumbWidth.value}px`,
  transform: `translateX(${kernelThumbLeft.value}px)`,
}));
let kernelSwitchObserver: ResizeObserver | undefined;

function updateKernelThumb() {
  const btn = activeKernel.value === "acp:agy" || activeKernel.value === "tui:agy"
    ? agySwitchBtnRef.value
    : activeKernel.value === "tui:claudeCode"
      ? ccSwitchBtnRef.value
      : activeKernel.value === "acp:dsh"
        ? dshSwitchBtnRef.value
        : activeKernel.value === "acp:codex"
          ? codexSwitchBtnRef.value
          : codaSwitchBtnRef.value;
  if (!btn || btn.offsetWidth <= 0) {
    kernelThumbReady.value = false;
    return;
  }
  kernelThumbLeft.value = btn.offsetLeft;
  kernelThumbWidth.value = btn.offsetWidth;
  kernelThumbReady.value = true;
}

watch(kernelSwitchRef, (el, prev) => {
  if (prev && kernelSwitchObserver) kernelSwitchObserver.unobserve(prev);
  if (!el) {
    kernelThumbReady.value = false;
    return;
  }
  if (typeof ResizeObserver !== "undefined") {
    kernelSwitchObserver ??= new ResizeObserver(() => updateKernelThumb());
    kernelSwitchObserver.observe(el);
  }
  void nextTick(updateKernelThumb);
});

function acpDirectoryOf(store: AcpSessionStore, sessionId: string): string | undefined {
  const openDir = store.openSessions[sessionId]?.directory;
  if (openDir) return openDir;
  for (const [dir, list] of Object.entries(store.sessionsByDirectory)) {
    if (list.some(item => item.sessionId === sessionId)) return dir;
  }
  return undefined;
}

// 回合结束：刷新右栏 Git 状态与该工程的会话列表（各供应商共用）。
function onAcpTurnSettled(store: AcpSessionStore, sessionId: string) {
  const dir = acpDirectoryOf(store, sessionId) || currentDirectory.value;
  if (!dir || dir === currentDirectory.value) {
    rightInspectorRef.value?.refreshAfterTurn();
    if ((!rightInspectorRef.value || !gitTabVisible.value) && currentDirectory.value) {
      void refreshGitSummary(currentDirectory.value);
    }
  }
  if (dir) void store.loadDirectorySessions(dir);
}

// 每个外部内核供应商一个会话存储（自己的事件流、会话表与左栏历史）；文件键里的供应商决定会话归哪个存储。
const acpStore = createAcpSessionStore({ vendor: "agy", onTurnSettled: id => onAcpTurnSettled(acpStore, id) });
const dshStore = createAcpSessionStore({ vendor: "dsh", onTurnSettled: id => onAcpTurnSettled(dshStore, id) });
const codexStore = createAcpSessionStore({ vendor: "codex", onTurnSettled: id => onAcpTurnSettled(codexStore, id) });
const acpStores: Record<AcpVendor, AcpSessionStore> = { agy: acpStore, dsh: dshStore, codex: codexStore };
const allAcpStores = Object.values(acpStores);

// 当前内核是 ACP 内核时对应的存储（Coda 与远程 TUI 内核时为 null）。
const activeAcpStore = computed<AcpSessionStore | null>(() => {
  const vendor = acpVendorOfKernel(activeKernel.value);
  return vendor ? acpStores[vendor] : null;
});
const activeAcpLabel = computed(() => acpVendorLabels[activeAcpStore.value?.vendor ?? "agy"]);

// 文件键 → 所属存储、内核与会话 id。
function parseAcpTarget(file: string | undefined) {
  const key = parseAcpFileKey(file);
  return key ? { store: acpStores[key.vendor], kernel: acpStores[key.vendor].kernel, sessionId: key.sessionId } : null;
}

// 顶栏 DeepSeek / Codex 段：本机探测到才显示（已选中它时不隐藏，免得内核段凭空消失）。
const dshKernelVisible = computed(() =>
  !isGuidePreview.value && (dshStore.detected.value || activeKernel.value === "acp:dsh"),
);
const codexKernelVisible = computed(() =>
  !isGuidePreview.value && (codexStore.detected.value || activeKernel.value === "acp:codex"),
);
const codexAuthRequired = computed(() =>
  Boolean(codexStore.status.value?.available) && codexStore.status.value?.authState === "authRequired",
);

const acpKernelAvailable = computed(() => Boolean(acpStore.status.value?.available));
const acpAuthRequired = computed(() =>
  acpKernelAvailable.value && acpStore.status.value?.authState === "authRequired",
);
const agySwitchTarget = computed<"acp:agy" | "tui:agy">(() =>
  preferredAgyKernel.value ?? (acpKernelAvailable.value ? "acp:agy" : "tui:agy"),
);

const ccDraftHostId = ref("");
// 账号额度由 agy、codex 与远程 TUI 内核提供，dsh 没有；本机外部内核还要看状态里的 `vendorFeatures.usage`。
const activeQuotaKernel = computed<Exclude<HarnessKernelId, "codacli" | "acp:dsh"> | null>(() => {
  const kernel = activeKernel.value;
  if (kernel === "codacli" || kernel === "acp:dsh") return null;
  if (kernel === "acp:agy" && acpStore.features.value.usage === false) return null;
  if (kernel === "acp:codex" && codexStore.features.value.usage === false) return null;
  return kernel;
});
const activeQuotaAcpAvailable = computed(() =>
  activeKernel.value === "acp:codex" ? Boolean(codexStore.status.value?.available) : acpKernelAvailable.value,
);
const activeQuotaAcpAuthRequired = computed(() =>
  activeKernel.value === "acp:codex"
    ? Boolean(codexStore.status.value?.available) && !codexStore.status.value?.capabilities?.logout
    : acpAuthRequired.value,
);
const activeQuotaAcpTier = computed(() =>
  activeKernel.value === "acp:codex"
    ? (codexStore.activeSession.value?.tier?.name || codexStore.status.value?.tier?.name || "")
    : activeAcpTier.value,
);
const activeQuotaHostId = computed(() => {
  if (!isRemoteTuiKernel(activeKernel.value)) return "";
  if (ccStore.activeSession.value?.hostId) return ccStore.activeSession.value.hostId;
  if (ccDraftHostId.value) return ccDraftHostId.value;
  return currentMirror.value?.binding.hostId || remoteSession.selectedHostId.value || remoteSession.hosts.value[0]?.hostId || "";
});
const activeQuotaHostAlias = computed(() => {
  const id = activeQuotaHostId.value;
  return id ? remoteSession.hosts.value.find(item => item.hostId === id)?.alias ?? "" : "";
});
const activeQuotaHostConnected = computed(() => {
  const id = activeQuotaHostId.value;
  return Boolean(id && remoteSession.hostStates.value[id]?.status === "connected");
});
const activeQuotaTerminalId = computed(() => {
  if (activeKernel.value !== "tui:claudeCode") return undefined;
  const term = ccStore.activeTerminal.value;
  return term && term.status !== "ended" ? term.terminalId : undefined;
});
const activeQuotaModel = computed(() => {
  if (activeKernel.value === "acp:agy") {
    const opt = acpStore.activeSession.value?.configOptions.find(item => item.category === "model" || item.id === "model");
    return opt?.currentValue ?? "";
  }
  if (activeKernel.value === "acp:codex") {
    const opt = codexStore.activeSession.value?.configOptions.find(item => item.category === "model" || item.id === "model");
    return opt?.currentValue ?? "";
  }
  if (isRemoteTuiKernel(activeKernel.value)) {
    const conv = ccStore.activeConversation.value;
    return conv?.live?.model || conv?.meta.model || ccStore.activeSession.value?.model || "";
  }
  return "";
});
const activeAcpTier = computed(() =>
  acpStore.activeSession.value?.tier?.name || acpStore.status.value?.tier?.name || "",
);

watch(
  [activeKernel, acpAuthRequired, codexAuthRequired, agySwitchTarget, dshKernelVisible, codexKernelVisible, codaSwitchBtnRef, agySwitchBtnRef, ccSwitchBtnRef, dshSwitchBtnRef, codexSwitchBtnRef],
  () => {
    void nextTick(updateKernelThumb);
  },
  { immediate: true },
);

function mergeDirectoryHistory(directory: string, codacliList: readonly HarnessAgentHistory[]): HarnessAgentHistory[] {
  const activeRunning = directory === currentDirectory.value ? agentState.runningFiles : [];
  const filteredCodacli = codacliList.filter(
    item =>
      (item.messageCount ?? 0) > 0
      || activeRunning.includes(item.file)
      || unreadSessionKeySet.value.has(harnessSessionKey(directory, item.file)),
  );
  const archivedExternal = new Set(archivedExternalSessions.value[directory] ?? []);
  const acpList = allAcpStores.flatMap(store => store.historyItemsForDirectory(directory)).map(item =>
    archivedExternal.has(item.file) ? { ...item, archived: true } : item,
  );
  const ccList = ccStore.historyItemsForProject(directory).map(item =>
    archivedExternal.has(item.file) ? { ...item, archived: true } : item,
  );
  if (!acpList.length && !ccList.length) return filteredCodacli;
  return [...filteredCodacli, ...acpList, ...ccList].sort((a, b) => {
    const ta = a.modified ? Date.parse(a.modified) : 0;
    const tb = b.modified ? Date.parse(b.modified) : 0;
    return tb - ta;
  });
}

const displaySessionsByDirectory = computed<Readonly<Record<string, readonly HarnessAgentHistory[]>>>(() => {
  if (!currentDirectory.value && isGuidePreview.value) {
    return { [previewProjects[0]!.directory]: previewHistory };
  }
  const merged: Record<string, HarnessAgentHistory[]> = {};
  const dirs = new Set<string>([
    ...Object.keys(sessionsByDirectory),
    ...allAcpStores.flatMap(store => Object.keys(store.sessionsByDirectory)),
    ...ccStore.sessions.value.flatMap(item => (item.project ? [item.project] : [])),
    ...Object.keys(ccStore.remoteHistoryByProject),
  ]);
  for (const dir of dirs) {
    merged[dir] = mergeDirectoryHistory(dir, sessionsByDirectory[dir] ?? []);
  }
  return merged;
});

const agentView = ref<AgentHandle>();
const directoryPickerRef = ref<WorkspacePickerHandle>();
const rightInspectorRef = ref<InstanceType<typeof harnessInspectorPanel>>();

const switchingDirectory = ref(false);
const pickingDirectory = computed(() => switchingDirectory.value || Boolean(directoryPickerRef.value?.selecting));
const agentVisible = ref(true);
const searchModalVisible = ref(false);
const searchModalRef = ref<InstanceType<typeof harnessSearchModal>>();
const settingsVisible = ref(false);
// 从会话里的入口（如 DeepSeek Harness 的「登录 Coda 账号」「去设置添加供应商」）打开设置时要切到的分类；关闭后清掉，免得下次手动打开也跳栏。
const settingsPanel = ref<string>();
function openSettingsPanel(panel: string) {
  settingsPanel.value = panel;
  settingsVisible.value = true;
}
watch(settingsVisible, visible => {
  if (!visible) settingsPanel.value = undefined;
});
const activeRecentDirectory = ref<string | null>(null);
const subAgentsVisible = ref(false);
const editingTitle = ref(false);
const titleDraft = ref("");
const titleInputRef = ref<{ select?: () => void }>();

const hasWorkspace = computed(() => Boolean(currentDirectory.value) || isGuidePreview.value);
const displayDirectory = computed(() =>
  currentDirectory.value || (isGuidePreview.value ? (previewProjects[0]?.directory ?? "") : ""),
);
const displayProjectName = computed(() => {
  const dir = displayDirectory.value;
  if (!dir) return "";
  return displayProjects.value.find(item => item.directory === dir)?.name || projectBaseName(dir);
});

const agentState = reactive<HarnessAgentState>({
  name: "新对话",
  sessionFile: undefined,
  parentFile: undefined,
  subAgents: [],
  history: [],
  runningFiles: [],
  loading: false,
  historyLoading: false,
  initialized: false,
});

const gitSummary = reactive<GitSummary>({
  isRepo: false,
  branch: "",
  changedCount: 0,
  prefix: "",
  repoRoot: "",
});
let gitSummaryAbort: AbortController | undefined;
let gitSummarySeq = 0;

const displayHistory = computed<readonly HarnessAgentHistory[]>(() =>
  currentDirectory.value
    ? mergeDirectoryHistory(currentDirectory.value, agentState.history)
    : isGuidePreview.value
      ? previewHistory
      : [],
);
const displaySessionFile = computed(() => {
  if (!currentDirectory.value) return isGuidePreview.value ? previewHistory[0]?.file : undefined;
  const acp = activeAcpStore.value;
  if (acp) {
    // 选中的会话还在载入时也按它显示（左栏高亮、标题），不退回新对话。
    const sessionId = acp.activeSessionId.value;
    const active = acp.activeSession.value;
    if (!sessionId || (acp.isDraft(sessionId) && !active?.messages.length)) return undefined;
    return acp.fileKey(sessionId);
  }
  if (isRemoteTuiKernel(activeKernel.value)) {
    const sessionId = ccStore.activeSessionId.value;
    if (!sessionId) return undefined;
    const adapter = ccStore.activeSession.value ? sessionAdapter(ccStore.activeSession.value) : activeKernel.value === "tui:agy" ? "agy" : "claudeCode";
    return tuiFileKey(adapter, sessionId);
  }
  return agentState.sessionFile;
});
const displaySessionName = computed(() => {
  if (!currentDirectory.value) return isGuidePreview.value ? (previewHistory[0]?.name ?? "示例对话") : "";
  const acp = activeAcpStore.value;
  if (acp) {
    const sessionId = acp.activeSessionId.value;
    const loadingTitle = sessionId && !acp.activeSession.value
      ? acp.sessionsByDirectory[currentDirectory.value]?.find(item => item.sessionId === sessionId)?.title
      : "";
    return acp.activeSession.value?.title || loadingTitle || "新对话";
  }
  if (isRemoteTuiKernel(activeKernel.value)) {
    const session = ccStore.activeSession.value;
    return session ? ccStore.title(session) : "新对话";
  }
  return agentState.name;
});
function harnessSessionKey(directory: string, file: string): string {
  return `${directory}::${file}`;
}

const unreadSessionKeySet = ref<Set<string>>(new Set());
const unreadSessionKeys = computed<readonly string[]>(() => [...unreadSessionKeySet.value]);

const displayRunningFiles = computed<readonly string[]>(() => [
  ...agentState.runningFiles,
  ...allAcpStores.flatMap(store => store.runningFileKeys.value),
  ...ccStore.runningFileKeys.value,
]);
const isAnySessionRunning = computed(() => displayRunningFiles.value.length > 0);

// 正在实际推进回合的会话（覆盖 codacli、本机 agy / dsh ACP 与远程 TUI），用于检测「后台结束且未查看」的未读蓝点。
const displayWorkingEntries = computed<ReadonlyMap<string, { directory: string; file: string }>>(() => {
  const map = new Map<string, { directory: string; file: string }>();
  if (currentDirectory.value) {
    for (const file of agentState.runningFiles) {
      if (!file || file === "__draft__") continue;
      map.set(harnessSessionKey(currentDirectory.value, file), { directory: currentDirectory.value, file });
    }
  }
  for (const store of allAcpStores) {
    for (const sessionId of store.busyIds.value) {
      const dir = acpDirectoryOf(store, sessionId) || currentDirectory.value;
      if (!dir) continue;
      const file = store.fileKey(sessionId);
      map.set(harnessSessionKey(dir, file), { directory: dir, file });
    }
  }
  for (const item of ccStore.sessions.value) {
    if (!item.project) continue;
    const terminal = ccStore.terminalOf(item);
    if (!terminal || (terminal.status !== "running" && terminal.status !== "reconnecting") || terminal.agent.state !== "working") continue;
    const file = tuiFileKey(sessionAdapter(item), item.sessionId);
    map.set(harnessSessionKey(item.project, file), { directory: item.project, file });
  }
  return map;
});
const isCurrentSessionDraft = computed(() => {
  const acp = activeAcpStore.value;
  if (acp) {
    const sessionId = acp.activeSessionId.value;
    const active = acp.activeSession.value;
    return !sessionId || (acp.isDraft(sessionId) && !active?.messages.length);
  }
  if (isRemoteTuiKernel(activeKernel.value)) return !ccStore.activeSessionId.value;
  return !agentState.sessionFile;
});

// 三栏布局状态（左栏无底色透明，中栏与右栏共用一张底板，右栏自带圆角分割底板）
const columnWidthStorageKey = "coda.harness.columnWidths";
const swapStorageKey = "coda.harness.swapCenterRight";
const tabStorageKey = "coda.harness.inspectorTab";
const defaultLeftWidth = 248;
const minLeftWidth = 200;
const maxLeftWidth = 400;
const defaultRightWidth = 440;
const minInspectorWidth = 320;
const maxRightWidth = 780;
const minChatWidth = 360;
const columnGapWidth = 12;
const workspaceOuterX = 24;
// 可用宽度不超过此值时左右栏收为抽屉，只留中栏。
const narrowLayoutWidth = 1100;

type ResizeSide = "left" | "right";
type ActiveResizeState = {
  side: ResizeSide;
  pointerId: number;
  target: HTMLElement;
  dockEl: HTMLElement | null;
  styleProp: "width" | "flexBasis";
  startX: number;
  startWidth: number;
  minWidth: number;
  maxWidth: number;
  currentWidth: number;
};

const pageRef = ref<HTMLElement>();
const workspaceRef = ref<HTMLElement>();
const leftDockRef = ref<HTMLElement>();
const centerDockRef = ref<HTMLElement>();
const rightDockRef = ref<HTMLElement>();
const containerWidth = ref(0);
const resizingSide = ref<ResizeSide | null>(null);
const mediaNarrow = ref(false);

// 默认三栏全开。
const leftCollapsed = ref(false);
const rightCollapsed = ref(false);
const leftDrawerOpen = ref(false);
const rightDrawerOpen = ref(false);
const narrowDrawerSlotRef = ref<HTMLElement>();
const inspectorMaximized = ref(false);
const maximizedChatOpen = ref(false);

function loadSavedSwap(): boolean {
  if (typeof localStorage === "undefined") return false;
  try {
    return localStorage.getItem(swapStorageKey) === "1";
  } catch {
    return false;
  }
}

function saveSwap(swapped: boolean) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(swapStorageKey, swapped ? "1" : "0");
  } catch { /* 忽略存储异常 */ }
}

function loadSavedTab(): HarnessInspectorTab {
  if (typeof localStorage === "undefined") return "git";
  try {
    const raw = localStorage.getItem(tabStorageKey);
    if (raw === "files" || raw === "git" || raw === "memory" || raw === "remote" || raw === "remoteFiles") return raw;
  } catch { /* 忽略存储异常 */ }
  return "git";
}

function saveTab(tab: HarnessInspectorTab) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(tabStorageKey, tab);
  } catch { /* 忽略存储异常 */ }
}

function loadSavedColumnWidths() {
  const fallback = { left: defaultLeftWidth, right: defaultRightWidth };
  if (typeof localStorage === "undefined") return fallback;
  try {
    const raw = localStorage.getItem(columnWidthStorageKey);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as { left?: unknown; right?: unknown } | null;
    const left = typeof parsed?.left === "number" && Number.isFinite(parsed.left)
      ? clamp(Math.round(parsed.left), minLeftWidth, maxLeftWidth)
      : defaultLeftWidth;
    const right = typeof parsed?.right === "number" && Number.isFinite(parsed.right)
      ? clamp(Math.round(parsed.right), minInspectorWidth, maxRightWidth)
      : defaultRightWidth;
    return { left, right };
  } catch {
    return fallback;
  }
}

function saveColumnWidths(left: number, right: number) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(columnWidthStorageKey, JSON.stringify({ left: Math.round(left), right: Math.round(right) }));
  } catch { /* 忽略存储异常 */ }
}

const centerRightSwapped = ref(loadSavedSwap());
const inspectorTab = ref<HarnessInspectorTab>(isGuidePreview.value ? "git" : loadSavedTab());
const initialColumnWidths = loadSavedColumnWidths();
const leftWidth = ref(initialColumnWidths.left);
const rightWidth = ref(initialColumnWidths.right);
const remoteSession = createRemoteSession();
const syncStore = useSyncStore();
// 中栏远程 Claude Code 内核（harnessTermViewDesign §6）：会话索引与当前会话的会话记录，经远程事件流推送。
const ccStore = createCcStore(remoteSession);
const emptyRemoteOpen = ref(false);
const emptyRemoteTab = ref<RemotePanelView>("terminal");

// 右栏两个面各记住上次停在哪个标签，面板开关切回来时回到原处（动态「浏览器」栏不持久化也不覆盖本地默认标签）。
const isRemoteTab = (tab: HarnessInspectorTab) => tab === "remote" || tab === "remoteFiles";
const lastLocalTab = ref<HarnessInspectorTab>(isRemoteTab(inspectorTab.value) || inspectorTab.value === "browser" ? "git" : inspectorTab.value);
const lastRemoteTab = ref<HarnessInspectorTab>(inspectorTab.value === "remoteFiles" ? "remoteFiles" : "remote");

const browserTabOpen = ref(false);
const browserTabSessionId = ref<string | undefined>(undefined);
const activeBrowserSummary = computed(() => {
  const list = browserBridge?.sessions.value ?? [];
  if (!list.length) return undefined;
  if (browserTabSessionId.value) {
    const matched = list.find(item => item.browserSessionId === browserTabSessionId.value);
    if (matched) return matched;
  }
  return list.find(item => item.attention === "sensitiveInput")
    ?? list.find(item => item.control === "human")
    ?? list[0];
});
const browserRunning = computed(() => activeBrowserSummary.value?.status === "running");
const browserAttention = computed(() => activeBrowserSummary.value?.attention === "sensitiveInput");
const browserControl = computed<"agent" | "human" | undefined>(() => activeBrowserSummary.value?.control);

watch(inspectorTab, next => {
  if (!isGuidePreview.value && next !== "browser") saveTab(next);
  if (isRemoteTab(next)) lastRemoteTab.value = next;
  else if (next !== "browser") lastLocalTab.value = next;
  if (isRemoteTab(next) && !isGuidePreview.value) {
    remoteSession.start();
  }
});

// 三栏收起为抽屉的断点按分区宽度判断（分屏时视口媒体查询看的是整个窗口）；宿主不提供分区上下文时沿用视口媒体查询。
// 页面在屏上（分屏时非活动分区也算）：渲染、已读标记与浏览器预览按它；快捷键与切换工程等交接仍只认活动分区（appMode）。
const pageVisible = computed(() => pane?.isVisible() ?? appMode.value === "harness");
const effectiveNarrow = computed(() => Boolean(narrowScreen?.value) || (pane ? pane.size().width <= narrowLayoutWidth : mediaNarrow.value));
const leftDockHidden = computed(() => leftCollapsed.value || inspectorMaximized.value);
const rightResizerHidden = computed(() => rightCollapsed.value || inspectorMaximized.value);
const rightDockHidden = computed(() => rightCollapsed.value && !inspectorMaximized.value);
const centerDockHidden = computed(() => !effectiveNarrow.value && inspectorMaximized.value && !maximizedChatOpen.value);
const leftSidebarOpen = computed(() => (effectiveNarrow.value ? leftDrawerOpen.value : !leftDockHidden.value));
const rightSidebarOpen = computed(() => (effectiveNarrow.value ? rightDrawerOpen.value : !rightDockHidden.value));
const gitTabVisible = computed(() => rightSidebarOpen.value && inspectorTab.value === "git");

const viewedSessionKey = computed<string | undefined>(() => {
  if (!pageVisible.value || centerDockHidden.value) return undefined;
  if (!currentDirectory.value || !displaySessionFile.value) return undefined;
  if (activeKernel.value === "codacli" && agentState.parentFile) return undefined;
  return harnessSessionKey(currentDirectory.value, displaySessionFile.value);
});

function clearUnreadSession(directory: string, file: string) {
  const key = harnessSessionKey(directory, file);
  if (!unreadSessionKeySet.value.has(key)) return;
  const next = new Set(unreadSessionKeySet.value);
  next.delete(key);
  unreadSessionKeySet.value = next;
}

function clearUnreadDirectory(directory: string) {
  const prefix = `${directory}::`;
  let changed = false;
  const next = new Set<string>();
  for (const key of unreadSessionKeySet.value) {
    if (key.startsWith(prefix)) changed = true;
    else next.add(key);
  }
  if (changed) unreadSessionKeySet.value = next;
}

watch(displayRunningFiles, files => {
  if (!unreadSessionKeySet.value.size || !files.length) return;
  const runningSet = new Set(files);
  let changed = false;
  const next = new Set(unreadSessionKeySet.value);
  for (const key of next) {
    const sep = key.indexOf("::");
    if (sep < 0) continue;
    const dir = key.slice(0, sep);
    const file = key.slice(sep + 2);
    const isExternal = Boolean(isAcpFileKey(file) || parseTuiFileKey(file));
    if (runningSet.has(file) && (isExternal || dir === currentDirectory.value)) {
      next.delete(key);
      changed = true;
    }
  }
  if (changed) unreadSessionKeySet.value = next;
});

let prevWorkingEntries: ReadonlyMap<string, { directory: string; file: string }> = new Map();
watch(
  displayWorkingEntries,
  next => {
    let unreadChanged = false;
    const nextUnread = new Set(unreadSessionKeySet.value);
    for (const key of next.keys()) {
      if (nextUnread.delete(key)) unreadChanged = true;
    }
    for (const [key, entry] of prevWorkingEntries) {
      if (next.has(key)) continue;
      if (key === viewedSessionKey.value) continue;
      const acp = parseAcpTarget(entry.file);
      const tui = parseTuiFileKey(entry.file);
      if (acp) {
        if ((archivedExternalSessions.value[entry.directory] ?? []).includes(entry.file)) continue;
        const detail = acp.store.openSessions[acp.sessionId];
        if (acp.store.isDraft(acp.sessionId) && !detail?.messages.length) continue;
        const inList = acp.store.sessionsByDirectory[entry.directory]?.some(item => item.sessionId === acp.sessionId);
        if (!inList && !detail?.messages.length) continue;
      } else if (tui) {
        if ((archivedExternalSessions.value[entry.directory] ?? []).includes(entry.file)) continue;
        const session = ccStore.sessionById(tui.sessionId);
        const terminal = session ? ccStore.terminalOf(session) : undefined;
        if (!terminal || terminal.status !== "running") continue;
        if (terminal.agent.state !== "idle" && terminal.agent.state !== "awaitingHuman") continue;
      } else {
        // 切换工程会中止原工程的 codacli 流，不误标为已完成未读。
        if (entry.directory !== currentDirectory.value) continue;
        const matched = sessionsByDirectory[entry.directory]?.find(item => item.file === entry.file)
          ?? agentState.history.find(item => item.file === entry.file);
        if (!matched || matched.archived) continue;
      }
      if (!nextUnread.has(key)) {
        nextUnread.add(key);
        unreadChanged = true;
      }
    }
    if (unreadChanged) unreadSessionKeySet.value = nextUnread;
    prevWorkingEntries = new Map(next);
  },
  { immediate: true },
);

watch(
  viewedSessionKey,
  key => {
    if (!key || !unreadSessionKeySet.value.has(key)) return;
    const next = new Set(unreadSessionKeySet.value);
    next.delete(key);
    unreadSessionKeySet.value = next;
  },
  { immediate: true },
);
const stageReserveLeft = computed(() =>
  effectiveNarrow.value || (leftDockHidden.value && !inspectorMaximized.value && !(centerRightSwapped.value && !rightCollapsed.value)),
);
const stageReserveRight = computed(() =>
  effectiveNarrow.value || rightCollapsed.value || centerRightSwapped.value || inspectorMaximized.value,
);
const inspectorReserveLeft = computed(() =>
  !effectiveNarrow.value && (inspectorMaximized.value || (centerRightSwapped.value && leftCollapsed.value)),
);
const inspectorReserveRight = computed(() =>
  !effectiveNarrow.value && (inspectorMaximized.value ? !maximizedChatOpen.value : !centerRightSwapped.value),
);
// 左栏开关的蓝点只算左栏里列得出的未读会话：终端已关、主机断开等暂时不列出的条目不留一个点不掉的点。
const hasListedUnread = computed(() =>
  unreadSessionKeys.value.some(key => {
    const sep = key.indexOf("::");
    const directory = key.slice(0, sep);
    const file = key.slice(sep + 2);
    const listed = displaySessionsByDirectory.value[directory]
      ?? (directory === currentDirectory.value ? displayHistory.value : []);
    return listed.some(item => item.file === file && !item.archived);
  }),
);
const leftToggleLabel = computed(() => {
  if (leftSidebarOpen.value) return "收起左栏";
  return hasListedUnread.value ? "展开左栏（有已完成未查看的对话）" : "展开左栏";
});
const leftToggleTitle = computed(() => {
  const hint = appShortcutHint?.("toggleSidebar");
  const base = leftSidebarOpen.value ? "收起左栏" : "展开左栏";
  const withKey = hint ? `${base} (${hint})` : base;
  return !leftSidebarOpen.value && hasListedUnread.value
    ? `${withKey} · 有已完成未查看的对话`
    : withKey;
});
const rightToggleTitle = computed(() => {
  const label = rightSidebarOpen.value ? "收起右栏" : "展开右栏";
  const hint = appShortcutHint?.("harness.toggleRight");
  return hint ? `${label} (${hint})` : label;
});
// 中栏顶栏的远程面开关：右栏展开着、且正停在远程面时亮起。
const remoteFaceOpen = computed(() => rightSidebarOpen.value && !isGuidePreview.value && isRemoteTab(inspectorTab.value));
const minMiddleWidth = computed(() => (centerRightSwapped.value ? minInspectorWidth : minChatWidth));
const minRightSlotWidth = computed(() => (centerRightSwapped.value ? minChatWidth : minInspectorWidth));

const effectiveColumnWidths = computed(() => {
  const minMiddle = minMiddleWidth.value;
  const minRight = minRightSlotWidth.value;
  let left = clamp(leftWidth.value, minLeftWidth, maxLeftWidth);
  let right = clamp(rightWidth.value, minRight, maxRightWidth);
  if (effectiveNarrow.value || containerWidth.value <= 0) {
    return { left, right };
  }
  const leftOpen = !leftCollapsed.value;
  const rightOpen = !rightCollapsed.value;
  const resizerTotal = (leftOpen ? columnGapWidth : 0) + (rightOpen ? columnGapWidth : 0);
  const available = Math.max(0, containerWidth.value - workspaceOuterX - minMiddle - resizerTotal);
  if (leftOpen && !rightOpen) {
    left = Math.max(minLeftWidth, Math.min(left, available));
  } else if (!leftOpen && rightOpen) {
    right = Math.max(minRight, Math.min(right, available));
  } else if (leftOpen && rightOpen && left + right > available) {
    const excess = left + right - available;
    const leftSlack = Math.max(0, left - minLeftWidth);
    const rightSlack = Math.max(0, right - minRight);
    const totalSlack = leftSlack + rightSlack;
    if (totalSlack > 0) {
      const takeLeft = Math.min(leftSlack, Math.round(excess * (leftSlack / totalSlack)));
      const takeRight = Math.min(rightSlack, excess - takeLeft);
      left -= takeLeft;
      right -= takeRight;
      const remainder = left + right - available;
      if (remainder > 0) {
        const extraRight = Math.min(Math.max(0, right - minRight), remainder);
        right -= extraRight;
        const extraLeft = Math.min(Math.max(0, left - minLeftWidth), remainder - extraRight);
        left -= extraLeft;
      }
    }
  }
  return { left: Math.round(left), right: Math.round(right) };
});

// 直接写入非继承属性 width / flexBasis（不用继承的自定义属性），避免拖拽每帧触发整棵子树的样式失效。
const leftDockStyle = computed<Record<string, string>>(() => ({
  width: leftDockHidden.value ? "0px" : `${effectiveColumnWidths.value.left}px`,
}));

const leftDockInnerStyle = computed<Record<string, string>>(() => ({
  width: `${effectiveColumnWidths.value.left}px`,
}));

const centerDockStyle = computed<Record<string, string> | undefined>(() =>
  !effectiveNarrow.value && centerRightSwapped.value && !inspectorMaximized.value
    ? { flexBasis: `${effectiveColumnWidths.value.right}px` }
    : undefined,
);

const rightDockStyle = computed<Record<string, string> | undefined>(() =>
  !effectiveNarrow.value && !centerRightSwapped.value && !inspectorMaximized.value
    ? { width: rightDockHidden.value ? "0px" : `${effectiveColumnWidths.value.right}px` }
    : undefined,
);

const rightDockInnerStyle = computed<Record<string, string> | undefined>(() =>
  !effectiveNarrow.value && !centerRightSwapped.value && !inspectorMaximized.value
    ? { width: `calc(${effectiveColumnWidths.value.right}px - var(--harnessRightPlateInset))` }
    : undefined,
);

function setPanelResizingClass(active: boolean) {
  if (typeof document !== "undefined") {
    document.documentElement.classList.toggle("panelResizing", active);
  }
}

let narrowQuery: MediaQueryList | undefined;
let workspaceObserver: ResizeObserver | undefined;
let disposeScrollReveal: (() => void) | undefined;
let activeResize: ActiveResizeState | null = null;
let resizeRafId: number | null = null;

function maxAllowedWidth(side: ResizeSide): number {
  const total = containerWidth.value || workspaceRef.value?.clientWidth || pane?.size().width || (typeof window !== "undefined" ? window.innerWidth : 1280);
  const minMiddle = minMiddleWidth.value;
  if (side === "left") {
    const other = !rightCollapsed.value ? effectiveColumnWidths.value.right : 0;
    const resizers = columnGapWidth * (1 + (!rightCollapsed.value ? 1 : 0));
    return Math.max(minLeftWidth, Math.min(maxLeftWidth, Math.floor(total - workspaceOuterX - minMiddle - other - resizers)));
  }
  const minRight = minRightSlotWidth.value;
  const other = !leftCollapsed.value ? effectiveColumnWidths.value.left : 0;
  const resizers = columnGapWidth * (1 + (!leftCollapsed.value ? 1 : 0));
  return Math.max(minRight, Math.min(maxRightWidth, Math.floor(total - workspaceOuterX - minMiddle - other - resizers)));
}

function syncCompressedWidths() {
  const effective = effectiveColumnWidths.value;
  if (!leftCollapsed.value && leftWidth.value !== effective.left) leftWidth.value = effective.left;
  if (!rightCollapsed.value && rightWidth.value !== effective.right) rightWidth.value = effective.right;
}

function flushResizeFrame() {
  resizeRafId = null;
  if (!activeResize) return;
  const width = activeResize.currentWidth;
  if (activeResize.dockEl) {
    activeResize.dockEl.style[activeResize.styleProp] = `${width}px`;
  }
}

function onResizerPointerDown(side: ResizeSide, event: PointerEvent) {
  if (activeResize) return;
  if (event.pointerType === "mouse" && event.button !== 0) return;
  event.preventDefault();
  syncCompressedWidths();
  const target = event.currentTarget as HTMLElement;
  try { target.setPointerCapture(event.pointerId); } catch { /* 忽略模拟事件 */ }
  const startWidth = side === "left" ? effectiveColumnWidths.value.left : effectiveColumnWidths.value.right;
  const minWidth = side === "left" ? minLeftWidth : minRightSlotWidth.value;
  const maxWidth = maxAllowedWidth(side);
  const useFlexBasis = side === "right" && centerRightSwapped.value;
  const dockEl = side === "left"
    ? (leftDockRef.value ?? null)
    : (useFlexBasis ? (centerDockRef.value ?? null) : (rightDockRef.value ?? null));
  activeResize = {
    side,
    pointerId: event.pointerId,
    target,
    dockEl,
    styleProp: useFlexBasis ? "flexBasis" : "width",
    startX: event.clientX,
    startWidth,
    minWidth,
    maxWidth,
    currentWidth: startWidth,
  };
  setPanelResizingClass(true);
  resizingSide.value = side;
}

function onResizerPointerMove(event: PointerEvent) {
  if (!activeResize || event.pointerId !== activeResize.pointerId) return;
  const delta = event.clientX - activeResize.startX;
  const raw = activeResize.side === "left" ? activeResize.startWidth + delta : activeResize.startWidth - delta;
  const next = clamp(Math.round(raw), activeResize.minWidth, activeResize.maxWidth);
  if (next === activeResize.currentWidth) return;
  activeResize.currentWidth = next;
  if (resizeRafId === null) {
    resizeRafId = requestAnimationFrame(flushResizeFrame);
  }
}

function finishResize(event?: PointerEvent, layoutChanged = false) {
  if (!activeResize) return;
  if (event && event.pointerId !== activeResize.pointerId) return;
  if (resizeRafId !== null) {
    cancelAnimationFrame(resizeRafId);
    resizeRafId = null;
  }
  const finished = activeResize;
  activeResize = null;
  try {
    if (finished.target.hasPointerCapture(finished.pointerId)) {
      finished.target.releasePointerCapture(finished.pointerId);
    }
  } catch { /* 忽略已释放指针 */ }
  if (finished.dockEl && !layoutChanged) {
    finished.dockEl.style[finished.styleProp] = `${finished.currentWidth}px`;
  }
  if (finished.side === "left") {
    leftWidth.value = finished.currentWidth;
  } else {
    rightWidth.value = finished.currentWidth;
  }
  setPanelResizingClass(false);
  resizingSide.value = null;
  saveColumnWidths(leftWidth.value, rightWidth.value);
}

function resetColumnWidth(side: ResizeSide) {
  if (side === "left") {
    leftWidth.value = clamp(defaultLeftWidth, minLeftWidth, maxAllowedWidth("left"));
  } else {
    rightWidth.value = clamp(defaultRightWidth, minRightSlotWidth.value, maxAllowedWidth("right"));
  }
  saveColumnWidths(leftWidth.value, rightWidth.value);
}

function onResizerKeydown(side: ResizeSide, event: KeyboardEvent) {
  const step = event.shiftKey ? 48 : 16;
  if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
    event.preventDefault();
    syncCompressedWidths();
    const delta = event.key === "ArrowRight" ? step : -step;
    if (side === "left") {
      leftWidth.value = clamp(effectiveColumnWidths.value.left + delta, minLeftWidth, maxAllowedWidth("left"));
    } else {
      rightWidth.value = clamp(effectiveColumnWidths.value.right - delta, minRightSlotWidth.value, maxAllowedWidth("right"));
    }
    saveColumnWidths(leftWidth.value, rightWidth.value);
    return;
  }
  if (event.key === "Home" || event.key === "0") {
    event.preventDefault();
    resetColumnWidth(side);
  }
}

function toggleCenterRightSwap() {
  centerRightSwapped.value = !centerRightSwapped.value;
  saveSwap(centerRightSwapped.value);
}

function toggleInspectorMaximize() {
  inspectorMaximized.value = !inspectorMaximized.value;
  if (inspectorMaximized.value) {
    rightCollapsed.value = false;
  } else {
    maximizedChatOpen.value = false;
  }
}

let pendingRightDrawerConfirm: Promise<boolean> | null = null;
async function closeRightDrawer(): Promise<boolean> {
  if (!rightDrawerOpen.value) return true;
  if (!rightInspectorRef.value?.isDirty()) {
    rightDrawerOpen.value = false;
    return true;
  }
  if (!pendingRightDrawerConfirm) {
    pendingRightDrawerConfirm = confirmDialog
      .confirm("右侧文件编辑器存在未保存修改，收起抽屉前建议先保存，是否继续收起？", "收起检视抽屉", {
        type: "warning",
        confirmButtonText: "继续收起",
        cancelButtonText: "取消",
      })
      .then(() => true, () => false)
      .finally(() => {
        pendingRightDrawerConfirm = null;
      });
  }
  const confirmed = await pendingRightDrawerConfirm;
  if (!confirmed) return false;
  rightDrawerOpen.value = false;
  return true;
}

function toggleLeftSidebar() {
  if (effectiveNarrow.value) {
    if (leftDrawerOpen.value) {
      leftDrawerOpen.value = false;
    } else if (rightDrawerOpen.value) {
      void closeRightDrawer().then(ok => {
        if (ok && effectiveNarrow.value) leftDrawerOpen.value = true;
      });
    } else {
      leftDrawerOpen.value = true;
    }
    return;
  }
  if (!leftDockHidden.value) {
    leftCollapsed.value = true;
    return;
  }
  inspectorMaximized.value = false;
  maximizedChatOpen.value = false;
  leftCollapsed.value = false;
}

function expandRight() {
  if (effectiveNarrow.value) {
    rightDrawerOpen.value = true;
    leftDrawerOpen.value = false;
  } else {
    rightCollapsed.value = false;
  }
}

function toggleRightSidebar() {
  if (rightSidebarOpen.value) {
    collapseRight();
  } else {
    expandRight();
  }
}

function openGitInspector() {
  inspectorTab.value = "git";
  expandRight();
  void rightInspectorRef.value?.refreshGit();
}

function openSearchModal() {
  searchModalVisible.value = true;
}

function onOpenFileFromSearch(path: string) {
  inspectorTab.value = "files";
  expandRight();
  void nextTick(() => {
    void rightInspectorRef.value?.openFile(path);
  });
}

function onOpenFileFromAcp(rawPath: string) {
  const clean = rawPath.replace(/#L\d+(?:-L?\d+)?$/i, "").trim();
  if (!clean) return;
  const normalized = clean.replace(/\\/g, "/");
  const root = currentDirectory.value.replace(/\\/g, "/").replace(/\/+$/, "");
  if (root && normalized.startsWith(`${root}/`)) {
    onOpenFileFromSearch(normalized.slice(root.length + 1));
    return;
  }
  if (!normalized.startsWith("/") && !/^[a-zA-Z]:\//.test(normalized)) {
    onOpenFileFromSearch(normalized);
    return;
  }
  void remote.revealInFileManager(clean).catch(() => {
    toast.info(`文件路径：${clean}`);
  });
}

function openBrowserInSidebar(sessionId?: string): boolean {
  if (isGuidePreview.value) return false;
  browserTabOpen.value = true;
  if (sessionId) browserTabSessionId.value = sessionId;
  inspectorTab.value = "browser";
  expandRight();
  return true;
}

function closeBrowserTab() {
  browserTabOpen.value = false;
  browserBridge?.setSidebarState(false, undefined);
  if (inspectorTab.value === "browser") {
    inspectorTab.value = lastLocalTab.value;
  }
}

watch(
  () => browserBridge?.sidebarRequest.value,
  request => {
    if (!request || isGuidePreview.value) return;
    openBrowserInSidebar(request.sessionId);
  },
);

function onSearchCommand(command: HarnessCommandId) {
  switch (command) {
    case "newChat":
      onNewChat();
      break;
    case "resumeChat":
      searchModalRef.value?.openConversations();
      break;
    case "pickDirectory":
      void pickProjectDirectory();
      break;
    case "refreshSessions":
      onRefreshSessions();
      break;
    case "tabGit":
      openGitInspector();
      break;
    case "tabFiles":
      inspectorTab.value = "files";
      expandRight();
      break;
    case "tabMemory":
      inspectorTab.value = "memory";
      expandRight();
      break;
    case "tabRemote":
      if (!isGuidePreview.value) {
        inspectorTab.value = "remote";
        expandRight();
        remoteSession.start();
      }
      break;
    case "tabRemoteFiles":
      if (!isGuidePreview.value) {
        inspectorTab.value = "remoteFiles";
        expandRight();
        remoteSession.start();
      }
      break;
    case "toggleLeft":
      toggleLeftSidebar();
      break;
    case "toggleRight":
      toggleRightSidebar();
      break;
    case "toggleSwap":
      if (!effectiveNarrow.value && !inspectorMaximized.value) toggleCenterRightSwap();
      break;
    case "toggleMaximize":
      if (!effectiveNarrow.value) toggleInspectorMaximize();
      break;
    case "openSettings":
      settingsVisible.value = true;
      break;
  }
}

function resetGitSummary() {
  gitSummaryAbort?.abort();
  gitSummarySeq++;
  gitSummary.isRepo = false;
  gitSummary.branch = "";
  gitSummary.changedCount = 0;
  gitSummary.prefix = "";
  gitSummary.repoRoot = "";
}

async function refreshGitSummary(dir: string) {
  if (!dir) return;
  if (isGuidePreview.value && !currentDirectory.value) {
    gitSummary.isRepo = true;
    gitSummary.branch = "dev";
    gitSummary.changedCount = 2;
    gitSummary.prefix = "";
    gitSummary.repoRoot = dir;
    return;
  }
  gitSummaryAbort?.abort();
  const controller = new AbortController();
  gitSummaryAbort = controller;
  const seq = ++gitSummarySeq;
  try {
    const data = await fetchGitStatus(dir, controller.signal, { summaryOnly: true });
    if (seq !== gitSummarySeq || dir !== displayDirectory.value) return;
    gitSummary.isRepo = Boolean(data.isRepo);
    gitSummary.branch = data.branch || "";
    if (!data.summaryOnly) {
      gitSummary.changedCount = data.entries.length;
    }
    gitSummary.prefix = data.prefix ?? "";
    gitSummary.repoRoot = data.repoRoot ?? "";
  } catch (error) {
    if (isAbortError(error) || seq !== gitSummarySeq || dir !== displayDirectory.value) return;
    gitSummary.isRepo = false;
    gitSummary.branch = "";
    gitSummary.changedCount = 0;
    gitSummary.prefix = "";
    gitSummary.repoRoot = "";
  }
}

watch(displayDirectory, () => {
  resetGitSummary();
});

watch(
  displayDirectory,
  dir => {
    if (!dir) return;
    if (!rightInspectorRef.value || !gitTabVisible.value) {
      void refreshGitSummary(dir);
    }
  },
  { flush: "post", immediate: true },
);

function onGitSummary(summary: GitSummary) {
  gitSummaryAbort?.abort();
  gitSummarySeq++;
  gitSummary.isRepo = summary.isRepo;
  gitSummary.branch = summary.branch;
  if (summary.changedCount !== undefined) {
    gitSummary.changedCount = summary.changedCount;
  }
  gitSummary.prefix = summary.prefix ?? "";
  gitSummary.repoRoot = summary.repoRoot ?? "";
}

function normalizeFsPath(raw: string): string {
  let normalized = raw.trim().replace(/\\/g, "/");
  if (/^\/\/wsl\$\//i.test(normalized)) {
    normalized = `//wsl.localhost/${normalized.slice(7)}`;
  }
  normalized = normalized.replace(/\/+$/, "");
  if (/^[a-zA-Z]:/.test(normalized) || normalized.startsWith("//")) {
    normalized = normalized.toLowerCase();
  }
  return normalized;
}

function isWithinPath(candidate: string, ancestor: string): boolean {
  const a = normalizeFsPath(ancestor);
  const c = normalizeFsPath(candidate);
  if (!a || !c) return false;
  return c === a || c.startsWith(`${a}/`);
}

function findRunningCheckoutKernels(targetDir: string): string[] {
  const kernels: string[] = [];
  const repoRoot = gitSummary.repoRoot;
  const matchesScope = (dir: string | undefined) => {
    if (!dir) return false;
    if (normalizeFsPath(dir) === normalizeFsPath(targetDir)) return true;
    return Boolean(repoRoot && isWithinPath(dir, repoRoot));
  };
  if (matchesScope(currentDirectory.value) && (Boolean(agentView.value?.isBusy()) || agentState.runningFiles.length > 0)) {
    kernels.push("Coda");
  }
  for (const store of allAcpStores) {
    const hasRunning = store.busyIds.value.some(sessionId => {
      const sessionDir = store.openSessions[sessionId]?.directory
        || Object.entries(store.sessionsByDirectory).find(([, list]) => list.some(item => item.sessionId === sessionId))?.[0];
      return matchesScope(sessionDir);
    });
    if (hasRunning) {
      kernels.push(acpVendorLabels[store.vendor]);
    }
  }
  return kernels;
}

async function beforeBranchCheckout(): Promise<boolean> {
  const dir = displayDirectory.value;
  if (!dir) return false;
  if (rightInspectorRef.value?.isDirty()) {
    toast.warning("右侧文件编辑器存在未保存修改，请先保存或放弃修改后再切换分支");
    return false;
  }
  const runningKernels = findRunningCheckoutKernels(dir);
  if (runningKernels.length > 0) {
    toast.warning(`当前工程或同仓库目录下仍有对话或后台任务正在执行（${runningKernels.join("、")}），请等待结束后再切换分支`);
    return false;
  }
  const trimmedPrefix = (gitSummary.prefix ?? "").replace(/\/+$/, "");
  const rootDiffers = Boolean(gitSummary.repoRoot)
    && normalizeFsPath(gitSummary.repoRoot!) !== normalizeFsPath(dir);
  if (trimmedPrefix || rootDiffers) {
    const scopeHint = trimmedPrefix ? `的子目录（${trimmedPrefix}）` : "的子目录";
    const repoHint = gitSummary.repoRoot ? `（${gitSummary.repoRoot}）` : "";
    const confirmed = await confirmDialog
      .confirm(
        `当前工程只是外层 Git 仓库${repoHint}${scopeHint}。切换分支会修改整个外层仓库的工作区文件，影响仓库根目录及同仓库下的其他目录，是否继续？`,
        "切换 Git 分支",
        {
          type: "warning",
          confirmButtonText: "继续切换",
          cancelButtonText: "取消",
        },
      )
      .catch(() => null);
    if (!confirmed) return false;
    // 弹窗确认期间复检未保存修改与运行回合，防止状态变化后误切分支。
    if (rightInspectorRef.value?.isDirty()) {
      toast.warning("右侧文件编辑器存在未保存修改，请先保存或放弃修改后再切换分支");
      return false;
    }
    const recheckKernels = findRunningCheckoutKernels(dir);
    if (recheckKernels.length > 0) {
      toast.warning(`当前工程或同仓库目录下仍有对话或后台任务正在执行（${recheckKernels.join("、")}），请等待结束后再切换分支`);
      return false;
    }
  }
  return true;
}

function onBranchSwitched(branch: string) {
  gitSummary.branch = branch;
  rightInspectorRef.value?.refreshAfterTurn();
  if ((!rightInspectorRef.value || !gitTabVisible.value) && displayDirectory.value) {
    void refreshGitSummary(displayDirectory.value);
  }
}

provide(remoteSessionKey, remoteSession);
// ACP 会话（agy / dsh）注入了远程工具包时，需主人授权的操作经远程事件流弹卡（A-D11），所以它们在线期间常驻事件流。
watch(
  () => !isGuidePreview.value
    && allAcpStores.some(store => Boolean(store.status.value?.connected && store.status.value.remoteToolkit)),
  on => {
    if (on) remoteSession.start();
  },
  { immediate: true },
);
const availableActions = computed(() => availableSlashActions(isGuidePreview.value));
const sessionSlashActions = computed(() => availableActions.value.map(({ id, name, title, description, keywords }) => ({
  name, title, description, keywords, run: () => onSearchCommand(id),
})));
provide(agentScopeKey, {
  kind: "project",
  surface: "harness",
  slashActions: () => sessionSlashActions.value,
  directory: () => currentDirectory.value || undefined,
  openBrowserInSidebar,
});

// ---- 镜像工程与远程 VPS 侧边栏状态联动 ----
// 工程的镜像状态：工程目录本身的同步优先，其次落在工程子目录里的
const mirrorOf = (directory: string) => syncStore.forProject(directory)[0];
const currentMirror = computed(() => (currentDirectory.value ? mirrorOf(currentDirectory.value) : undefined));
const pendingReviewMirrors = computed(() => (
  currentDirectory.value
    ? syncStore.forProject(currentDirectory.value).filter(item => item.counts.pendingReview > 0)
    : []
));
const mirrorPendingCount = computed(() =>
  pendingReviewMirrors.value.reduce((sum, item) => sum + item.counts.pendingReview, 0),
);
const mirrorReviewPopoverOpen = ref(false);

watch([activeKernel, currentDirectory, mirrorPendingCount], ([kernel, , count]) => {
  if (!isAcpKernel(kernel) || count <= 0) mirrorReviewPopoverOpen.value = false;
});

function openMirrorReview() {
  const target = pendingReviewMirrors.value[0];
  if (!target) return;
  mirrorReviewPopoverOpen.value = false;
  syncStore.openDetail(target.binding.bindingId, "review");
  if (effectiveNarrow.value) {
    inspectorTab.value = "remote";
    rightDrawerOpen.value = true;
    leftDrawerOpen.value = false;
  }
}
const toneOf = (directory: string): SyncTone => {
  const mirror = mirrorOf(directory);
  if (!mirror) return "offline";
  // 主机未连接时同步引擎可能还没来得及上报离线，这里按连接状态兜底显示灰点。
  return remoteSession.hostStates.value[mirror.binding.hostId]?.status === "connected" ? syncTone(mirror) : "offline";
};
const toneText = (directory: string) => {
  const mirror = mirrorOf(directory);
  return mirror ? stateLabel(mirror, toneOf(directory)) : "未连接";
};
const currentMirrorTitle = computed(() => {
  const mirror = currentMirror.value;
  if (!mirror) return "";
  return `镜像自 ${mirror.hostAlias}：${mirror.binding.remotePath}\n${toneText(currentDirectory.value)}`;
});
const overallTone = computed<SyncTone | "">(() => {
  const tones = syncStore.list.value.map(item => syncTone(item));
  for (const tone of ["error", "paused", "attention", "transferring", "pending"] as const) if (tones.includes(tone)) return tone;
  return tones.length ? (tones.includes("synced") ? "synced" : "offline") : "";
});
const reconnectTarget = computed(() => {
  if (isGuidePreview.value) return undefined;
  const mirror = currentMirror.value;
  if (!mirror) return undefined;
  return remoteSession.hostStates.value[mirror.binding.hostId]?.status === "connected" ? undefined : mirror;
});

function reconnectMirror(hostId: string) {
  if (hasWorkspace.value) {
    inspectorTab.value = "remote";
    expandRight();
  } else {
    emptyRemoteTab.value = "terminal";
    emptyRemoteOpen.value = true;
  }
  remoteSession.start();
  syncStore.pendingConnectHostId.value = hostId;
}

// 左 → 右对齐：切到镜像工程且主机在线时选中该主机的终端标签页。
function focusMirrorTerminal(directory: string) {
  const mirror = mirrorOf(directory);
  if (!mirror || remoteSession.hostStates.value[mirror.binding.hostId]?.status !== "connected") return;
  remoteSession.selectHost(mirror.binding.hostId);
}

// 中栏 CC 会话的「去终端」：打开右栏远程面并切到该会话的主机与终端（harnessTermViewDesign §6.3、§6.5）。
function openCcTerminal(hostId: string, terminalId: string) {
  inspectorTab.value = "remote";
  expandRight();
  remoteSession.start();
  remoteSession.selectTerminal(terminalId, hostId);
}

// 左栏「打开终端」（`TV-D19`）：先在中栏选中这个会话；终端开着就切过去，已结束或远端历史会话在原目录续接后打开新终端。
async function onOpenSessionTerminal(directory: string, file: string) {
  const tui = parseTuiFileKey(file);
  if (!tui) return;
  const session = ccStore.sessionById(tui.sessionId);
  if (!session) return;
  if (!ccStore.isOpen(session) && remoteSession.hostStates.value[session.hostId]?.status !== "connected") {
    const alias = remoteSession.hosts.value.find(item => item.hostId === session.hostId)?.alias;
    toast.warning(`${alias || "主机"} 未连接，连上后才能打开终端`);
    return;
  }
  await selectProjectSession(directory, file);
  const target = await ccStore.openInTerminal(tui.sessionId);
  if (target) openCcTerminal(target.hostId, target.terminalId);
}

function onOpenSessionTerminalFromDrawer(directory: string, file: string) {
  leftDrawerOpen.value = false;
  void onOpenSessionTerminal(directory, file);
}

// 左栏「仅结束终端」：只结束远程 TUI 会话所在的终端（受管 tmux 连同远端会话一起结束，CLI 随之退出），
// 会话留在左栏、记录由后端在终端结束后补同步进本机缓存，之后可「打开终端」在原目录续接（与 `TV-D18` 空闲自动结束同一效果）。
async function onCloseSessionTerminal(_directory: string, file: string) {
  const tui = parseTuiFileKey(file);
  const session = tui ? ccStore.sessionById(tui.sessionId) : undefined;
  const terminal = session ? ccStore.terminalOf(session) : undefined;
  if (!session || !terminal || !ccStore.isOpen(session)) {
    toast.warning("这个会话的终端已经结束");
    return;
  }
  const cliName = sessionAdapter(session) === "agy" ? "Antigravity" : "Claude Code";
  const working = terminal.agent.state === "working";
  const message = `${working ? `${cliName} 正在工作中，结束会中断当前回合。` : ""}结束后远端终端里的 ${cliName} 会退出，左栏照常保留这个会话，之后可用「打开终端」在原目录续接。`;
  try {
    await confirmDialog.confirm(message, "结束终端", { type: "warning", confirmButtonText: "结束终端" });
  } catch {
    return;
  }
  try {
    await closeTerminal(terminal.terminalId, "kill");
  } catch (error) {
    toast.error(remoteErrorMessage(error, "结束终端失败"));
  }
  await remoteSession.refresh();
}

// CC 草稿态还没有主机：打开右栏远程面添加主机。
function openRemoteForCc() {
  inspectorTab.value = "remote";
  expandRight();
  remoteSession.start();
  remoteSession.pendingAddHost.value = true;
}

// 从左栏删除中栏远程 TUI 会话（Claude Code / Antigravity，§6.2）：终端还开着时一并结束远端 CLI。
// 终端自己结束不走这里，会话照常留在左栏；远端的会话记录文件始终保留，删掉后仍可在新建时从远端历史续接。
async function closeCcSession(sessionId: string): Promise<boolean> {
  const item = ccStore.sessionById(sessionId);
  const isAgy = sessionAdapter(item) === "agy";
  const cliName = isAgy ? "Antigravity" : "Claude Code";
  const historyHint = isAgy ? "这台主机最近的 Antigravity 会话" : "此目录的历史会话";
  const running = Boolean(item && ccStore.isOpen(item));
  const message = running
    ? `删除后左栏不再列出这个会话，远端终端里的 ${cliName} 会一并结束。远端的会话记录保留，新建会话时可从「${historyHint}」续接。`
    : `删除后左栏不再列出这个会话。远端的会话记录保留，新建会话时可从「${historyHint}」续接。`;
  try {
    await confirmDialog.confirm(message, `删除 ${cliName} 会话`, { type: "warning", confirmButtonText: "删除" });
  } catch {
    return false;
  }
  try {
    await ccStore.remove(sessionId, running);
    return true;
  } catch (error) {
    toast.error(error instanceof Error && error.message ? error.message : "删除会话失败");
    return false;
  }
}

// 右栏跟随（§6.3）：中栏切到某个远程 TUI 会话时，右栏远程面正开着终端视图就切到该会话的终端；收起、在看文件或检视面时不动。
watch(
  () => (isRemoteTuiKernel(activeKernel.value) ? ccStore.activeSession.value?.terminalId : undefined),
  terminalId => {
    const session = ccStore.activeSession.value;
    if (!terminalId || !session || !remoteFaceOpen.value || inspectorTab.value !== "remote") return;
    remoteSession.selectTerminal(terminalId, session.hostId);
  },
);

// 收起右栏：放大态一并还原，免得收起后仍铺满。
function collapseRight() {
  if (effectiveNarrow.value) {
    void closeRightDrawer();
    return;
  }
  inspectorMaximized.value = false;
  maximizedChatOpen.value = false;
  rightCollapsed.value = true;
}

function toggleRemoteInspector() {
  if (isGuidePreview.value) return;
  if (remoteFaceOpen.value) {
    inspectorTab.value = lastLocalTab.value;
    return;
  }
  inspectorTab.value = lastRemoteTab.value;
  expandRight();
  remoteSession.start();
}

function toggleEmptyRemote() {
  emptyRemoteOpen.value = !emptyRemoteOpen.value;
  if (emptyRemoteOpen.value) remoteSession.start();
}

// 首页「连接远程 VPS」：打开远程标签；已有主机时弹出添加主机对话框，还没有主机时先展示本机 ~/.ssh/config 导入列表。
function openRemoteAdd() {
  emptyRemoteTab.value = "terminal";
  emptyRemoteOpen.value = true;
  remoteSession.pendingAddHost.value = true;
  remoteSession.start();
}

function onArchiveProject(directory: string) {
  const status = syncStore.worktreeProjects.value[normalizePath(directory)];
  if (status) syncStore.archiveRequest.value = { bindingId: status.binding.bindingId };
}

// 归档成功：正在看的就是它时先切回主工程，再移出工程列表；主工程的会话列表重读（并入了归档工程的会话）。
async function onWorktreeArchived(result: { localDirectory: string }, parentDirectory: string) {
  const archived = displayProjects.value.find(item => samePath(item.directory, result.localDirectory))?.directory ?? result.localDirectory;
  const parent = displayProjects.value.find(item => samePath(item.directory, parentDirectory))?.directory ?? parentDirectory;
  if (currentDirectory.value === archived) await activateDirectory(parent);
  if (currentDirectory.value !== archived) removeProjectRecord(archived);
  refreshAllProjectSessions();
}

// 左侧对话经工具归档的工作树工程：与归档对话框同样移出工程列表（当前在它上面时先切回主工程）。
watch(() => syncStore.toolArchived.value, async event => {
  if (!event) return;
  syncStore.toolArchived.value = null;
  await onWorktreeArchived(event, event.parentDirectory);
});

// 左侧对话经工具新建的工作树工程：加入工程列表（不切换当前工程），并提示可切过去。
watch(() => syncStore.toolProject.value, async event => {
  if (!event) return;
  syncStore.toolProject.value = null;
  const keep = currentDirectory.value;
  try {
    await workspaceStore.addProject(event.localDirectory);
    // addProject 会把仓库里记的「当前工程」改成新工程：再登记一次当前工程，重启后仍恢复到原来的工程
    if (keep) await workspaceStore.addProject(keep);
  } catch {
    // 目录校验失败时只给提示，不加入列表
  }
  toast.info({
    message: `对话已建立工作树工程 ${event.branch ?? projectBaseName(event.localDirectory)}，点此切换过去`,
    duration: 8000,
    showClose: true,
    onClick: () => void activateDirectory(event.localDirectory),
  });
});

// 同步界面经这里切换左侧工作区、打开某个工程的会话（远程终端标签跳到联调会话）、向左侧对话发消息。
const openWorkspaceHook = async (directory: string) => {
  if (switchingDirectory.value) return false;
  await activateDirectory(directory);
  return currentDirectory.value === directory;
};
const openSessionHook = async (directory: string, file: string) => {
  if (switchingDirectory.value) return false;
  await selectProjectSession(directory, file);
  return currentDirectory.value === directory;
};
const sendHook = (text: string) => agentView.value?.send?.(text) ?? false;
syncStore.hooks.openWorkspace = openWorkspaceHook;
syncStore.hooks.openSession = openSessionHook;
syncStore.hooks.send = sendHook;

// 远程联调（设计 harnessRemoteLinkDesign §9.2）：远端来信由本页代办投递到联调会话；开启弹窗读当前会话作默认联调会话。
const linkStore = useLinkStore();
const linkHooks: Parameters<typeof linkStore.registerHooks>[0] = {
  sendLink: link => (activeKernel.value === "codacli" ? agentView.value?.sendLink?.(link) ?? false : false),
  currentSession: () => (currentDirectory.value && activeKernel.value === "codacli" && !agentState.parentFile
    ? { directory: currentDirectory.value, file: agentState.sessionFile, title: agentState.name }
    : null),
  // 与左栏点选同一条路：跨工程时等新工程的历史载完再选中，停在 agy 会话时切回 codacli
  openSession: async (directory, file) => {
    if (switchingDirectory.value) return false;
    await selectProjectSession(directory, file);
    return currentDirectory.value === directory;
  },
};
const unregisterLinkHooks = linkStore.registerHooks(linkHooks);

watch(currentDirectory, directory => {
  syncStore.workspaceDirectory.value = directory;
  focusMirrorTerminal(directory);
  if (directory && isAcpKernel(activeKernel.value) && !pendingProjectAction.value) {
    void prepareAcpDraft(directory);
  }
}, { immediate: true });
// 远程面板点终端标签时据此找到绑定所属的工程（绑定可落在工程子目录里）。
watch(() => displayProjects.value.map(item => item.directory), directories => {
  syncStore.projectDirectories.value = directories;
}, { immediate: true });

// 空态远程侧边栏开着时打开本地工程（如先连上 VPS 再打开工程），切入三栏右栏对应远程页保持衔接。
watch(hasWorkspace, (opened, prev) => {
  if (opened && !prev && emptyRemoteOpen.value) {
    inspectorTab.value = emptyRemoteTab.value === "files" ? "remoteFiles" : "remote";
    expandRight();
    emptyRemoteOpen.value = false;
  }
});

/** 已绑定工作区条目（仅同步绑定）：连上远程主机后默认只按工作区批量读取前 10 条主会话。 */
function boundRemoteWorkspaceEntries(): BoundWorkspaceEntry[] {
  const entries: BoundWorkspaceEntry[] = [];
  const dirs = new Set<string>(displayProjects.value.map(item => item.directory));
  if (currentDirectory.value) dirs.add(currentDirectory.value);
  for (const directory of dirs) {
    for (const item of syncStore.forProject(directory)) {
      const cwd = item.binding.remotePath?.trim();
      if (item.binding.hostId && cwd?.startsWith("/")) {
        entries.push({ project: directory, hostId: item.binding.hostId, cwd });
      }
    }
  }
  return entries;
}

/** 点击某工程「展开更多」时纳入的全部远端目录（绑定工作区 + 已保存执行位置 + 索引记录）。 */
function expandedRemoteTargetsFor(directory: string): RemoteHistoryTarget[] {
  if (!directory) return [];
  const targets: RemoteHistoryTarget[] = [];
  for (const item of syncStore.forProject(directory)) {
    const cwd = item.binding.remotePath?.trim();
    if (item.binding.hostId && cwd?.startsWith("/")) {
      targets.push({ hostId: item.binding.hostId, cwd });
    }
  }
  try {
    const saved = JSON.parse(localStorage.getItem(`coda.harness.cc.location:${directory}`) ?? "{}") as { hostId?: string; cwd?: string };
    if (saved.hostId && typeof saved.cwd === "string" && saved.cwd.trim().startsWith("/")) {
      targets.push({ hostId: saved.hostId, cwd: saved.cwd.trim() });
    }
  } catch {
    // 忽略损坏的本地执行位置缓存
  }
  for (const session of ccStore.sessionsForProject(directory)) {
    if (session.hostId && session.cwd.startsWith("/")) {
      targets.push({ hostId: session.hostId, cwd: session.cwd });
    }
  }
  return targets;
}

function syncAllBoundRemoteHistory(force = false) {
  if (isGuidePreview.value && !currentDirectory.value) return;
  ccStore.syncBoundHistories(boundRemoteWorkspaceEntries(), {
    activeProject: currentDirectory.value,
    force,
  });
}

function onExpandProjectMore(directory: string) {
  if (!directory || (isGuidePreview.value && !currentDirectory.value)) return;
  for (const store of allAcpStores) void store.loadDirectorySessions(directory, { expand: true, allowUnknown: true });
  void ccStore.expandProjectHistory(directory, expandedRemoteTargetsFor(directory));
}

const hasMoreSessionsByDirectory = computed<Readonly<Record<string, boolean>>>(() => {
  if (!currentDirectory.value && isGuidePreview.value) return {};
  const map: Record<string, boolean> = {};
  for (const project of displayProjects.value) {
    const dir = project.directory;
    if (allAcpStores.some(store => store.hasMoreForDirectory(dir)) || ccStore.hasMoreForProject(dir)) {
      map[dir] = true;
    }
  }
  return map;
});

const loadingMoreSessionsByDirectory = computed<Readonly<Record<string, boolean>>>(() => {
  const map: Record<string, boolean> = {};
  for (const project of displayProjects.value) {
    const dir = project.directory;
    if (allAcpStores.some(store => store.loadingMoreByDirectory[dir]) || ccStore.loadingMoreByProject[dir]) {
      map[dir] = true;
    }
  }
  return map;
});

const remoteHistoryWatchKey = computed(() => {
  if (isGuidePreview.value && !currentDirectory.value) return "";
  const connected = Object.entries(remoteSession.hostStates.value)
    .filter(([, state]) => state.status === "connected")
    .map(([id]) => id)
    .sort()
    .join(",");
  const bindings = boundRemoteWorkspaceEntries()
    .map(entry => `${entry.project}|${entry.hostId}:${entry.cwd.replace(/\/+$/, "") || "/"}`)
    .sort()
    .join(";");
  return `${connected}#${currentDirectory.value}#${bindings}`;
});

let remoteHistoryTimer: ReturnType<typeof setTimeout> | undefined;
watch(
  remoteHistoryWatchKey,
  () => {
    if (remoteHistoryTimer) clearTimeout(remoteHistoryTimer);
    remoteHistoryTimer = setTimeout(() => {
      syncAllBoundRemoteHistory(false);
    }, 120);
  },
  { immediate: true },
);

// 各供应商就绪（已探测到且已认证）后读取各工程的历史会话；若当前正停在该内核的空态则自动补建草稿。
for (const store of allAcpStores) {
  watch(
    () => store.status.value?.available && store.status.value.authState === "authenticated",
    authenticated => {
      if (!authenticated || (isGuidePreview.value && !currentDirectory.value)) return;
      for (const project of displayProjects.value) {
        void store.loadDirectorySessions(project.directory);
      }
      if (activeKernel.value === store.kernel && currentDirectory.value && !store.activeSessionId.value) {
        void prepareAcpDraft(currentDirectory.value, store);
      }
    },
  );
}

async function loadProjectSessions(directory: string) {
  if (!directory || (isGuidePreview.value && !currentDirectory.value)) return;
  const seq = (sessionLoadSeq.get(directory) ?? 0) + 1;
  sessionLoadSeq.set(directory, seq);
  loadingDirectories[directory] = true;
  try {
    const { data } = await axios.get<{ code: number; data?: HarnessAgentHistory[]; message?: string }>("/api/agent/list", {
      params: { directory },
      headers: { "x-coda-workspace": "1" },
    });
    if (sessionLoadSeq.get(directory) !== seq) return;
    if (data.code === 200 && Array.isArray(data.data)) {
      sessionsByDirectory[directory] = data.data;
    }
    for (const store of allAcpStores) void store.loadDirectorySessions(directory);
  } catch {
    if (sessionLoadSeq.get(directory) === seq && !(directory in sessionsByDirectory)) {
      sessionsByDirectory[directory] = [];
    }
  } finally {
    if (sessionLoadSeq.get(directory) === seq) {
      loadingDirectories[directory] = false;
    }
  }
}

function refreshAllProjectSessions() {
  if (isGuidePreview.value && !currentDirectory.value) return;
  for (const project of displayProjects.value) {
    void loadProjectSessions(project.directory);
  }
}

function onAgentStateChange(state: HarnessAgentState) {
  agentState.name = state.name;
  agentState.sessionFile = state.sessionFile;
  agentState.parentFile = state.parentFile;
  agentState.subAgents = state.subAgents;
  agentState.history = state.history;
  agentState.runningFiles = state.runningFiles;
  agentState.loading = state.loading;
  agentState.historyLoading = state.historyLoading;
  agentState.initialized = state.initialized;
  // 切换工程加载中不覆写已缓存列表，避免目标工程会话列表闪烁消失。
  if (currentDirectory.value && (state.initialized || (!state.loading && !state.historyLoading && state.history.length > 0))) {
    sessionsByDirectory[currentDirectory.value] = [...state.history];
  }
}

function onAgentTurnSettled() {
  linkStore.pump();
  rightInspectorRef.value?.refreshAfterTurn();
  if ((!rightInspectorRef.value || !gitTabVisible.value) && currentDirectory.value) {
    void refreshGitSummary(currentDirectory.value);
  }
  if (currentDirectory.value) void loadProjectSessions(currentDirectory.value);
}

async function startTitleEdit() {
  if (activeKernel.value !== "codacli" || !currentDirectory.value || !agentState.sessionFile || agentState.parentFile) return;
  titleDraft.value = agentState.name;
  editingTitle.value = true;
  await nextTick();
  titleInputRef.value?.select?.();
}

function commitTitleEdit(event: Event) {
  if (!editingTitle.value || (event instanceof KeyboardEvent && event.isComposing)) return;
  const value = titleDraft.value.trim();
  if (value && agentState.sessionFile && !agentState.parentFile) {
    void agentView.value?.renameConversation?.(agentState.sessionFile, value);
  }
  editingTitle.value = false;
}

function selectSubAgentFromPopover(file: string) {
  subAgentsVisible.value = false;
  void agentView.value?.selectConversation?.(file);
}

function formatForkSource(from: NonNullable<AgentSubAgent["forkedFrom"]>): string {
  return from.leafId ? `节点 ${from.leafId.slice(0, 8)}` : from.file;
}

function forkSourceTitle(item: AgentSubAgent): string {
  if (!item.forkedFrom) return "分叉自当前对话上下文";
  return item.forkedFrom.leafId
    ? `来源文件 ${item.forkedFrom.file} · 节点 ${item.forkedFrom.leafId}`
    : `来源文件 ${item.forkedFrom.file}`;
}

const pendingAcpDrafts = new WeakMap<AcpSessionStore, { directory: string; promise: Promise<void> }>();

async function prepareAcpDraft(directory: string, store: AcpSessionStore | null = activeAcpStore.value) {
  if (!directory || !store) return;
  const reusable = Object.values(store.openSessions).find(
    item => samePath(item.directory, directory)
      && store.isDraft(item.sessionId)
      && item.messages.length === 0
      && !item.running,
  );
  if (reusable) {
    store.selectSession(reusable.sessionId);
    return;
  }
  const inflight = pendingAcpDrafts.get(store);
  if (inflight && samePath(inflight.directory, directory)) {
    await inflight.promise;
    return;
  }
  const task = (async () => {
    store.clearActiveDraft();
    // 版本不在支持表内的 dsh 不启动，中栏停在版本引导卡。
    if (store.versionBlocked.value) return;
    const status = (!store.status.value || !store.status.value.connected)
      ? await store.refreshStatus(true)
      : store.status.value;
    if (!samePath(currentDirectory.value, directory) || activeKernel.value !== store.kernel) return;
    if (status?.available && status.authState === "authenticated" && !store.versionBlocked.value) {
      await store.createSession(directory);
    }
  })();
  const entry = { directory, promise: task };
  pendingAcpDrafts.set(store, entry);
  try {
    await task;
  } finally {
    if (pendingAcpDrafts.get(store) === entry) pendingAcpDrafts.delete(store);
  }
}

function kernelSwitchTitle(target: HarnessKernelId): string {
  if (target === "acp:agy" && acpAuthRequired.value) {
    return "本机已检测到 agy，尚未登录官方 Antigravity 账号（点击查看登录引导）";
  }
  if (target === "acp:codex" && codexAuthRequired.value) {
    return "本机已检测到 codex，尚未登录 Codex 账号（点击查看登录引导或启用 Coda 模型）";
  }
  const label = target === "acp:agy"
    ? "官方 Antigravity (本机 ACP)"
    : target === "acp:dsh"
      ? "DeepSeek Harness（本机）"
      : target === "acp:codex"
        ? "Codex（本机）"
        : target === "tui:agy"
          ? "远程 Antigravity (TUI)"
          : target === "tui:claudeCode"
            ? "远程 Claude Code"
            : "Coda (codacli)";
  if (activeKernel.value === target) return `当前会话使用 ${label} 内核`;
  return isCurrentSessionDraft.value ? `切换到 ${label} 内核` : `切换到 ${label} 内核并新建对话`;
}

function selectAgyKernel() {
  if (activeKernel.value === "acp:agy" || activeKernel.value === "tui:agy") return;
  selectKernel(agySwitchTarget.value);
}

function selectKernel(target: HarnessKernelId, rememberAgyPreference = false) {
  if (rememberAgyPreference && (target === "acp:agy" || target === "tui:agy")) {
    preferredAgyKernel.value = target;
  }
  if (activeKernel.value === target) return;
  const wasDraft = isCurrentSessionDraft.value;
  activeKernel.value = target;
  if (isAcpKernel(target)) {
    if (currentDirectory.value) void prepareAcpDraft(currentDirectory.value);
    return;
  }
  if (isRemoteTuiKernel(target)) {
    ccStore.clearActive();
    remoteSession.start();
    return;
  }
  if (!wasDraft || agentState.sessionFile) {
    void agentView.value?.newConversation?.();
  }
}

function focusActiveInput() {
  if (isAcpKernel(activeKernel.value)) acpViewRef.value?.focusInput?.();
  else if (isRemoteTuiKernel(activeKernel.value)) ccViewRef.value?.focusInput?.();
  else agentView.value?.focusInput?.();
}

async function onNewChat() {
  if (!currentDirectory.value) return;
  if (effectiveNarrow.value && rightDrawerOpen.value && !(await closeRightDrawer())) return;
  searchModalVisible.value = false;
  leftDrawerOpen.value = false;
  subAgentsVisible.value = false;
  editingTitle.value = false;
  if (!effectiveNarrow.value && inspectorMaximized.value && !maximizedChatOpen.value) {
    maximizedChatOpen.value = true;
  }
  const directory = currentDirectory.value;
  const kernel = activeKernel.value;
  if (isAcpKernel(kernel)) {
    await prepareAcpDraft(directory);
  } else if (isRemoteTuiKernel(kernel)) {
    ccStore.clearActive();
  } else {
    await agentView.value?.newConversation?.();
  }
  await nextTick();
  if (!isPageActive() || !samePath(currentDirectory.value, directory) || activeKernel.value !== kernel) return;
  focusActiveInput();
}

function onNewChatFromDrawer() {
  leftDrawerOpen.value = false;
  void onNewChat();
}

function onNewChatInProject(directory: string) {
  if (!directory) return;
  if (directory === currentDirectory.value) {
    pendingProjectAction.value = null;
    void onNewChat();
    return;
  }
  pendingProjectAction.value = { kind: "newChat", directory };
  void activateDirectory(directory);
}

function onNewChatInProjectFromDrawer(directory: string) {
  leftDrawerOpen.value = false;
  onNewChatInProject(directory);
}

function onRefreshSessions() {
  void agentView.value?.loadHistory?.(false);
  void ccStore.load();
  refreshAllProjectSessions();
  syncAllBoundRemoteHistory(true);
  const acpDir = currentDirectory.value || displayProjects.value[0]?.directory;
  if (acpDir) {
    const inList = displayProjects.value.some(item => item.directory === acpDir);
    for (const store of allAcpStores) {
      if (!inList || store.status.value?.authState === "unknown") {
        void store.loadDirectorySessions(acpDir, { allowUnknown: true });
      }
    }
  }
}

function onSelectSession(file: string) {
  const tui = parseTuiFileKey(file);
  if (tui) {
    activeKernel.value = tui.adapter === "agy" ? "tui:agy" : "tui:claudeCode";
    ccStore.select(tui.sessionId);
    remoteSession.start();
    void nextTick(() => ccViewRef.value?.scrollToBottom?.());
    return;
  }
  const acp = parseAcpTarget(file);
  if (acp && currentDirectory.value) {
    activeKernel.value = acp.kernel;
    void acp.store.openSession(currentDirectory.value, acp.sessionId);
    void nextTick(() => acpViewRef.value?.scrollToBottom?.());
    return;
  }
  activeKernel.value = "codacli";
  void agentView.value?.selectConversation?.(file);
}

function onSelectSessionFromDrawer(file: string) {
  leftDrawerOpen.value = false;
  onSelectSession(file);
}

function onSelectProjectSession(directory: string, file: string) {
  void selectProjectSession(directory, file);
}

async function selectProjectSession(directory: string, file: string) {
  if (!directory || !file) return;
  if (directory === currentDirectory.value) {
    pendingProjectAction.value = null;
    onSelectSession(file);
    return;
  }
  pendingProjectAction.value = { kind: "select", directory, file };
  // ACP 会话趁切换工程的同时先向后端载入，切过去后直接合并到这次请求。
  const acp = parseAcpTarget(file);
  if (acp) acp.store.prefetchSession(directory, acp.sessionId);
  await activateDirectory(directory);
}

function onSelectProjectSessionFromDrawer(directory: string, file: string) {
  leftDrawerOpen.value = false;
  onSelectProjectSession(directory, file);
}

function onRenameSession(file: string, name: string) {
  void agentView.value?.renameConversation?.(file, name);
}

async function onRenameProjectSession(directory: string, file: string, name: string) {
  if (!directory || !file) return;
  if (directory === currentDirectory.value) {
    onRenameSession(file, name);
    return;
  }
  const nextName = name.trim();
  if (!nextName || nextName.length > 80) return;
  try {
    const headers: Record<string, string> = { "x-coda-workspace": "1" };
    const lease = leaseClientId?.();
    if (lease) headers["x-coda-lease"] = lease;
    const { data } = await axios.patch<{ code: number; data?: { name: string }; message?: string }>(
      "/api/agent/rename",
      { directory, sessionFile: file, name: nextName },
      { headers },
    );
    if (data.code !== 200) throw new Error(data.message || "重命名对话失败");
    const list = sessionsByDirectory[directory];
    if (list) {
      const target = list.find(item => item.file === file);
      if (target) target.name = data.data?.name ?? nextName;
    }
  } catch (error) {
    toast.error(axios.isAxiosError(error)
      ? error.response?.data?.message || "重命名对话失败"
      : error instanceof Error ? error.message : "重命名对话失败");
  }
}

function prunePinnedSession(directory: string, file: string) {
  const list = pinnedSessions.value[directory];
  if (!list || !list.includes(file)) return;
  const nextList = list.filter(item => item !== file);
  const nextMap = { ...pinnedSessions.value };
  if (nextList.length) nextMap[directory] = nextList;
  else delete nextMap[directory];
  pinnedSessions.value = nextMap;
  saveStringMap(pinnedSessionsStorageKey, nextMap);
}

function setArchivedExternalSession(directory: string, file: string, archived: boolean) {
  const current = archivedExternalSessions.value[directory] ?? [];
  const exists = current.includes(file);
  if (exists === archived) return;
  const nextList = archived ? [file, ...current] : current.filter(item => item !== file);
  const nextMap = { ...archivedExternalSessions.value };
  if (nextList.length) nextMap[directory] = nextList;
  else delete nextMap[directory];
  archivedExternalSessions.value = nextMap;
  saveStringMap(archivedSessionsStorageKey, nextMap);
}

function pruneArchivedExternalSession(directory: string, file: string) {
  setArchivedExternalSession(directory, file, false);
}

function archiveToastKey(directory: string, file: string): string {
  return `${directory}\0${file}`;
}

function dismissArchiveToast(directory?: string, file?: string) {
  if (directory && file) {
    const key = archiveToastKey(directory, file);
    const handle = archiveToasts.get(key);
    if (handle) {
      archiveToasts.delete(key);
      handle.close();
    }
    return;
  }
  if (directory) {
    const prefix = `${directory}\0`;
    for (const [key, handle] of archiveToasts.entries()) {
      if (key.startsWith(prefix)) {
        archiveToasts.delete(key);
        handle.close();
      }
    }
    return;
  }
  for (const handle of archiveToasts.values()) {
    handle.close();
  }
  archiveToasts.clear();
}

function showArchiveUndoToast(directory: string, file: string, onUndo: () => Promise<void> | void) {
  const key = archiveToastKey(directory, file);
  dismissArchiveToast(directory, file);
  if (!toast.archive) {
    toast.success("已归档对话");
    return;
  }
  const handle = toast.archive({
    onUndo: async () => {
      archiveToasts.delete(key);
      await onUndo();
    },
    onComplete: () => {
      archiveToasts.delete(key);
    },
  });
  archiveToasts.set(key, handle);
}

function updateCachedCodacliArchive(directory: string, file: string, archived: boolean) {
  const list = sessionsByDirectory[directory];
  if (!list || !list.some(item => item.file === file)) return;
  sessionsByDirectory[directory] = list.map(item => (item.file === file ? { ...item, archived } : item));
}

async function patchCodacliArchive(directory: string, file: string, archived: boolean) {
  const headers: Record<string, string> = { "x-coda-workspace": "1" };
  const lease = leaseClientId?.();
  if (lease) headers["x-coda-lease"] = lease;
  const { data } = await axios.patch<{ code: number; data?: { file: string; archived: boolean }; message?: string }>(
    "/api/agent/archive",
    { directory, sessionFile: file, archived },
    { headers },
  );
  if (data.code !== 200) throw new Error(data.message || (archived ? "归档对话失败" : "取消归档失败"));
  return { file: data.data?.file ?? file, archived: data.data?.archived ?? archived };
}

async function onArchiveProjectSession(directory: string, file: string, archived: boolean) {
  if (!directory || !file || (isGuidePreview.value && !currentDirectory.value)) return;
  const isExternal = Boolean(isAcpFileKey(file) || parseTuiFileKey(file));
  const running = displayRunningFiles.value.includes(file)
    && (directory === currentDirectory.value || isExternal);
  if (archived && running) {
    toast.warning("对话正在进行中，请等待结束后再归档");
    return;
  }

  if (isExternal) {
    const wasCurrent = directory === currentDirectory.value && file === displaySessionFile.value;
    setArchivedExternalSession(directory, file, archived);
    dismissArchiveToast(directory, file);
    if (archived) {
      clearUnreadSession(directory, file);
      if (wasCurrent) {
        const acp = parseAcpTarget(file);
        if (acp) acp.store.clearActiveDraft();
        else ccStore.clearActive();
      }
      showArchiveUndoToast(directory, file, () => {
        setArchivedExternalSession(directory, file, false);
        if (wasCurrent && currentDirectory.value === directory && isCurrentSessionDraft.value) {
          onSelectSession(file);
        }
      });
    } else {
      toast.success("已恢复对话");
    }
    return;
  }

  const knownToAgent = directory === currentDirectory.value
    && (agentState.history.some(item => item.file === file)
      || agentState.sessionFile === file
      || agentState.parentFile === file);
  if (knownToAgent && agentView.value?.archiveConversation) {
    dismissArchiveToast(directory, file);
    const ok = await agentView.value.archiveConversation(file, archived);
    if (ok !== false) {
      updateCachedCodacliArchive(directory, file, archived);
      if (archived) clearUnreadSession(directory, file);
    }
    return;
  }

  if (!/^[\w-]+\.jsonl$/.test(file)) {
    toast.error("对话文件名无效");
    return;
  }
  try {
    const result = await patchCodacliArchive(directory, file, archived);
    updateCachedCodacliArchive(directory, file, result.archived);
    dismissArchiveToast(directory, file);
    if (result.archived) {
      clearUnreadSession(directory, file);
      showArchiveUndoToast(directory, file, async () => {
        try {
          const restored = await patchCodacliArchive(directory, file, false);
          updateCachedCodacliArchive(directory, file, restored.archived);
          if (directory === currentDirectory.value) {
            void agentView.value?.loadHistory?.(false);
          }
        } catch (error) {
          toast.error(axios.isAxiosError(error)
            ? error.response?.data?.message || "取消归档失败"
            : error instanceof Error ? error.message : "取消归档失败");
          throw error;
        }
      });
    } else {
      toast.success("已恢复对话");
    }
  } catch (error) {
    toast.error(axios.isAxiosError(error)
      ? error.response?.data?.message || (archived ? "归档对话失败" : "取消归档失败")
      : error instanceof Error ? error.message : (archived ? "归档对话失败" : "取消归档失败"));
  }
}

function onTogglePinProject(directory: string) {
  if (!directory) return;
  const exists = pinnedProjects.value.includes(directory);
  const next = exists
    ? pinnedProjects.value.filter(item => item !== directory)
    : [directory, ...pinnedProjects.value];
  pinnedProjects.value = next;
  saveStringArray(pinnedProjectsStorageKey, next);
}

function onTogglePinSession(directory: string, file: string) {
  if (!directory || !file) return;
  const current = pinnedSessions.value[directory] ?? [];
  const exists = current.includes(file);
  const nextList = exists
    ? current.filter(item => item !== file)
    : [file, ...current];
  const nextMap = { ...pinnedSessions.value };
  if (nextList.length) nextMap[directory] = nextList;
  else delete nextMap[directory];
  pinnedSessions.value = nextMap;
  saveStringMap(pinnedSessionsStorageKey, nextMap);
}

function onReorderProject(dragDirectory: string, targetDirectory: string, position: "before" | "after") {
  if (!dragDirectory || !targetDirectory || dragDirectory === targetDirectory) return;
  const baseOrder = stableProjectOrder.value.length
    ? [...stableProjectOrder.value]
    : displayProjects.value.map(item => item.directory);
  const filtered = baseOrder.filter(dir => dir !== dragDirectory);
  const targetIdx = filtered.indexOf(targetDirectory);
  if (targetIdx < 0) return;
  const insertAt = position === "before" ? targetIdx : targetIdx + 1;
  filtered.splice(insertAt, 0, dragDirectory);
  stableProjectOrder.value = filtered;
  saveStringArray(projectOrderStorageKey, filtered);
}

// 删除失败或被拒绝时由删除方提示原因，置顶与归档记录只在删掉后清理。
async function onRemoveSession(file: string) {
  const directory = currentDirectory.value;
  const tui = parseTuiFileKey(file);
  if (tui) {
    if (await closeCcSession(tui.sessionId) && directory) {
      dismissArchiveToast(directory, file);
      prunePinnedSession(directory, file);
      pruneArchivedExternalSession(directory, file);
      clearUnreadSession(directory, file);
    }
    return;
  }
  const acp = parseAcpTarget(file);
  let removed: boolean | void;
  if (acp) {
    removed = await acp.store.closeSession(acp.sessionId);
  } else {
    const view = agentView.value;
    if (!view?.removeConversation) {
      toast.warning("对话视图还没准备好，请稍后再删除");
      return;
    }
    removed = await view.removeConversation(file);
    // 左栏列表另行刷新，可能有对话视图历史里没有的会话：删掉后本页列表也去掉它。
    const list = directory ? sessionsByDirectory[directory] : undefined;
    if (removed !== false && directory && list) sessionsByDirectory[directory] = list.filter(item => item.file !== file);
  }
  if (removed !== false && directory) {
    dismissArchiveToast(directory, file);
    prunePinnedSession(directory, file);
    pruneArchivedExternalSession(directory, file);
    clearUnreadSession(directory, file);
  }
}

async function onRemoveProjectSession(directory: string, file: string) {
  if (!directory || !file) return;
  const tui = parseTuiFileKey(file);
  if (tui) {
    if (await closeCcSession(tui.sessionId)) {
      dismissArchiveToast(directory, file);
      prunePinnedSession(directory, file);
      pruneArchivedExternalSession(directory, file);
      clearUnreadSession(directory, file);
    }
    return;
  }
  const acp = parseAcpTarget(file);
  if (acp) {
    if (await acp.store.closeSession(acp.sessionId)) {
      dismissArchiveToast(directory, file);
      prunePinnedSession(directory, file);
      pruneArchivedExternalSession(directory, file);
      clearUnreadSession(directory, file);
    }
    return;
  }
  if (directory === currentDirectory.value) {
    await onRemoveSession(file);
    return;
  }
  if (!/^[\w-]+\.jsonl$/.test(file)) {
    toast.error("对话文件名无效");
    return;
  }
  try {
    await useWorkspaceFiles(directory).remove(`.agent/sessions/${file}`);
    const list = sessionsByDirectory[directory];
    if (list) sessionsByDirectory[directory] = list.filter(item => item.file !== file);
    dismissArchiveToast(directory, file);
    prunePinnedSession(directory, file);
    clearUnreadSession(directory, file);
  } catch (error) {
    toast.error(axios.isAxiosError(error)
      ? error.response?.data?.message || "移除历史对话失败"
      : error instanceof Error ? error.message : "移除历史对话失败");
  }
}

function clearActiveRecent(directory: string) {
  if (activeRecentDirectory.value === directory) activeRecentDirectory.value = null;
}

function exitPage() {
  if (isStandaloneApp) return;
  void exitHarness();
}

async function confirmProjectSwitch(): Promise<boolean> {
  const dirty = Boolean(rightInspectorRef.value?.isDirty());
  const busy = Boolean(agentView.value?.isBusy());
  if (!dirty && !busy) return true;
  const message = dirty && busy
    ? "右侧文件编辑器存在未保存修改，且当前工程仍有对话或会话目标正在推进中，切换工程将放弃未保存修改并立即暂停当前运行，是否继续？"
    : dirty
      ? "右侧文件编辑器存在未保存修改，切换工程将放弃这些修改，是否继续？"
      : "当前工程仍有对话或会话目标正在推进中，切换工程后将立即暂停当前运行，是否继续？";
  const confirmButtonText = dirty && busy
    ? "放弃修改并暂停切换"
    : dirty
      ? "放弃修改并切换"
      : "暂停并切换";
  const confirmed = await confirmDialog
    .confirm(message, "切换工程", {
      type: "warning",
      confirmButtonText,
      cancelButtonText: "取消",
    })
    .catch(() => null);
  return Boolean(confirmed);
}

let pendingSwitchConfirm: Promise<boolean> | null = null;
async function activateDirectory(path: string, silent = false) {
  if (!path || switchingDirectory.value || pendingSwitchConfirm) return;
  if (!silent && path !== currentDirectory.value) {
    pendingSwitchConfirm = confirmProjectSwitch().finally(() => {
      pendingSwitchConfirm = null;
    });
    const ok = await pendingSwitchConfirm;
    if (!ok) {
      pendingProjectAction.value = null;
      return;
    }
  }
  switchingDirectory.value = true;
  try {
    const opened = await workspaceStore.addProject(path);
    if (opened.project.directory !== currentDirectory.value && agentView.value?.isBusy()) {
      agentView.value.stopAll?.();
    }
    currentDirectory.value = opened.project.directory;
    if (pendingProjectAction.value && samePath(pendingProjectAction.value.directory, path)) {
      pendingProjectAction.value = { ...pendingProjectAction.value, directory: opened.project.directory };
    }
  } catch (error) {
    pendingProjectAction.value = null;
    if (silent) {
      if (currentDirectory.value && agentView.value?.isBusy()) agentView.value.stopAll?.();
      currentDirectory.value = "";
    } else {
      toast.error(error instanceof Error ? error.message : "打开项目文件夹失败");
    }
  } finally {
    switchingDirectory.value = false;
  }
}

// 更新先征求同意，其他窗口确认期间的输入变化会撤销本轮同意。日常离开不复用更新的确认。
const updateApproval = ref<string>();
watch(
  () => updateApproval.value && [
    rightInspectorRef.value?.dirtyRevision(), ccViewRef.value?.draftRevision,
    ccStore.unsent, ccStore.drafts, ccStore.sendingKeys, agentView.value?.isBusy(),
  ],
  (current, previous) => {
    if (current && previous) updateApproval.value = undefined;
  },
  { deep: true, flush: "sync" },
);
async function leaveGuard(update?: { id: string; commit: boolean }, signal?: AbortSignal): Promise<boolean> {
  if (update?.commit) {
    if (signal?.aborted || pendingLeaveConfirm || updateApproval.value !== update.id) return false;
  } else {
    updateApproval.value = undefined;
    if (update) updateApproval.value = update.id;
    if (!(await confirmLeave()) || signal?.aborted) {
      updateApproval.value = undefined;
      return false;
    }
    if (update) return updateApproval.value === update.id;
  }
  updateApproval.value = undefined;
  // 主窗在实际卸载时暂停，导航失败时继续工作。独立 App 和模块窗口重启时可能没有卸载回调。
  if (isStandaloneApp && agentView.value?.isBusy()) agentView.value.stopAll?.();
  return true;
}

let pendingLeaveConfirm: Promise<boolean> | null = null;
// 当前输入在组件内，切走的草稿、待取回消息与发送中的请求由本页共用的终端 store 保管。
async function confirmLeave(): Promise<boolean> {
  if (pendingLeaveConfirm) return pendingLeaveConfirm;
  const dirty = Boolean(rightInspectorRef.value?.isDirty());
  const busy = Boolean(agentView.value?.isBusy());
  const drafts = ccStore.unsent.size || ccStore.drafts.size || ccStore.sendingKeys.size || ccViewRef.value?.hasDraft();
  if (!dirty && !busy && !drafts) return true;
  const message = [
    dirty && "右侧文件编辑器中未保存的修改将丢失。",
    drafts && "远程终端中未发送、待取回或正在发送的草稿不会保留。",
    busy && "正在进行的对话或会话目标将暂停。",
    "确定离开 Harness 吗？",
  ].filter(Boolean).join("");
  pendingLeaveConfirm = confirmDialog
    .confirm(message, "离开页面", {
      type: "warning",
      confirmButtonText: dirty || drafts ? "放弃未保存内容并离开" : "暂停并离开",
      cancelButtonText: "留在当前页",
    })
    .then(() => true, () => false)
    .finally(() => {
      pendingLeaveConfirm = null;
    });
  return pendingLeaveConfirm;
}
if (hasRouter) {
  // 切到其他一级入口时页面留在后台，对话与会话目标照常推进，不必暂停。
  onBeforeRouteLeave(async () => staysInBackground?.() || leaveGuard());
  registerLeaveGuard?.(leaveGuard);
  onBeforeUnmount(() => registerLeaveGuard?.(null));
}

function selectProjectDirectory(value: string) {
  if (value && value !== currentDirectory.value) {
    pendingProjectAction.value = null;
    void activateDirectory(value);
  }
}

function onSelectProjectFromDrawer(value: string) {
  leftDrawerOpen.value = false;
  selectProjectDirectory(value);
}

function removeProjectRecord(directory: string) {
  workspaceStore.removeProject?.(directory);
  delete sessionsByDirectory[directory];
  delete loadingDirectories[directory];
  sessionLoadSeq.delete(directory);
  clearActiveRecent(directory);
  clearUnreadDirectory(directory);
  if (pinnedProjects.value.includes(directory)) {
    pinnedProjects.value = pinnedProjects.value.filter(item => item !== directory);
    saveStringArray(pinnedProjectsStorageKey, pinnedProjects.value);
  }
  if (directory in pinnedSessions.value) {
    const nextMap = { ...pinnedSessions.value };
    delete nextMap[directory];
    pinnedSessions.value = nextMap;
    saveStringMap(pinnedSessionsStorageKey, nextMap);
  }
  if (directory in archivedExternalSessions.value) {
    const nextMap = { ...archivedExternalSessions.value };
    delete nextMap[directory];
    archivedExternalSessions.value = nextMap;
    saveStringMap(archivedSessionsStorageKey, nextMap);
  }
  dismissArchiveToast(directory);
}

let pendingRemoveProject: Promise<void> | null = null;
// 仅从 Coda Harness 工程列表移除记录，绝不删除本机磁盘上的任何项目文件。
async function onRemoveProject(directory: string) {
  if (!directory || !workspaceStore.removeProject || switchingDirectory.value || pendingRemoveProject) return;
  const job = (async () => {
    const name = displayProjects.value.find(item => item.directory === directory)?.name || projectBaseName(directory);
    const isCurrent = directory === currentDirectory.value;
    const dirty = isCurrent && Boolean(rightInspectorRef.value?.isDirty());
    const busy = isCurrent && Boolean(agentView.value?.isBusy());
    const warnings: string[] = [];
    if (dirty && busy) {
      warnings.push("当前工程的右侧文件编辑器有未保存修改，且有对话或会话目标正在推进中，移除将放弃未保存修改并立即暂停当前运行。");
    } else if (dirty) {
      warnings.push("当前工程的右侧文件编辑器有未保存修改，移除将放弃这些修改。");
    } else if (busy) {
      warnings.push("当前工程仍有对话或会话目标正在推进中，移除将立即暂停当前运行。");
    }
    const message = [
      `确定将项目「${name}」从 Coda 移除吗？仅移除其在 Coda 中的项目记录，不会删除电脑上的本地文件。`,
      ...warnings,
    ].join("\n\n");
    const confirmed = await confirmDialog
      .confirm(message, "移除项目", {
        type: "warning",
        confirmButtonText: "移除项目",
        cancelButtonText: "取消",
      })
      .catch(() => null);
    if (!confirmed) return;

    if (directory !== currentDirectory.value) {
      removeProjectRecord(directory);
      return;
    }

    pendingProjectAction.value = null;
    const nextProject = displayProjects.value.find(item => item.directory !== directory);
    if (nextProject) {
      if (activeAcpStore.value) activeAcpStore.value.clearActiveDraft();
      else if (isRemoteTuiKernel(activeKernel.value)) ccStore.clearActive();
      await activateDirectory(nextProject.directory, true);
      if (currentDirectory.value === directory) {
        if (agentView.value?.isBusy()) agentView.value.stopAll?.();
        currentDirectory.value = "";
      }
      removeProjectRecord(directory);
      return;
    }

    if (agentView.value?.isBusy()) agentView.value.stopAll?.();
    for (const store of allAcpStores) store.clearActiveDraft();
    ccStore.clearActive();
    currentDirectory.value = "";
    leftDrawerOpen.value = false;
    removeProjectRecord(directory);
  })();
  pendingRemoveProject = job.finally(() => {
    if (pendingRemoveProject === job) pendingRemoveProject = null;
  });
  await pendingRemoveProject;
}

async function pickProjectDirectory() {
  const chosen = await directoryPickerRef.value?.chooseDirectory();
  if (chosen) await activateDirectory(chosen);
}

function syncNarrowMedia() {
  if (narrowQuery) mediaNarrow.value = narrowQuery.matches;
}

function isPageActive(): boolean {
  const el = pageRef.value;
  if (!el || el.closest("[inert]") || el.getClientRects().length === 0) return false;
  return appMode.value === "harness";
}

const spaceEditableSelector =
  "input, textarea, select, video, audio, [contenteditable=''], [contenteditable='true'], [role='textbox'], [role='combobox'], [role='slider'], [role='checkbox'], [role='switch'], [role='radio'], [role='menuitem'], [role='option'], .cm-editor, .monaco-editor, .xterm";
const escEditableSelector =
  "input, textarea, select, [contenteditable=''], [contenteditable='true'], [role='textbox'], .cm-editor, .monaco-editor, .xterm";
const spaceKeyboardControlSelector = "button, a[href], summary, [role='tab'], [role='button']";
const activeOverlaySelector =
  ".modalDialogOverlay, .el-overlay-dialog, .el-message-box, .dropdownMenuSurface, .popoverSurface, .selectPopper, .mentionOverlay";

function hasVisibleOverlay(): boolean {
  for (const el of document.querySelectorAll<HTMLElement>(activeOverlaySelector)) {
    if (el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden") {
      return true;
    }
  }
  return false;
}

function shouldIgnoreSpaceActivation(event: KeyboardEvent): boolean {
  const target = (event.target instanceof Element ? event.target : document.activeElement) as HTMLElement | null;
  if (target?.closest(spaceEditableSelector)) return true;
  // 鼠标点过侧栏/标签按钮会保留 :focus 但不带 :focus-visible；仅在键盘 Tab 显式聚焦控件时保留空格原生激活。
  const control = target?.closest<HTMLElement>(spaceKeyboardControlSelector);
  if (control?.matches(":focus-visible")) return true;
  return hasVisibleOverlay();
}

function onWindowKeydown(event: KeyboardEvent) {
  if (!hasWorkspace.value || !isPageActive()) return;
  if (
    (event.key === " " || event.code === "Space")
    && !event.defaultPrevented
    && !event.repeat
    && !event.isComposing
    && !event.metaKey
    && !event.ctrlKey
    && !event.altKey
    && !event.shiftKey
    && Boolean(currentDirectory.value)
    && !searchModalVisible.value
    && !settingsVisible.value
    && !subAgentsVisible.value
    && !editingTitle.value
    && !leftDrawerOpen.value
    && !rightDrawerOpen.value
    && !shouldIgnoreSpaceActivation(event)
  ) {
    event.preventDefault();
    if (!effectiveNarrow.value && inspectorMaximized.value && !maximizedChatOpen.value) {
      maximizedChatOpen.value = true;
      void nextTick(focusActiveInput);
    } else {
      focusActiveInput();
    }
    return;
  }
  if (event.key !== "Escape") return;
  if (
    event.defaultPrevented
    || event.isComposing
    || searchModalVisible.value
    || settingsVisible.value
    || hasVisibleOverlay()
  ) {
    return;
  }
  if (inspectorMaximized.value && maximizedChatOpen.value) {
    maximizedChatOpen.value = false;
    return;
  }
  if (rightDrawerOpen.value) {
    const target = (event.target instanceof Element ? event.target : document.activeElement) as Element | null;
    if (target?.closest(escEditableSelector)) return;
    void closeRightDrawer();
    return;
  }
  if (leftDrawerOpen.value) {
    leftDrawerOpen.value = false;
  }
}

watch(agentVisible, visible => {
  if (!visible) {
    agentVisible.value = true;
    if (!isStandaloneApp) exitPage();
  }
});

const mountedReady = ref(false);
const pendingRemoteFocus = ref<{ hostId?: string; terminalId?: string } | null>(null);

function applyRemoteFocus(focus: { hostId?: string; terminalId?: string }): boolean {
  const hosts = remoteSession.hosts.value;
  const terminals = remoteSession.terminals.value;
  const terminal = focus.terminalId
    ? terminals.find(item => item.terminalId === focus.terminalId)
    : undefined;
  const resolvedHostId = terminal?.hostId ?? focus.hostId;
  if (terminal) {
    if (!hosts.some(item => item.hostId === terminal.hostId)) return false;
    remoteSession.selectTerminal(terminal.terminalId);
    return true;
  }
  if (!focus.terminalId && resolvedHostId && hosts.some(item => item.hostId === resolvedHostId)) {
    if (remoteSession.selectedHostId.value !== resolvedHostId) remoteSession.selectHost(resolvedHostId);
    return true;
  }
  return false;
}

watch(
  () => [remoteSession.hosts.value, remoteSession.terminals.value, pendingRemoteFocus.value] as const,
  ([_hosts, _terminals, focus]) => {
    if (!focus) return;
    if (applyRemoteFocus(focus)) {
      pendingRemoteFocus.value = null;
    }
  },
  { immediate: true },
);

function applyPulseTarget(target: HarnessPulseTarget) {
  if (target.source === "remote" && target.approvalId && !target.terminalId && !target.hostId) {
    remoteSession.start();
    return;
  }
  if (target.source === "remote" || target.terminalId || target.hostId) {
    if (hasWorkspace.value) {
      inspectorTab.value = "remote";
      expandRight();
    } else {
      emptyRemoteTab.value = "terminal";
      emptyRemoteOpen.value = true;
    }
    pendingRemoteFocus.value = { hostId: target.hostId, terminalId: target.terminalId };
    remoteSession.start();
    void remoteSession.refresh().then(() => {
      if (pendingRemoteFocus.value && !applyRemoteFocus(pendingRemoteFocus.value)) {
        pendingRemoteFocus.value = null;
      }
    });
    return;
  }
  if (target.source === "acp" || target.requestId) {
    // 脉搏条目带供应商（旧宿主不带时按 agy），据此选中枢，免得用 agy 去开 dsh 的会话。
    const pulseStore = acpStores[target.vendor ?? "agy"];
    if (target.directory && !samePath(target.directory, currentDirectory.value)) {
      pendingProjectAction.value = target.sessionId
        ? { kind: "select", directory: target.directory, file: pulseStore.fileKey(target.sessionId) }
        : null;
      if (target.sessionId) void pulseStore.prefetchSession(target.directory, target.sessionId);
      void activateDirectory(target.directory);
      return;
    }
    activeKernel.value = pulseStore.kernel;
    if (target.sessionId && currentDirectory.value) {
      void pulseStore.openSession(currentDirectory.value, target.sessionId);
    }
    if (inspectorMaximized.value && !maximizedChatOpen.value) {
      maximizedChatOpen.value = true;
    }
    return;
  }
  if (target.directory && !samePath(target.directory, currentDirectory.value)) {
    pendingProjectAction.value = target.sessionId
      ? { kind: "select", directory: target.directory, file: target.sessionId }
      : null;
    void activateDirectory(target.directory);
    return;
  }
  activeKernel.value = "codacli";
  if (target.sessionId && currentDirectory.value) {
    if (agentState.initialized && !agentState.loading && !agentState.historyLoading) {
      void agentView.value?.selectConversation?.(target.sessionId);
    } else {
      pendingProjectAction.value = { kind: "select", directory: currentDirectory.value, file: target.sessionId };
    }
  }
  if (inspectorMaximized.value && !maximizedChatOpen.value) {
    maximizedChatOpen.value = true;
  }
}

// 留在后台时不提前切换工程：等真正切到 Harness（导航可能被别的页面取消）再处理。
watch(
  () => (appMode.value !== "harness" ? undefined : pendingDirectory?.value),
  dir => {
    if (!dir) return;
    if (pendingDirectory) pendingDirectory.value = undefined;
    pendingProjectAction.value = null;
    void activateDirectory(dir);
  },
);

watch(
  () => (appMode.value !== "harness" || !mountedReady.value ? undefined : pendingPulseTarget?.value),
  target => {
    if (!target) return;
    if (pendingPulseTarget) pendingPulseTarget.value = undefined;
    applyPulseTarget(target);
  },
  { immediate: true },
);

let applyingNewsDraftKey = "";
let failedNewsDraftDirKey = "";
let warnedEmptyNewsDraftKey = "";
let retriedNewsDraftConvKey = "";
let warnedLockedNewsDraftKey = "";

watch(
  () => [
    appMode.value === "harness" && mountedReady.value,
    pendingNewsDraft?.value,
    currentDirectory.value,
    switchingDirectory.value,
    activeKernel.value,
    agentState.initialized,
    agentState.loading,
    agentState.historyLoading,
    activeAcpStore.value?.status.value?.available,
    activeAcpStore.value?.status.value?.authState,
    activeAcpStore.value?.loadingSession.value,
    agentView.value,
    acpViewRef.value,
    ccViewRef.value,
  ] as const,
  async ([
    ready,
    draft,
    dir,
    switching,
    kernel,
    codacliInit,
    codacliLoading,
    codacliHistoryLoading,
    acpAvail,
    acpAuth,
    acpLoading,
    codacliView,
    acpView,
    ccView,
  ]) => {
    if (!ready || !draft) return;
    const draftKey = draft.requestId ?? draft.prompt;
    if (draft.directory && !samePath(dir, draft.directory)) {
      if (switching) return;
      const failKey = `${draftKey}:${draft.directory}`;
      if (failedNewsDraftDirKey === failKey) {
        if (pendingNewsDraft?.value === draft) pendingNewsDraft.value = undefined;
        return;
      }
      await activateDirectory(draft.directory);
      if (!samePath(currentDirectory.value, draft.directory)) {
        failedNewsDraftDirKey = failKey;
        if (pendingNewsDraft?.value === draft) pendingNewsDraft.value = undefined;
      }
      return;
    }
    if (!dir) {
      if (warnedEmptyNewsDraftKey !== draftKey) {
        warnedEmptyNewsDraftKey = draftKey;
        toast.info("请先打开一个工程目录，资讯草稿将自动填入输入框");
      }
      return;
    }
    if (inspectorMaximized.value && !maximizedChatOpen.value) {
      maximizedChatOpen.value = true;
    }
    if (isAcpKernel(kernel)) {
      if (!acpAvail || acpAuth === "authRequired" || acpLoading || !acpView?.fillPrompt) return;
      if (applyingNewsDraftKey === draftKey) return;
      applyingNewsDraftKey = draftKey;
      try {
        await nextTick();
        if (pendingNewsDraft?.value !== draft || activeKernel.value !== kernel) return;
        if (acpViewRef.value?.fillPrompt?.(draft.prompt, { append: true })) {
          if (pendingNewsDraft?.value === draft) pendingNewsDraft.value = undefined;
        }
      } finally {
        if (applyingNewsDraftKey === draftKey) applyingNewsDraftKey = "";
      }
      return;
    }
    if (isRemoteTuiKernel(kernel)) {
      if (!ccView?.fillPrompt) return;
      if (applyingNewsDraftKey === draftKey) return;
      applyingNewsDraftKey = draftKey;
      try {
        await nextTick();
        if (pendingNewsDraft?.value !== draft || !isRemoteTuiKernel(activeKernel.value)) return;
        const applied = Boolean(ccViewRef.value?.fillPrompt?.(draft.prompt, { append: true }));
        if (applied && pendingNewsDraft?.value === draft) {
          pendingNewsDraft.value = undefined;
        } else if (!applied && warnedLockedNewsDraftKey !== draftKey) {
          warnedLockedNewsDraftKey = draftKey;
          toast.warning("当前输入框暂时锁定，请完成当前操作后重试");
        }
      } finally {
        if (applyingNewsDraftKey === draftKey) applyingNewsDraftKey = "";
      }
      return;
    }
    if (!codacliInit || codacliLoading || codacliHistoryLoading || !codacliView?.fillPrompt) return;
    if (applyingNewsDraftKey === draftKey) return;
    applyingNewsDraftKey = draftKey;
    try {
      let openedNew = false;
      if (codacliView.isBusy()) {
        openedNew = true;
        retriedNewsDraftConvKey = draftKey;
        await codacliView.newConversation?.();
        await nextTick();
      }
      await nextTick();
      if (pendingNewsDraft?.value !== draft || activeKernel.value !== "codacli") return;
      let applied = Boolean(await agentView.value?.fillPrompt?.(draft.prompt, { append: true }));
      if (!applied && !openedNew && retriedNewsDraftConvKey !== draftKey) {
        openedNew = true;
        retriedNewsDraftConvKey = draftKey;
        await codacliView.newConversation?.();
        await nextTick();
        if (pendingNewsDraft?.value !== draft || activeKernel.value !== "codacli") return;
        applied = Boolean(await agentView.value?.fillPrompt?.(draft.prompt, { append: true }));
      }
      if (applied && pendingNewsDraft?.value === draft) {
        pendingNewsDraft.value = undefined;
      } else if (!applied && warnedLockedNewsDraftKey !== draftKey) {
        warnedLockedNewsDraftKey = draftKey;
        toast.warning("当前输入框暂时锁定，请完成当前操作后重试");
      }
    } finally {
      if (applyingNewsDraftKey === draftKey) applyingNewsDraftKey = "";
    }
  },
  { immediate: true },
);

watch(appMode, (mode, prev) => {
  if (mode !== "harness") {
    searchModalVisible.value = false;
    settingsVisible.value = false;
    if (prev === "harness" && pendingNewsDraft?.value) {
      pendingNewsDraft.value = undefined;
    }
  }
});

watch(effectiveNarrow, narrow => {
  if (!narrow) {
    if (rightDrawerOpen.value) rightCollapsed.value = false;
    rightDrawerOpen.value = false;
    leftDrawerOpen.value = false;
  }
});

watch([effectiveNarrow, leftCollapsed, rightCollapsed, centerRightSwapped, inspectorMaximized], () => {
  if (activeResize) finishResize(undefined, true);
});

watch(() => [agentState.sessionFile, agentState.parentFile], () => {
  editingTitle.value = false;
  subAgentsVisible.value = false;
});

watch(
  () => [pendingProjectAction.value, currentDirectory.value, agentState.initialized, agentState.loading, agentState.historyLoading] as const,
  ([action, dir, initialized, loading, historyLoading]) => {
    if (!action || !samePath(dir, action.directory)) return;
    // 外部内核会话与新对话不依赖 Coda 内核：工程一切过去就打开，不等 Coda 读完该工程的历史与最新对话。
    const externalAction = action.kind === "select"
      ? Boolean(isAcpFileKey(action.file) || parseTuiFileKey(action.file))
      : isAcpKernel(activeKernel.value) || isRemoteTuiKernel(activeKernel.value);
    if (!externalAction && (!initialized || loading || historyLoading)) return;
    pendingProjectAction.value = null;
    if (action.kind === "select") {
      const acp = parseAcpTarget(action.file);
      const tui = parseTuiFileKey(action.file);
      if (tui) {
        activeKernel.value = tui.adapter === "agy" ? "tui:agy" : "tui:claudeCode";
        ccStore.select(tui.sessionId);
        remoteSession.start();
        void nextTick(() => ccViewRef.value?.scrollToBottom?.());
      } else if (acp) {
        activeKernel.value = acp.kernel;
        void acp.store.openSession(dir, acp.sessionId);
        void nextTick(() => acpViewRef.value?.scrollToBottom?.());
      } else {
        activeKernel.value = "codacli";
        if (agentState.sessionFile !== action.file) {
          void agentView.value?.selectConversation?.(action.file);
        }
      }
    } else {
      void onNewChat();
    }
  },
);

watch(
  () => displayProjects.value.map(item => item.directory).join("\n"),
  () => {
    if (isGuidePreview.value && !currentDirectory.value) return;
    const activeDirs = new Set(displayProjects.value.map(item => item.directory));
    for (const dir of Object.keys(sessionsByDirectory)) {
      if (!activeDirs.has(dir)) {
        delete sessionsByDirectory[dir];
        delete loadingDirectories[dir];
        sessionLoadSeq.delete(dir);
      }
    }
    for (const project of displayProjects.value) {
      if (!(project.directory in sessionsByDirectory) && !loadingDirectories[project.directory]) {
        void loadProjectSessions(project.directory);
      }
    }
  },
  { immediate: true },
);

watch(workspaceRef, el => {
  workspaceObserver?.disconnect();
  workspaceObserver = undefined;
  if (!el) return;
  containerWidth.value = el.clientWidth;
  if (typeof ResizeObserver !== "undefined") {
    workspaceObserver = new ResizeObserver(([entry]) => {
      if (entry) containerWidth.value = Math.round(entry.contentRect.width);
    });
    workspaceObserver.observe(el);
  }
});

useMenuCommand("settings", () => {
  if (isPageActive()) settingsVisible.value = true;
});

useMenuCommand("new", () => {
  if (!isPageActive() || settingsVisible.value) return;
  if (currentDirectory.value) {
    void onNewChat();
  } else {
    void pickProjectDirectory();
  }
});

useMenuCommand("toggleSidebar", () => {
  if (hasWorkspace.value && isPageActive()) onSearchCommand("toggleLeft");
});

// 应用快捷键（宿主统一识别，键位在「设置 → 通用 → 快捷键 → Coda Harness」可改）：只在 Harness 前台且已有工程或示例页时响应。
function useHarnessShortcut(command: AppShortcutId, handler: () => void) {
  useMenuCommand(command, () => {
    if (hasWorkspace.value && isPageActive()) handler();
  });
}

// 右栏当前是否展开在某一页：再按同一面板的快捷键就收起（对齐 Claude Desktop 的面板开关）。
function rightShowing(tab: HarnessInspectorTab) {
  return inspectorTab.value === tab && (effectiveNarrow.value ? rightDrawerOpen.value : !rightCollapsed.value);
}

// 按左栏顺序（置顶在前）在当前工程的会话间切换；新对话草稿时下一个从第一条开始。
function stepSession(offset: 1 | -1) {
  const directory = currentDirectory.value;
  if (!directory) return;
  const pinned = pinnedSessions.value[directory] ?? [];
  const list = (displaySessionsByDirectory.value[directory] ?? displayHistory.value)
    .filter(item => !item.archived)
    .sort((a, b) => (pinned.includes(a.file) ? pinned.indexOf(a.file) : pinned.length) - (pinned.includes(b.file) ? pinned.indexOf(b.file) : pinned.length));
  if (!list.length) return;
  const activeFile = (activeKernel.value === "codacli" ? agentState.parentFile : undefined) || displaySessionFile.value;
  const index = list.findIndex(item => item.file === activeFile);
  const next = list[index < 0 ? (offset > 0 ? 0 : list.length - 1) : (index + offset + list.length) % list.length];
  if (next && next.file !== activeFile) onSelectSession(next.file);
}

useHarnessShortcut("harness.search", () => { searchModalVisible.value = !searchModalVisible.value; });
useHarnessShortcut("harness.nextSession", () => stepSession(1));
useHarnessShortcut("harness.prevSession", () => stepSession(-1));
useHarnessShortcut("harness.toggleDiff", () => rightShowing("git") ? collapseRight() : openGitInspector());
useHarnessShortcut("harness.toggleTerminal", () => rightShowing("remote") ? collapseRight() : onSearchCommand("tabRemote"));
// 收起时连放大态一并还原（collapseRight），免得右栏收起后仍铺满。
useHarnessShortcut("harness.toggleRight", toggleRightSidebar);
useHarnessShortcut("harness.toggleMaximize", () => onSearchCommand("toggleMaximize"));
useHarnessShortcut("harness.tabFiles", () => onSearchCommand("tabFiles"));
useHarnessShortcut("harness.tabMemory", () => onSearchCommand("tabMemory"));
useHarnessShortcut("harness.tabRemoteFiles", () => onSearchCommand("tabRemoteFiles"));
useHarnessShortcut("harness.toggleSwap", () => onSearchCommand("toggleSwap"));
useHarnessShortcut("harness.resumeChat", () => onSearchCommand("resumeChat"));
useHarnessShortcut("harness.refreshSessions", () => onSearchCommand("refreshSessions"));
useHarnessShortcut("harness.pickDirectory", () => onSearchCommand("pickDirectory"));

onMounted(() => {
  if (!pane && typeof window !== "undefined" && typeof window.matchMedia === "function") {
    narrowQuery = window.matchMedia(`(max-width: ${narrowLayoutWidth}px)`);
    syncNarrowMedia();
    narrowQuery.addEventListener("change", syncNarrowMedia);
  }
  window.addEventListener("keydown", onWindowKeydown);
  if (pageRef.value) disposeScrollReveal = installScrollReveal(pageRef.value);
  if (!isGuidePreview.value) {
    void Promise.all([remoteSession.refresh(), syncStore.load(), ccStore.load()]).then(() => {
      // 已有连接、终端或同步绑定时常驻事件流，使顶栏连接数与同步状态实时更新；否则等用户打开远程标签再连。
      if (remoteSession.connectedCount.value || remoteSession.terminals.value.length || syncStore.list.value.length || ccStore.sessions.value.length) {
        remoteSession.start();
      }
    });
    // 外部来源（对外 MCP 授权）的主人授权卡走远程事件流：有授权时也常驻事件流，否则外部调用会因无人接卡被拒。
    void listToolkitGrants().then(list => {
      if (list.length) remoteSession.start();
    }, () => undefined);
    void acpStore.refreshStatus(false);
    // dsh / codex 只做轻量探测（`connect=0`，不拉起进程），探测到才在顶栏显示对应的内核段。
    void dshStore.refreshStatus(false);
    void codexStore.refreshStatus(false);
  }
  const initialPulse = pendingPulseTarget?.value;
  const initialPulseHasOtherLocalDir = Boolean(
    initialPulse
    && initialPulse.source !== "remote"
    && !initialPulse.terminalId
    && !initialPulse.hostId
    && initialPulse.directory
    && !samePath(initialPulse.directory, currentDirectory.value),
  );
  const initialDraftHasOtherDir = Boolean(
    pendingNewsDraft?.value?.directory
    && !samePath(pendingNewsDraft.value.directory, currentDirectory.value),
  );
  if (currentDirectory.value && !initialPulseHasOtherLocalDir && !initialDraftHasOtherDir) {
    void activateDirectory(currentDirectory.value, true);
  }
  mountedReady.value = true;
});

onBeforeUnmount(() => {
  dismissArchiveToast();
  gitSummaryAbort?.abort();
  gitSummarySeq++;
  if (remoteHistoryTimer) {
    clearTimeout(remoteHistoryTimer);
    remoteHistoryTimer = undefined;
  }
  if (pendingNewsDraft?.value) {
    pendingNewsDraft.value = undefined;
  }
  agentView.value?.stopAll?.();
  // 只清本页登记的钩子，不清之后挂载的页面登记的。
  if (syncStore.hooks.openWorkspace === openWorkspaceHook) syncStore.hooks.openWorkspace = undefined;
  if (syncStore.hooks.openSession === openSessionHook) syncStore.hooks.openSession = undefined;
  if (syncStore.hooks.send === sendHook) syncStore.hooks.send = undefined;
  unregisterLinkHooks();
  remoteSession.stop();
  ccStore.dispose();
  for (const store of allAcpStores) store.stop();
  if (resizeRafId !== null) {
    cancelAnimationFrame(resizeRafId);
    resizeRafId = null;
  }
  activeResize = null;
  setPanelResizingClass(false);
  resizingSide.value = null;
  narrowQuery?.removeEventListener("change", syncNarrowMedia);
  disposeScrollReveal?.();
  disposeScrollReveal = undefined;
  workspaceObserver?.disconnect();
  kernelSwitchObserver?.disconnect();
  kernelSwitchObserver = undefined;
  window.removeEventListener("keydown", onWindowKeydown);
});
</script>

<style lang="scss" scoped>
.harnessPage {
  // 页面外边距：四边统一 12，三栏卡片与顶栏从同一条线起排。只有窗口按钮会压到卡片时顶边才让出标题带：
  // Windows 右上角的最小化 / 最大化 / 关闭（--windowControlsTop）；macOS 没有一级入口导航轨时（独立 App，或 Coda Bot 未显示导航轨）
  // 红黄绿按钮会落在左栏卡片上，此时让出 --windowInsetTop。导航轨在时按钮落在导航轨那一列上方，不占卡片区域。
  // 第三项在导航轨偏移为 0 时取 --windowInsetTop，有偏移时（≥ 1px，放大 100 倍后必为负）夹到 0。
  --harnessTopGutter: max(
    var(--uiSpace12),
    var(--windowControlsTop, 0px),
    clamp(0px, calc(var(--windowInsetTop, 0px) - var(--modeSwitchRailOffset, 0px) * 100), var(--windowInsetTop, 0px))
  );

  position: relative;
  box-sizing: border-box;
  width: 100%;
  height: var(--appHeight, 100dvh);
  overflow: hidden;
  background: var(--uiBgApp);
  color: var(--uiTextPrimary);
  // 紧凑工作档的基准字号。此前由 UI 原语 dense 规则的选择器错误泄漏到本节点而得到同一数值，现改为显式声明，保持现有观感。
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  &.standalone {
    --harnessTopGutter: max(var(--uiSpace12), var(--windowControlsTop, 0px), var(--windowInsetTop, 0px));
  }

  // 三栏与内部滚动容器去掉固定滚动条，仅在用户滚动或拖动滑块时显现（由 scrollReveal.ts 切换内联变量与属性）。
  // 单行水平标签栏与面包屑（tabButtons / tabStrip / breadcrumbs / sessionBar / crumbs）选择器权重更高，仍保持隐藏。
  :deep(*) {
    --harnessScrollbarThumb: transparent;
    --harnessScrollbarThumbHover: transparent;
  }

  :deep(*::-webkit-scrollbar) {
    width: 6px;
    height: 6px;
  }

  :deep(*::-webkit-scrollbar-track),
  :deep(*::-webkit-scrollbar-corner) {
    background-color: transparent;
  }

  :deep(*::-webkit-scrollbar-thumb) {
    border-radius: var(--uiRadiusFull);
    background-color: var(--harnessScrollbarThumb);
  }

  :deep(*::-webkit-scrollbar-thumb:hover),
  :deep(*::-webkit-scrollbar-thumb:active) {
    background-color: var(--harnessScrollbarThumbHover);
  }

  @supports not selector(::-webkit-scrollbar) {
    :deep(*) {
      scrollbar-width: thin;
      scrollbar-color: transparent transparent;
    }

    :deep(*[data-harness-scrolling="1"]) {
      scrollbar-color: var(--uiBorderDefault) transparent;
    }
  }

  // 拖动带只占顶边外边距那一条（不压住卡片）；卡片顶栏的空白处另由各顶栏自身承担拖动。
  > .windowDragRegion {
    height: var(--harnessTopGutter);
  }

  .harnessMarkFallback {
    display: inline-block;
    flex-shrink: 0;
    width: var(--markSize);
    height: var(--markSize);

    .markTile { fill: var(--uiTextPrimary); }
    .markSlash {
      fill: none;
      stroke: var(--uiBgCanvas);
      stroke-width: 2.1;
      stroke-linecap: round;
    }
    .markCursor { fill: var(--uiBrand); }
  }

  .harnessWorkspace {
    // 中栏与右栏共用一个底板（bgSurface），右栏内嵌圆角分割底板并带轻微明度区隔（--uiBgSplitPlate，含 10-bit / macGlass 适配）。
    --harnessRightPlateBg: var(--uiBgSplitPlate);
    --harnessRightPlateInset: var(--uiSpace6);
    --workspacePadTop: var(--harnessTopGutter);
    --workspacePadRight: var(--uiSpace12);
    --workspacePadBottom: max(var(--uiSpace12), env(safe-area-inset-bottom));
    --workspacePadLeft: max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));
    --workspaceToggleInset: var(--uiSpace10);

    position: relative;
    display: flex;
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    padding:
      var(--workspacePadTop)
      var(--workspacePadRight)
      var(--workspacePadBottom)
      var(--workspacePadLeft);
    overflow: hidden;

    &.standalone {
      --workspacePadLeft: var(--uiSpace12);
    }

    &.narrow {
      --workspacePadRight: var(--uiSpace8);
      --workspacePadBottom: max(var(--uiSpace8), env(safe-area-inset-bottom));
    }

    .workspaceSidebarToggle {
      position: absolute;
      top: calc(var(--workspacePadTop) + var(--workspaceToggleInset));
      z-index: 6;
      display: grid;
      place-items: center;
      width: 28px;
      height: 28px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      -webkit-app-region: no-drag;
      app-region: no-drag;
      -webkit-user-select: none;
      user-select: none;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &.left {
        left: calc(var(--workspacePadLeft) + var(--workspaceToggleInset));
      }

      &.right {
        right: calc(var(--workspacePadRight) + var(--workspaceToggleInset));
      }

      &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:active:not(:disabled) { transform: scale(0.94); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }

      .sidebarUnreadDot {
        position: absolute;
        top: 4px;
        right: 4px;
        width: 5px;
        height: 5px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
        pointer-events: none;
      }
    }

    &.isResizing {
      cursor: col-resize;
      user-select: none;

      // 拖拽期间只改外层 dockWrap 宽度，内层按 100% 同步填满，且禁用面板命中测试避免逐帧 HitTest 与悬停重绘。
      .leftDockWrap,
      .centerDockWrap,
      .rightDockWrap {
        pointer-events: none;
      }

      .leftDockWrap > .dockInner {
        width: 100% !important;
      }

      &:not(.swapped) .rightDockWrap > .dockInner {
        width: 100% !important;
      }

      .workspacePlate,
      .leftDockWrap,
      .rightDockWrap,
      .centerDockWrap,
      .columnResizer,
      .dockInner,
      .centerDockInner,
      .stageTopBar,
      .stageTopBar .kernelSwitcher .kernelSwitchThumb,
      :deep(.inspectorTabs),
      :deep(.panelHeader),
      :deep(.brandTitle),
      :deep(.sessionFold),
      :deep(.messageInput.harnessSurface),
      :deep(.botProgressDock),
      :deep(.harnessProgressDock),
      :deep(.acpPlanDock),
      :deep(.ccTaskDock) {
        transition: none !important;
      }

      // 拖拽列宽期间暂停高开销离屏模糊、装饰光云/扫光动画与多遍排版（对齐 macLiveResizing 原则）。
      :deep(.harnessCardShell),
      :deep([data-stream-markdown="table-controls"]) {
        -webkit-backdrop-filter: none !important;
        backdrop-filter: none !important;
      }

      :deep(.glowField),
      :deep(.glowField *),
      :deep(.progressText),
      :deep(.shimmer),
      :deep(.rowPulse::before),
      :deep(.acpTaskPulse),
      :deep(.timelinePulseDot),
      :deep(.timelinePulseDot::after) {
        animation-play-state: paused !important;
      }

      :deep(p),
      :deep(h1),
      :deep(h2),
      :deep(h3) {
        text-wrap: wrap !important;
      }
    }

    // 左侧工程与会话栏：不设底色卡片，直接承接页面基底（浅/深画布或 macGlass 原生玻璃）。
    .leftDockWrap {
      order: 1;
      display: flex;
      flex: 0 0 auto;
      justify-content: flex-end;
      min-width: 0;
      height: 100%;
      min-height: 0;
      opacity: 1;
      border-radius: 0;
      background: transparent;
      box-shadow: none;
      contain: layout style paint;
      overflow: hidden;
      --railPadX: var(--uiSpace4);
      --railBottomPad: var(--uiSpace2);
      transition:
        width var(--uiDurationFold) var(--uiEaseOutExpo),
        opacity var(--uiDurationBase) var(--uiEaseOutExpo);

      > .dockInner {
        flex: 0 0 auto;
        height: 100%;
        min-height: 0;
        transform: translateX(0);
        transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
      }

      &.isCollapsed {
        width: 0;
        opacity: 0;
        pointer-events: none;
        transition:
          width var(--uiDurationSlow) var(--uiEaseOutExpo),
          opacity var(--uiDurationFast) var(--uiEaseExit);

        > .dockInner {
          transform: translateX(-16px);
          transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
        }
      }
    }

    // 中栏与右栏共用一张 16px 圆角底板；中栏直接铺于底板上，右栏在底板内自成圆角分割底板。
    .workspacePlate {
      order: 3;
      display: flex;
      flex: 1 1 0%;
      min-width: 0;
      height: 100%;
      min-height: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgSurface);
      box-shadow: none;
      contain: layout style paint;
      overflow: hidden;
    }

    .rightDockWrap {
      order: 3;
      display: flex;
      flex: 0 0 auto;
      justify-content: flex-start;
      box-sizing: border-box;
      min-width: 0;
      height: 100%;
      min-height: 0;
      padding: var(--harnessRightPlateInset) var(--harnessRightPlateInset) var(--harnessRightPlateInset) 0;
      opacity: 1;
      contain: layout style paint;
      overflow: hidden;
      --harnessPanelHeaderHeight: var(--uiControlMd);
      transition:
        width var(--uiDurationFold) var(--uiEaseOutExpo),
        padding var(--uiDurationFold) var(--uiEaseOutExpo),
        opacity var(--uiDurationBase) var(--uiEaseOutExpo);

      > .dockInner {
        flex: 0 0 auto;
        height: 100%;
        min-height: 0;
        border-radius: var(--uiRadiusControl);
        background: var(--harnessRightPlateBg);
        box-shadow: none;
        overflow: hidden;
        transform: translateX(0);
        transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
      }

      &.isCollapsed {
        width: 0;
        padding-right: 0;
        opacity: 0;
        pointer-events: none;
        transition:
          width var(--uiDurationSlow) var(--uiEaseOutExpo),
          padding var(--uiDurationSlow) var(--uiEaseOutExpo),
          opacity var(--uiDurationFast) var(--uiEaseExit);

        > .dockInner {
          transform: translateX(16px);
          transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
        }
      }
    }

    .columnResizer {
      position: relative;
      z-index: 4;
      flex-shrink: 0;
      width: var(--uiSpace12);
      height: 100%;
      opacity: 1;
      overflow: hidden;
      background: transparent;
      cursor: col-resize;
      touch-action: none;
      user-select: none;
      transition:
        width var(--uiDurationFold) var(--uiEaseOutExpo),
        opacity var(--uiDurationBase) var(--uiEaseOutExpo);

      &.left { order: 2; }
      &.right { order: 2; }

      &.isCollapsed {
        width: 0;
        opacity: 0;
        pointer-events: none;
        transition:
          width var(--uiDurationSlow) var(--uiEaseOutExpo),
          opacity var(--uiDurationFast) var(--uiEaseExit);
      }

      &::after {
        content: "";
        position: absolute;
        top: 50%;
        left: 50%;
        width: 3px;
        height: 36px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBorderControl);
        transform: translate(-50%, -50%) scaleY(0.75);
        opacity: 0;
        pointer-events: none;
        transition:
          opacity var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationFast) var(--uiEaseStandard),
          background-color var(--uiDurationFast) var(--uiEaseStandard);
      }

      &:hover::after {
        opacity: 0.72;
        transform: translate(-50%, -50%) scaleY(1);
      }

      &.active::after,
      &:focus-visible::after {
        opacity: 1;
        transform: translate(-50%, -50%) scaleY(1.15);
        background: var(--uiAccent);
      }

      &:focus-visible { outline: none; }
    }

    .centerDockWrap {
      order: 1;
      display: flex;
      flex-direction: column;
      flex: 1 1 0%;
      min-width: 0;
      height: 100%;
      min-height: 0;
      background: transparent;
      contain: layout style paint;

      > .centerDockInner {
        display: flex;
        flex-direction: column;
        flex: 1 1 auto;
        width: 100%;
        min-width: 0;
        height: 100%;
        min-height: 0;
      }

      .stageTopBar {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
        flex-shrink: 0;
        box-sizing: border-box;
        height: 44px;
        padding: var(--uiSpace4) var(--uiSpace12) 0 var(--uiSpace12);
        -webkit-user-select: none;
        user-select: none;
        container-type: inline-size;
        transition:
          padding-left var(--uiDurationFold) var(--uiEaseOutExpo),
          padding-right var(--uiDurationFold) var(--uiEaseOutExpo);

        &.reserveLeft {
          padding-left: calc(var(--workspaceToggleInset) + 28px + var(--uiSpace6));
        }

        &.reserveRight {
          padding-right: calc(var(--workspaceToggleInset) + 28px + var(--uiSpace6));
        }

        .barLeft,
        .barRight {
          display: flex;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;
        }

        // 左侧在顶栏变窄时让出空间：工程名、镜像主机名先截断，仍放不下时裁掉，不会压到右侧的按钮下面。
        // 撑满栏高，聚焦时的底板不被上下裁掉。
        .barLeft {
          flex: 1;
          align-self: stretch;
          overflow: hidden;
        }

        .barRight { flex-shrink: 0; }

        .stageProjectPill {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 1;
          min-width: 56px;
          max-width: 160px;
          height: 24px;
          padding: 0 var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;

          svg {
            flex-shrink: 0;
          }

          span {
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .stageTitleInput {
          max-width: 320px;
          flex: 1;
          min-width: 0;
        }

        .stageTitle {
          overflow: hidden;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontTitleSm);
          line-height: var(--uiLineTitleSm);
          font-weight: 600;
          letter-spacing: -0.006em;
          text-overflow: ellipsis;
          white-space: nowrap;

          &.editable {
            cursor: text;
            user-select: text;
          }
        }

        .kernelSwitcher {
          position: relative;
          display: inline-flex;
          align-items: center;
          flex-shrink: 0;
          box-sizing: border-box;
          height: 26px;
          padding: 2px;
          gap: 2px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);

          .kernelSwitchThumb {
            position: absolute;
            top: 2px;
            bottom: 2px;
            left: 0;
            border-radius: var(--uiRadiusFull);
            background: var(--uiSegIndicator);
            box-shadow: none;
            pointer-events: none;
            transition:
              transform var(--uiDurationBase) var(--uiEaseOutExpo),
              width var(--uiDurationBase) var(--uiEaseOutExpo);
          }

          .kernelSwitchBtn {
            position: relative;
            z-index: 1;
            display: inline-flex;
            align-items: center;
            justify-content: center;
            gap: 5px;
            height: 22px;
            padding: 0 var(--uiSpace8);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            font-weight: 500;
            line-height: 1;
            white-space: nowrap;
            cursor: pointer;
            transition: color var(--uiDurationFast) var(--uiEaseStandard);

            .kernelWarnDot {
              width: 6px;
              height: 6px;
              border-radius: var(--uiRadiusFull);
              background: var(--uiWarningIcon);
              flex-shrink: 0;
            }

            &:hover:not(.active) {
              color: var(--uiTextPrimary);
            }

            &:focus-visible {
              outline: none;
              background: var(--uiFocusPlate);
              color: var(--uiTextPrimary);
            }

            &.active {
              color: var(--uiTextPrimary);
              font-weight: 600;
            }

            // 外部内核段只显示标志（16px），提示点挂在标志右上角。
            &.logo {
              padding: 0 var(--uiSpace6);

              .kernelLogo {
                width: 16px;
                height: 16px;
                opacity: 0.72;
                transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

                &.monochrome {
                  .dark & {
                    filter: invert(1);
                  }
                }
              }

              .kernelWarnDot {
                position: absolute;
                top: 2px;
                right: 2px;
              }

              &.active .kernelLogo,
              &:hover .kernelLogo,
              &:focus-visible .kernelLogo {
                opacity: 1;
              }
            }
          }

          &:not(.ready) .kernelSwitchBtn.active {
            background: var(--uiSegIndicator);
            box-shadow: none;
          }
        }

        .barIconBtn {
          display: grid;
          place-items: center;
          flex-shrink: 0;
          width: 28px;
          height: 28px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextSecondary);
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationInstant) var(--uiEaseStandard);

          &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:active:not(:disabled) { transform: scale(0.94); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
          &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        }

        .barPillBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 0;
          height: 26px;
          padding: 0 var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        }
      }

      .stageMain {
        display: flex;
        flex: 1;
        justify-content: center;
        min-height: 0;
        padding: var(--uiSpace4) 0 0;
        overflow: hidden;

        .piStage {
          display: flex;
          flex: 1 1 auto;
          flex-direction: column;
          width: 100%;
          min-width: 0;
          min-height: 0;
          overflow: hidden;
        }
      }
    }

    &.swapped:not(.narrow) {
      .workspacePlate {
        .rightDockWrap {
          order: 1;
          flex: 1 1 0%;
          justify-content: flex-end;
          width: auto;
          padding: var(--harnessRightPlateInset) 0 var(--harnessRightPlateInset) var(--harnessRightPlateInset);
          transition:
            flex-grow var(--uiDurationFold) var(--uiEaseOutExpo),
            padding var(--uiDurationFold) var(--uiEaseOutExpo),
            opacity var(--uiDurationBase) var(--uiEaseOutExpo);

          > .dockInner {
            flex: 1 1 auto;
            width: 100%;
            min-width: 320px;
          }

          &.isCollapsed {
            flex: 0 0 0%;
            width: 0;
            padding-left: 0;
            opacity: 0;
            pointer-events: none;
            transition:
              flex-grow var(--uiDurationSlow) var(--uiEaseOutExpo),
              padding var(--uiDurationSlow) var(--uiEaseOutExpo),
              opacity var(--uiDurationFast) var(--uiEaseExit);

            > .dockInner { transform: translateX(-16px); }
          }
        }

        .centerDockWrap {
          order: 3;
          flex: 1 1 auto;
          transition: flex-grow var(--uiDurationSlow) var(--uiEaseOutExpo);

          &.dockedRight {
            flex: 0 0 auto;
            transition: flex-grow var(--uiDurationFold) var(--uiEaseOutExpo);
          }
        }
      }
    }

    &.maximized:not(.narrow) {
      .workspacePlate {
        .rightDockWrap {
          order: 1;
          flex: 1 1 0%;
          width: auto;
          padding: var(--harnessRightPlateInset);
          opacity: 1;

          > .dockInner {
            flex: 1 1 auto;
            width: 100%;
            min-width: 0;
            transform: none;
          }
        }

        .centerDockWrap {
          display: flex;
          flex-direction: row;
          justify-content: flex-start;
          order: 3;
          flex: 0 0 0px;
          width: 0;
          opacity: 0;
          pointer-events: none;
          overflow: hidden;
          border-radius: 0;
          background: transparent;
          box-shadow: none;
          transition:
            width var(--uiDurationSlow) var(--uiEaseOutExpo),
            flex-basis var(--uiDurationSlow) var(--uiEaseOutExpo),
            opacity var(--uiDurationFast) var(--uiEaseExit);

          > .centerDockInner {
            flex: 0 0 auto;
            width: min(440px, 44cqw);
            transform: translateX(16px);
            transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
          }
        }
      }

      &.chatDrawerOpen .workspacePlate .centerDockWrap {
        flex: 0 0 min(440px, 44cqw);
        width: min(440px, 44cqw);
        opacity: 1;
        pointer-events: auto;
        transition:
          width var(--uiDurationFold) var(--uiEaseOutExpo),
          flex-basis var(--uiDurationFold) var(--uiEaseOutExpo),
          opacity var(--uiDurationBase) var(--uiEaseOutExpo);

        > .centerDockInner {
          transform: translateX(0);
          transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
        }
      }
    }

    .drawerBackdrop {
      position: fixed;
      inset: max(var(--windowInsetTop, 0px), var(--windowControlsTop, 0px)) 0 0;
      z-index: var(--uiZModeOverlay);
      display: flex;
      background: var(--uiScrim);

      &.right { justify-content: flex-end; }

      .drawerSheet {
        height: 100%;
        max-width: calc(100cqw - var(--uiSpace32));
        background: var(--uiBgSurface);
        box-shadow: var(--uiShadowModal);
        overflow: hidden;

        &.left { width: min(280px, calc(100cqw - var(--uiSpace32))); }
        &.right { width: min(480px, calc(100cqw - var(--uiSpace32))); }
      }
    }
  }

  .harnessPreviewStage {
    display: flex;
    flex: 1;
    flex-direction: column;
    justify-content: space-between;
    gap: var(--uiSpace16);
    box-sizing: border-box;
    width: min(100%, calc(880px + var(--uiSpace24)));
    max-width: calc(880px + var(--uiSpace24));
    min-height: 0;
    padding: var(--uiSpace12) var(--uiSpace12) var(--uiSpace16);
    pointer-events: none;

    .previewTimelineRail {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      padding-left: var(--uiSpace16);
      border-left: 1.5px solid var(--uiBorderDefault);

      .previewStep {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);

        .stepDot {
          width: 6px;
          height: 6px;
          margin-left: -20px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBorderControl);

          &.okDot { background: var(--uiSuccessIcon); }
        }

        code { color: var(--uiTextPrimary); font-family: var(--uiFontMono); }
        em {
          margin-left: auto;
          color: var(--uiTextTertiary);
          font-family: var(--uiFontMono);
          font-style: normal;
          font-variant-numeric: tabular-nums;
        }
      }
    }

    .previewDiffCard {
      overflow: hidden;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      box-shadow: none;

      .previewDiffHead {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: var(--uiSpace8) var(--uiSpace12);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);

        .diffStat {
          display: flex;
          gap: var(--uiSpace8);
          font-variant-numeric: tabular-nums;

          em { font-style: normal; font-weight: 600; }
          .addCount { color: var(--uiDiffAddText); }
          .delCount { color: var(--uiDiffDelText); }
        }
      }

      .previewDiffBody {
        display: flex;
        flex-direction: column;
        padding: var(--uiSpace8) 0;
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: var(--uiLineMono);

        .diffLine {
          display: flex;
          gap: var(--uiSpace12);
          padding: 0 var(--uiSpace12);
          color: var(--uiTextSecondary);
          white-space: pre;

          span {
            width: 24px;
            color: var(--uiTextTertiary);
            text-align: right;
            font-variant-numeric: tabular-nums;
          }

          &.addLine { background: var(--uiDiffAddTint); color: var(--uiDiffAddText); }
          &.delLine { background: var(--uiDiffDelTint); color: var(--uiDiffDelText); }
        }
      }
    }

    .previewTerminal {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiTerminalBg);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontMonoSize);
      line-height: var(--uiLineMono);

      .termCmd { color: var(--uiTextPrimary); }
      .termPass { color: var(--uiSuccessText); }
    }
  }

  // 空态与三栏工作区同一套外边距：左侧顶栏 44 + 居中引导，右侧远程侧边栏卡片，两者间隔 12。
  .piEmptyShell {
    display: flex;
    gap: var(--uiSpace12);
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    padding:
      var(--harnessTopGutter)
      var(--uiSpace12)
      max(var(--uiSpace12), env(safe-area-inset-bottom))
      max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));

    .emptyMain {
      display: flex;
      flex: 1;
      flex-direction: column;
      min-width: 0;
      min-height: 0;
    }

    .emptyHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);
      flex-shrink: 0;
      height: 44px;
      padding: 0 var(--uiSpace8);

      .emptyHeaderLeft,
      .emptyHeaderRight {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
      }

      .standaloneBrand {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace8);
        height: 28px;

        .standaloneTitle {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 600;
        }
      }

      .exitHomeButton {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        height: 28px;
        padding: 0 var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontLabel);
        font-weight: 500;
        cursor: pointer;

        &:hover { background: var(--uiFillStrong); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      }

      .iconActionButton {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 28px;
        height: 28px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        cursor: pointer;

        &:hover:not(:disabled) { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &:disabled { opacity: 0.4; cursor: not-allowed; }
        &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      }
    }

    // 引导内容在剩余区域里垂直居中、略偏上（底部留白比顶部多 44，抵掉顶栏的高度）。
    .piEmpty {
      display: flex;
      flex: 1;
      align-items: center;
      justify-content: center;
      min-height: 0;
      padding: var(--uiSpace24) var(--uiSpace16) calc(var(--uiSpace24) + 44px);
      overflow-y: auto;

      .emptyColumn {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: var(--uiSpace20);
        width: min(100%, 420px);

        .emptyIntro {
          display: flex;
          flex-direction: column;
          align-items: center;
          gap: var(--uiSpace8);
          text-align: center;

          .emptyTitle {
            margin: var(--uiSpace4) 0 0;
            color: var(--uiTextPrimary);
            font-family: var(--uiFontDisplayFamily);
            font-size: var(--uiFontHeading);
            font-weight: 600;
            line-height: var(--uiLineHeading);
            letter-spacing: -0.018em;
          }

          .emptySubtitle {
            margin: 0;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);
            text-wrap: pretty;
          }
        }

        .recentSection {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace8);
          width: 100%;
          margin-top: var(--uiSpace4);

          .recentLabel {
            padding: 0 var(--uiSpace8);
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            font-weight: 600;
          }

          .recentList {
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace2);
            padding: var(--uiSpace6);
            border-radius: var(--uiRadiusMd);
            background: var(--uiBgNode);
            box-shadow: none;

            .recentItem {
              display: flex;
              align-items: center;
              justify-content: space-between;
              gap: var(--uiSpace12);
              width: 100%;
              height: 36px;
              padding: 0 var(--uiSpace10);
              border: 0;
              border-radius: var(--uiRadiusSm);
              background: transparent;
              color: var(--uiTextPrimary);
              font: inherit;
              text-align: left;
              cursor: pointer;
              transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

              &.isActive { background: var(--uiFillDefault); }
              &:focus-visible { outline: none; background: var(--uiFocusPlate); }
              &:disabled { opacity: 0.4; cursor: not-allowed; }

              .recentName {
                overflow: hidden;
                font-size: var(--uiFontBodySm);
                font-weight: 500;
                text-overflow: ellipsis;
                white-space: nowrap;
              }

              .recentPath {
                flex-shrink: 0;
                max-width: 52%;
                overflow: hidden;
                color: var(--uiTextTertiary);
                font-family: var(--uiFontMono);
                font-size: var(--uiFontCaption);
                text-overflow: ellipsis;
                white-space: nowrap;
              }
            }
          }
        }
      }
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }

  .remoteToggle {
    position: relative;

    .remoteCount {
      position: absolute;
      top: 1px;
      right: 1px;
      min-width: 12px;
      height: 12px;
      padding: 0 2px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandFill);
      color: var(--uiTextOnBrand);
      font-size: 9px;
      line-height: 12px;
      text-align: center;
    }
  }

  .mirrorTag {
    display: inline-flex;
    flex-shrink: 1;
    align-items: center;
    min-width: 64px;
    max-width: 200px;
    gap: var(--uiSpace4);
    padding: 0 var(--uiSpace6);
    height: 22px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    white-space: nowrap;

    svg,
    .mirrorDot {
      flex-shrink: 0;
    }

    .mirrorHost {
      overflow: hidden;
      min-width: 0;
      text-overflow: ellipsis;
    }

    // 顶栏里的镜像标签：只有云图标与状态点
    &.compact {
      flex-shrink: 0;
      min-width: 0;
      max-width: none;
      padding: 0 var(--uiSpace6);
      cursor: default;
    }
  }

  :deep(.mirrorReviewTrigger) {
    flex-shrink: 0;
  }

  .mirrorReviewPill {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    height: 22px;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font: inherit;
    font-size: var(--uiFontCaption);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    svg {
      flex-shrink: 0;
      color: var(--uiWarningIcon);
    }

    &:hover {
      background: color-mix(in srgb, var(--uiWarningIcon) 22%, var(--uiWarningTint));
    }

    &:active {
      transform: scale(0.96);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    // 顶栏很窄时只留警示图标与个数（同 sessionServices.vue）
    @container (max-width: 480px) {
      .mirrorReviewLabel { display: none; }
    }
  }

  .mirrorDot {
    display: inline-block;
    flex-shrink: 0;
    width: 7px;
    height: 7px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiTextDisabled);

    &.overall {
      position: absolute;
      bottom: 2px;
      left: 2px;
    }

    &[data-tone="synced"] { background: var(--uiSuccessIcon); }
    &[data-tone="pending"],
    &[data-tone="transferring"] { background: var(--uiInfoIcon); }
    &[data-tone="attention"] { background: var(--uiWarningIcon); }
    &[data-tone="paused"] { background: var(--uiTextSecondary); }
    &[data-tone="error"] { background: var(--uiDangerIcon); }
  }

  .reconnectCapsule {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    height: 24px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font: inherit;
    font-size: var(--uiFontCaption);
    white-space: nowrap;
    cursor: pointer;

    &:hover { background: var(--uiFillDefault); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
  }
}

// 宿主在页面之上另挂了一条全局拖动带（高 --windowInsetTop，macOS 40、Windows 36，z-index 1），它会压在顶边只留 12 的卡片顶栏上，
// 按下落在它身上就成了拖动窗口，顶栏按钮的上半截点不到。Harness 在前台时让它退场，只用页面自带、高度等于顶边外边距的那条；
// 切到其他一级入口后 Harness 留在后台（页面记忆），.harnessDragRegion 随 v-if 卸载，全局拖动带立即恢复，避免 Work / Science 无法拖动窗口。
:global(html:has(.harnessDragRegion) .windowDragRegion:not(.harnessDragRegion)) {
  display: none;
}

// Windows 保留顶部标题带拖动窗口，卡片顶栏不再兼作拖动区（拖动区里的文字收不到悬停，提示会失效）。
:global(html.winWindowInset .harnessPage .electrobun-webkit-app-region-drag:not(.windowDragRegion)) {
  -webkit-app-region: no-drag;
  app-region: no-drag;
}

.harnessRemoteDialogBody {
  max-height: min(68vh, 560px);
  overflow: hidden;
}

.mirrorReviewPopover {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  .mirrorReviewHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;

    .mirrorReviewIcon {
      flex-shrink: 0;
      color: var(--uiWarningIcon);
    }

    .mirrorReviewCount {
      margin-left: auto;
      padding: 0 var(--uiSpace6);
      height: 20px;
      display: inline-flex;
      align-items: center;
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      font-size: var(--uiFontCaption);
      font-weight: 500;
    }
  }

  .mirrorReviewDesc {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: 1.6;
  }

  .mirrorReviewActions {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding-top: var(--uiSpace2);
  }
}

.subAgentPopover {
  .subAgentHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: 2px var(--uiSpace8) var(--uiSpace8);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;

    span { color: var(--uiTextSecondary); font-weight: 400; }
  }

  .subAgentPopList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    max-height: 320px;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;

    .subAgentPopItem {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace8);
      width: 100%;
      padding: var(--uiSpace8) var(--uiMenuItemPaddingX);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: transparent;
      color: var(--uiTextPrimary);
      text-align: left;
      cursor: pointer;

      &.selected { background: var(--uiFillSubtle); }
      &:hover, &:focus-visible { outline: none; background: var(--uiFillDefault); }

      .subPopDot {
        flex-shrink: 0;
        width: 7px;
        height: 7px;
        margin-top: 6px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiTextTertiary);

        &[data-status="running"] { background: var(--uiBrand); }
        &[data-status="completed"] { background: var(--uiSuccessIcon); }
        &[data-status="error"] { background: var(--uiDangerIcon); }
        &[data-status="limited"],
        &[data-status="inputRequired"],
        &[data-status="pending"] { background: var(--uiWarningIcon); }
      }

      .subPopInfo {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: 2px;
        min-width: 0;

        .subPopNameRow {
          display: flex;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;

          .subPopName {
            min-width: 0;
            overflow: hidden;
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);
            text-overflow: ellipsis;
            white-space: nowrap;
          }

          .subPopForkTag {
            flex-shrink: 0;
            padding: 0 var(--uiSpace6);
            border: 1px solid var(--uiBorderSubtle);
            border-radius: var(--uiRadiusSm);
            background: var(--uiFillSubtle);
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            line-height: var(--uiLineCaption);
            font-weight: 500;
            white-space: nowrap;
          }
        }

        .subPopForkSource {
          overflow: hidden;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .subPopSummary {
          display: -webkit-box;
          -webkit-box-orient: vertical;
          -webkit-line-clamp: 2;
          overflow: hidden;
          overflow-wrap: anywhere;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
        }
      }

      .subPopCheck {
        flex-shrink: 0;
        margin-top: 2px;
        color: var(--uiBrandText);
      }
    }
  }
}

.harnessDrawerLeft-enter-active,
.harnessDrawerLeft-leave-active,
.harnessDrawerRight-enter-active,
.harnessDrawerRight-leave-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo);

  .drawerSheet {
    transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
  }
}

.harnessDrawerLeft-enter-from,
.harnessDrawerLeft-leave-to {
  opacity: 0;

  .drawerSheet { transform: translateX(-24px); }
}

.harnessDrawerRight-enter-from,
.harnessDrawerRight-leave-to {
  opacity: 0;

  .drawerSheet { transform: translateX(24px); }
}

html.macLiveResizing .harnessPage .harnessWorkspace {
  .workspacePlate,
  .leftDockWrap,
  .rightDockWrap,
  .centerDockWrap,
  .columnResizer,
  .dockInner,
  .centerDockInner,
  .stageTopBar,
  :deep(.inspectorTabs),
  :deep(.panelHeader) {
    transition: none !important;
  }
}

@media (prefers-reduced-motion: reduce) {
  .harnessPage .harnessWorkspace {
    .workspacePlate,
    .leftDockWrap,
    .rightDockWrap,
    .centerDockWrap,
    .columnResizer,
    .dockInner,
    .centerDockInner,
    .stageTopBar,
    .columnResizer::after,
    .stageTopBar .kernelSwitcher .kernelSwitchThumb {
      transition: none;
    }

    .leftDockWrap.isCollapsed > .dockInner,
    .rightDockWrap.isCollapsed > .dockInner,
    &.swapped:not(.narrow) .workspacePlate .rightDockWrap.isCollapsed > .dockInner,
    &.maximized:not(.narrow) .workspacePlate .centerDockWrap > .centerDockInner {
      transform: none;
    }
  }
}
</style>

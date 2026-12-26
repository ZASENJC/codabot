<template>
  <main ref="pageRef" class="harnessPage" :class="{ standalone: isStandaloneApp }" data-density="dense">
    <div v-if="hasInsetTitlebar && pageVisible" class="windowDragRegion harnessDragRegion electrobun-webkit-app-region-drag" :class="{ aboveDrawer: effectiveNarrow && (leftDrawerOpen || rightDrawerOpen) }" aria-hidden="true" />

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
      <!-- 左右侧边栏缩放展开按钮与右栏放大按钮：始终固定在工作区最左侧 / 最右侧，不随侧栏收放或中右互换位移 -->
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
        v-if="!effectiveNarrow"
        type="button"
        class="workspaceSidebarToggle maximize electrobun-webkit-app-region-no-drag"
        :class="{ active: inspectorMaximized }"
        :aria-pressed="inspectorMaximized"
        :aria-label="inspectorMaximized ? '还原三栏视图' : '放大右栏'"
        :title="maximizeToggleTitle"
        @click="toggleInspectorMaximize">
        <icon-arrows-minimize v-if="inspectorMaximized" :size="16" aria-hidden="true" />
        <icon-arrows-maximize v-else :size="16" aria-hidden="true" />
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
              :failedDirectories="failedDirectories"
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
              :sessionRunning="sessionRunning"
              :sessionUnread="sessionUnread"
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
              @reloadProjectSessions="loadProjectSessions"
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
                :failedDirectories="failedDirectories"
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
                :sessionRunning="sessionRunning"
                :sessionUnread="sessionUnread"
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
                @reloadProjectSessions="loadProjectSessions"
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
            <div class="barLeft" :class="{ titled: Boolean(displaySessionName) }">
              <button
                v-if="agentState.parentFile"
                type="button"
                class="barIconBtn"
                aria-label="返回父 Agent"
                title="返回父 Agent"
                @click="!switchingDirectory && agentView?.backToParent?.()">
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
                <ul class="subAgentPopList">
                  <li v-for="sub in agentState.subAgents" :key="sub.file">
                    <button
                      type="button"
                      class="subAgentPopItem"
                      :class="{ selected: sub.file === agentState.sessionFile }"
                      :data-status="sub.status"
                      :aria-current="sub.file === agentState.sessionFile || undefined"
                      :aria-label="`${sub.name}，${subAgentMarks[sub.status].label}`"
                      :title="`${sub.name} · ${subAgentMarks[sub.status].label}`"
                      @click="selectSubAgentFromPopover(sub.file)">
                      <span class="subPopMark" aria-hidden="true">
                        <component :is="subAgentMarks[sub.status].icon" v-if="subAgentMarks[sub.status].icon" :size="13" />
                        <span v-else class="subPopPulse" />
                      </span>
                      <span class="subPopName">{{ sub.name }}</span>
                      <icon-git-fork v-if="sub.context === 'fork'" class="subPopFork" :size="13" :title="forkSourceTitle(sub)" />
                      <span v-if="sub.result || sub.task" class="subPopSummary">{{ sub.result || sub.task }}</span>
                    </button>
                  </li>
                </ul>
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
                <span class="reconnectLabel">连接主机</span>
              </button>
              <!-- 与「连接主机」同一处：主机连上后才出现，文字变长只占标题的位置，不推动右边的按钮 -->
              <linkButton v-if="linkMirror" stage :status="linkMirror" :terminal="stageTerminal" />

              <!-- 内核切换条与分支选择器保持同等胶囊尺度（harnessTermViewDesign §6.1）；顶栏不足 480px 时换成下面的 kernelFold -->
              <div
                v-if="currentKernel"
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
                  v-for="kernel in kernelChoices"
                  :key="kernel.family"
                  type="button"
                  class="kernelSwitchBtn"
                  :class="{ active: kernel.active }"
                  :aria-pressed="kernel.active"
                  :aria-label="kernel.label"
                  :title="kernelSwitchTitle(kernel.target)"
                  @click="selectKernel(kernel.target)">
                  <span class="kernelMark" aria-hidden="true">
                    <img :src="kernel.logo" class="kernelLogo" :class="{ monochrome: kernel.family === 'codex' }" alt="" />
                    <span v-if="kernel.warning" class="kernelWarnDot" :title="kernel.warning" />
                  </span>
                </button>
                <button
                  v-if="hostCapabilities.kernelManage"
                  type="button"
                  class="kernelSwitchBtn"
                  aria-label="管理本机内核"
                  title="管理本机内核"
                  @click="openSettingsPanel('kernels')">
                  <icon-plus :size="14" aria-hidden="true" />
                </button>
              </div>
              <!-- 只留当前内核，点开再选，把位置让给会话标题 -->
              <div v-if="currentKernel" class="kernelFold">
                <dropdownMenu ref="kernelMenuRef" placement="bottom-end" menuLabel="选择会话内核" @command="onKernelMenu">
                  <button
                    type="button"
                    class="barPillBtn"
                    :aria-label="`会话内核：${currentKernel.label}`"
                    :title="kernelSwitchTitle(currentKernel.target)">
                    <span class="kernelMark" aria-hidden="true">
                      <img :src="currentKernel.logo" class="kernelLogo" :class="{ monochrome: currentKernel.family === 'codex' }" alt="" />
                      <span v-if="currentKernel.warning" class="kernelWarnDot" :title="currentKernel.warning" />
                    </span>
                    <icon-chevron-down class="kernelFoldCaret" :size="12" aria-hidden="true" />
                  </button>
                  <template #dropdown>
                    <dropdownItem
                      v-for="kernel in kernelChoices"
                      :key="kernel.family"
                      :command="kernel.target"
                      :selected="kernel.active"
                      :title="kernelSwitchTitle(kernel.target)">
                      <span class="kernelMark" aria-hidden="true">
                        <img :src="kernel.logo" class="kernelLogo" :class="{ monochrome: kernel.family === 'codex' }" alt="" />
                        <span v-if="kernel.warning" class="kernelWarnDot" />
                      </span>
                      {{ kernel.label }}
                    </dropdownItem>
                    <dropdownItem v-if="hostCapabilities.kernelManage" command="manage" divided>
                      <icon-plus :size="16" aria-hidden="true" />
                      管理本机内核
                    </dropdownItem>
                  </template>
                </dropdownMenu>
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
                @openSettings="openSettingsPanel"
                @switchToCoda="selectKernel('codacli')"
                @switchToRemoteAgy="selectKernel('tui:agy', true)"
                @switchToRemoteCodex="selectKernel('tui:codex', true)" />
              <ccConversation
                v-if="isRemoteTuiKernel(activeKernel)"
                ref="ccViewRef"
                :directory="currentDirectory"
                :store="ccStore"
                :key="activeKernel"
                :adapter="remoteAdapter"
                :localAgyAvailable="acpKernelAvailable"
                @openTerminal="openCcTerminal"
                @openRemote="openRemoteForCc"
                @showRemoteFiles="showRemoteFiles"
                @switchToLocalAgy="selectKernel('acp:agy', true)"
                @switchToLocalCodex="selectKernel('acp:codex', true)"
                @draftHostChange="ccDraftHostId = $event" />
              <selectionQuoteMenu
                :root="piStageRef"
                :active="stageActive"
                :contextKey="quoteContextKey"
                @quote="onQuoteReply" />
              <conversationLinks
                v-if="!isGuidePreview"
                :root="piStageRef"
                :active="stageActive"
                :place="linkPlace"
                @openFile="openFileInInspector"
                @showRemoteFiles="showRemoteFiles" />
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
                :maximized="!effectiveNarrow && inspectorMaximized"
                :chatDrawerOpen="!effectiveNarrow && maximizedChatOpen"
                :streaming="isAnySessionRunning"
                :reserveLeft="inspectorReserveLeft"
                :reserveRight="inspectorReserveRight"
                :isGuidePreview="isGuidePreview && !currentDirectory"
                :closable="effectiveNarrow"
                :drawerMaximized="rightDrawerMaximized"
                :maximizeTitle="maximizeToggleTitle"
                :panelOpen="rightSidebarOpen"
                :beforeCheckout="beforeBranchCheckout"
                :beforeDiscard="beforeGitDiscard"
                :windowDrag="!effectiveNarrow"
                @closeBrowserTab="closeBrowserTab"
                @collapse="collapseRight"
                @toggleSwap="toggleCenterRightSwap"
                @toggleMaximize="toggleInspectorMaximize"
                @toggleChatDrawer="maximizedChatOpen = !maximizedChatOpen"
                @gitSummary="onGitSummary"
                @quote="onInspectorQuote" />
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
          <div ref="narrowDrawerSlotRef" class="drawerSheet right" :class="{ maximized: rightDrawerMaximized }" role="dialog" aria-label="代码文件与变更检视抽屉" />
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
                <g transform="translate(12 12) scale(1.32) translate(-12 -12)">
                  <path class="markInk" d="M7.9 8.95 4.85 12 7.9 15.05 M16.12 8.8 19.32 12 16.12 15.2" />
                  <path class="markSlash" d="M13.28 7 10.72 17" />
                </g>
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
                <g transform="translate(12 12) scale(1.32) translate(-12 -12)">
                  <path class="markInk" d="M7.9 8.95 4.85 12 7.9 15.05 M16.12 8.8 19.32 12 16.12 15.2" />
                  <path class="markSlash" d="M13.28 7 10.72 17" />
                </g>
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
      :inspectorMaximized="effectiveNarrow ? rightDrawerOpen && rightDrawerMaximized : inspectorMaximized"
      :centerRightSwapped="centerRightSwapped"
      :effectiveNarrow="effectiveNarrow"
      @selectSession="onSelectProjectSession"
      @selectProject="selectProjectDirectory"
      @openFile="openFileInInspector"
      @runCommand="onSearchCommand" />
    <settings v-if="pageVisible" v-model="settingsVisible" :panel="settingsPanel" />
  </main>
</template>

<script setup lang="ts">
import { computed, getCurrentInstance, nextTick, onBeforeUnmount, onMounted, provide, reactive, ref, toRef, watch, type Component } from "vue";
import { onBeforeRouteLeave, useRoute } from "vue-router";
import { useSessionActions, useSessionPreferences } from "./useSessionActions";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconArrowLeft,
  IconArrowsMaximize,
  IconArrowsMinimize,
  IconCheck,
  IconChevronDown,
  IconClock,
  IconCloud,
  IconFolder,
  IconFolderOpen,
  IconFolderPlus,
  IconGitFork,
  IconLayoutSidebar,
  IconLayoutSidebarRight,
  IconPlayerStop,
  IconPlugConnected,
  IconPlus,
  IconServer,
  IconSettings,
  IconUsersGroup,
} from "@tabler/icons-vue";
import { acpDirectoryOf, isRemoteTuiKernel, useSessionProjection } from "./useSessionProjection";
import { useRemoteHistory } from "./useRemoteHistory";
import { useHarnessColumns } from "./useHarnessColumns";
import { formatShortPath, projectBaseName } from "./format";
import {
  useHost,
  type AgentHandle,
  type HarnessProject,
  type HarnessNewsDraft,
  type HarnessPulseTarget,
  type HarnessQuoteItem,
  type WorkspacePickerHandle,
} from "./host";
import type { AgentSubAgent } from "@coda/contracts/agent/types";
import type { AcpVendor, HarnessKernelId } from "@coda/contracts/harnessAcp";
import type { HarnessKernelFamily } from "@coda/contracts/harnessKernels";
import type { HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";
import sessionStart from "./sessionStart.vue";
import fileMentionMenu from "./fileMentionMenu.vue";
import acpConversation from "./acp/acpConversation.vue";
import {
  acpVendorLabels,
  createAcpSessionStore,
  isAcpFileKey,
  isAcpKernel,
  type AcpSessionStore,
} from "./acp/acpSession";
import antigravityLogo from "./acp/antigravityLogo.svg";
import codexLogo from "./acp/codexLogo.svg";
import deepseekLogo from "./acp/deepseekLogo.svg";
import ccConversation from "./cc/ccConversation.vue";
import { parseTuiFileKey, sessionAdapter, tuiFileKey } from "./cc/ccSession";
import claudeCodeLogo from "./cc/claudeCodeLogo.svg";
import harnessLeftRail from "./leftRail/harnessLeftRail.vue";
import harnessSearchModal from "./harnessSearchModal.vue";
import { availableSlashActions, type HarnessCommandId } from "./slashActions";
import { installScrollReveal } from "./scrollReveal";
import sessionServices from "./sessionServices.vue";
import rightSidebar from "./remote/rightSidebar.vue";
import { useRemotePanel } from "./useRemotePanel";
import { useSessionTerminals } from "./useSessionTerminals";
import { openTerminalChatKey } from "./remote/remoteSession";
import archiveDialog from "./remote/sync/archiveDialog.vue";
import approvalStack from "./remote/toolkit/approvalStack.vue";
import { normalizePath, pathWithin, samePath } from "./remote/sync/syncFormat";
import { dirsOf } from "./remote/terminalTree";
import { forgetNewAcpDrafts } from "./acp/acpDrafts";
import { useProjectNavigation, waitForHistory, type ProjectAction, type NavigationResult } from "./useProjectNavigation";
import { useWorktreeGroups } from "./remote/sync/worktreeGroups";
import linkButton from "./remote/link/linkButton.vue";
import { linkTerminalKey, useLinkStore } from "./remote/link/linkStore";
import harnessInspectorPanel, { type HarnessInspectorTab } from "./rightInspector/harnessInspectorPanel.vue";
import accountQuotaPopover from "./quota/accountQuotaPopover.vue";
import conversationLinks from "./rows/conversationLinks.vue";
import selectionQuoteMenu from "./rows/selectionQuoteMenu.vue";
import { formatQuotedPrompt } from "./rows/quoteReply";
import gitBranchPicker from "./rightInspector/gitBranchPicker.vue";
import type { GitSummary } from "./rightInspector/gitDiffInspector.vue";
import { fetchGitStatus, isAbortError } from "./gitApi";

const {
  browser: browserBridge,
  workspace: workspaceStore,
  pendingDirectory,
  pendingPulseTarget,
  pendingNewsDraft,
  hasInsetTitlebar,
  hostCapabilities,
  kernelPrefs,
  isStandaloneApp = false,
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
  components: { agent, settings, actionButton, dropdownItem, dropdownMenu, modalDialog, popoverPanel, textInput, workspacePicker, harnessMark },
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
const projectOrderStorageKey = "coda.harness.projectOrder";
const pinnedProjectsStorageKey = "coda.harness.pinnedProjects";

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

const projectList = toRef(workspaceStore, "projectList");
const stableProjectOrder = ref<string[]>(loadSavedStringArray(projectOrderStorageKey));
const pinnedProjects = ref<string[]>(loadSavedStringArray(pinnedProjectsStorageKey));
const preferences = useSessionPreferences();
const { pinnedSessions, archivedExternalSessions, onTogglePinSession } = preferences;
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
const preferredCodexKernel = ref<"acp:codex" | "tui:codex" | null>(null);
const codexActive = computed(() => activeKernel.value === "acp:codex" || activeKernel.value === "tui:codex");
const remoteAdapter = computed(() => activeKernel.value === "tui:codex" ? "codex" : activeKernel.value === "tui:agy" ? "agy" : "claudeCode");
const preferredAgyKernel = ref<"acp:agy" | "tui:agy" | null>(null);
const acpViewRef = ref<{
  hasDraft?: () => boolean;
  draftRevision?: symbol;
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

// 「变更」页引用代码：对话此刻被右栏盖住时提示一句，否则输入框里直接可见。
function onInspectorQuote(quote: HarnessQuoteItem, done?: (accepted: boolean) => void) {
  return onQuoteReply(quote, accepted => {
    if (accepted && (effectiveNarrow.value || centerDockHidden.value)) toast.success("已加到对话输入框");
    done?.(accepted);
  });
}
const kernelLabels: Record<HarnessKernelFamily, string> = { coda: "Coda", claudeCode: "Claude Code", ...acpVendorLabels };
const kernelLogos: Record<HarnessKernelFamily, string> = {
  coda: "/logoMark.svg",
  agy: antigravityLogo,
  claudeCode: claudeCodeLogo,
  codex: codexLogo,
  dsh: deepseekLogo,
};
const kernelSwitchRef = ref<HTMLElement>();
const kernelMenuRef = ref<{ handleClose(): void }>();
const kernelThumbLeft = ref(0);
const kernelThumbWidth = ref(0);
const kernelThumbReady = ref(false);
const kernelThumbStyle = computed(() => ({
  width: `${kernelThumbWidth.value}px`,
  transform: `translateX(${kernelThumbLeft.value}px)`,
}));
let kernelSwitchObserver: ResizeObserver | undefined;

function updateKernelThumb() {
  const btn = kernelSwitchRef.value?.querySelector<HTMLElement>(".kernelSwitchBtn.active");
  if (!btn?.offsetWidth) {
    kernelThumbReady.value = false;
    return;
  }
  // 顶栏变宽、整条重新显示时，窄屏菜单的按钮已隐藏，菜单一并收起，免得留在屏幕角上。
  kernelMenuRef.value?.handleClose();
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

// Codex 本机轻量探测与远端主机各自决定可用性。
const dshKernelVisible = computed(() =>
  !isGuidePreview.value && kernelShown("dsh") && (dshStore.detected.value || activeKernel.value === "acp:dsh"),
);
const codexKernelVisible = computed(() =>
  !isGuidePreview.value && kernelShown("codex") && (codexActive.value || codexStore.detected.value || remoteSession.hosts.value.length > 0),
);
const codexSwitchTarget = computed(() => preferredCodexKernel.value ?? (codexStore.detected.value ? "acp:codex" : "tui:codex"));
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

const kernelFamilyIds: readonly HarnessKernelFamily[] = ["coda", "agy", "claudeCode", "codex", "dsh"];

function kernelFamily(kernel: HarnessKernelId): HarnessKernelFamily {
  return kernel === "codacli" ? "coda" : kernel.slice(4) as HarnessKernelFamily;
}

// 正在使用的内核总是显示，免得从左栏打开旧会话后切换条上没有选中项。
function kernelShown(family: HarnessKernelFamily): boolean {
  return !kernelPrefs?.value.hidden.includes(family) || kernelFamily(activeKernel.value) === family;
}

// 切到某家内核时用的位置：正在用的就是当前位置，其他按上次的选择或本机是否可用。
function kernelTarget(family: HarnessKernelFamily): HarnessKernelId {
  if (kernelFamily(activeKernel.value) === family) return activeKernel.value;
  switch (family) {
    case "coda": return "codacli";
    case "agy": return agySwitchTarget.value;
    case "claudeCode": return "tui:claudeCode";
    case "codex": return codexSwitchTarget.value;
    case "dsh": return "acp:dsh";
  }
}

// 标志角上的提示点，内容是悬停说明；空串表示没有。
function kernelWarning(family: HarnessKernelFamily): string {
  if (family === "agy" && acpAuthRequired.value && (activeKernel.value === "acp:agy" || agySwitchTarget.value === "acp:agy")) {
    return "尚未登录官方 Antigravity 账号";
  }
  if (family === "codex" && codexAuthRequired.value && kernelTarget(family) === "acp:codex") {
    return "尚未登录本机 Codex 账号（也可使用 Coda 模型）";
  }
  return family === "dsh" && dshStore.versionBlocked.value ? "本机 DeepSeek Harness 的版本暂未经 Coda 验证" : "";
}

// 顶栏切换条与窄屏菜单共用。本机与远程的同一家只占一项；Codex 与 DeepSeek 要探测到（或已配远程主机）才出现。
const kernelChoices = computed(() => kernelFamilyIds
  .filter(family => family === "codex" ? codexKernelVisible.value : family === "dsh" ? dshKernelVisible.value : kernelShown(family))
  .map(family => ({
    family,
    label: kernelLabels[family],
    logo: kernelLogos[family],
    target: kernelTarget(family),
    active: kernelFamily(activeKernel.value) === family,
    warning: kernelWarning(family),
  })));
// 未打开工程、子会话与引导预览下没有内核可选，顶栏不显示切换条。
const currentKernel = computed(() => isGuidePreview.value || !currentDirectory.value || agentState.parentFile
  ? undefined
  : kernelChoices.value.find(kernel => kernel.active));

function kernelReady(family: HarnessKernelFamily): boolean {
  const hasHost = remoteSession.hosts.value.length > 0;
  switch (family) {
    case "coda": return true;
    case "agy": return acpKernelAvailable.value || hasHost;
    case "claudeCode": return hasHost;
    case "codex": return codexStore.detected.value || hasHost;
    case "dsh": return dshStore.detected.value && !dshStore.versionBlocked.value;
  }
}

// 打开工程与新建对话用的内核：先用设置里的默认内核；没设或还不能用时沿用当前的，当前的已被隐藏则换成第一个可用的。
function freshKernel(): HarnessKernelId {
  const active = activeKernel.value;
  const prefs = kernelPrefs?.value;
  if (!prefs) return active;
  const current = kernelFamily(active);
  let family = prefs.default && kernelReady(prefs.default) ? prefs.default : current;
  if (prefs.hidden.includes(family)) {
    family = kernelFamilyIds.find(id => !prefs.hidden.includes(id) && kernelReady(id)) ?? current;
  }
  return kernelTarget(family);
}

const ccDraftHostId = ref("");
// 仅本机 Antigravity / Codex、远程 Antigravity / Claude Code 支持账号额度；本机还需检查 usage 能力。
const activeQuotaKernel = computed<Exclude<HarnessKernelId, "codacli" | "acp:dsh" | "tui:codex"> | null>(() => {
  const kernel = activeKernel.value;
  if (kernel === "codacli" || kernel === "acp:dsh" || kernel === "tui:codex") return null;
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

const agentView = ref<AgentHandle>();
const directoryPickerRef = ref<WorkspacePickerHandle>();
const rightInspectorRef = ref<InstanceType<typeof harnessInspectorPanel>>();

const { navigate, pending: pendingProjectAction, switchingDirectory } = useProjectNavigation(runProjectAction, toast);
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

const gitSummary = reactive<GitSummary>({
  isRepo: false,
  branch: "",
  changedCount: 0,
  prefix: "",
  repoRoot: "",
});
let gitSummaryAbort: AbortController | undefined;
let gitSummarySeq = 0;

const pageRef = ref<HTMLElement>();
const narrowDrawerSlotRef = ref<HTMLElement>();
let disposeScrollReveal: (() => void) | undefined;
const {
  workspaceRef, leftDockRef, centerDockRef, rightDockRef, resizingSide, effectiveNarrow,
  leftDrawerOpen, rightDrawerOpen, rightDrawerMaximized, inspectorMaximized, maximizedChatOpen, centerRightSwapped,
  leftDockHidden, rightResizerHidden, rightDockHidden, centerDockHidden, rightCollapsed,
  leftSidebarOpen, rightSidebarOpen, stageReserveLeft, stageReserveRight, inspectorReserveLeft, inspectorReserveRight,
  minLeftWidth, maxLeftWidth, minRightSlotWidth, maxRightWidth, effectiveColumnWidths,
  leftDockStyle, leftDockInnerStyle, centerDockStyle, rightDockStyle, rightDockInnerStyle,
  onResizerPointerDown, onResizerPointerMove, finishResize, resetColumnWidth, onResizerKeydown,
  toggleCenterRightSwap, toggleInspectorMaximize, closeRightDrawer, toggleLeftSidebar, expandRight, collapseRight, toggleRightSidebar,
} = useHarnessColumns(() => Boolean(rightInspectorRef.value?.isDirty()));

const {
  remoteSession, ccStore, syncStore, inspectorTab, lastLocalTab, remoteFaceOpen, emptyRemoteOpen, emptyRemoteTab,
  mirrorOf, currentMirror, currentMirrorTitle, mirrorReviewPopoverOpen, mirrorPendingCount, openMirrorReview,
  overallTone, toneOf, toneText, reconnectTarget, reconnectMirror, focusMirrorTerminal, focusRemoteTarget,
  openCcTerminal, openRemoteForCc, showRemoteFiles, toggleRemoteInspector, toggleEmptyRemote, openRemoteAdd, disposeRemotePanel,
} = useRemotePanel({
  currentDirectory, activeKernel, allAcpStores, hasWorkspace, isGuidePreview, effectiveNarrow, rightSidebarOpen, expandRight,
});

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

// 页面在屏上（分屏时非活动分区也算）：渲染、已读标记与浏览器预览按它；快捷键与切换工程等交接仍只认活动分区（appMode）。
const pageVisible = computed(() => pane?.isVisible() ?? appMode.value === "harness");
const gitTabVisible = computed(() => rightSidebarOpen.value && inspectorTab.value === "git");

const projection = useSessionProjection({
  currentDirectory, displayProjects, activeKernel, acpStores, ccStore, archivedExternalSessions, isGuidePreview,
  previewDirectory: previewProjects[0]!.directory,
  viewed: computed(() => pageVisible.value && !centerDockHidden.value),
});
const {
  agentState, onAgentStateChange, loadingDirectories, failedDirectories, loadProjectSessions, refreshAllProjectSessions,
  displaySessionsByDirectory, displayHistory, displaySessionFile, displaySessionName, displayRunningFiles, isAnySessionRunning,
  isCurrentSessionDraft, hasListedUnread, sessionRunning, sessionUnread, parseAcpTarget, activeAcpStore,
} = projection;
const activeAcpLabel = computed(() => acpVendorLabels[activeAcpStore.value?.vendor ?? "agy"]);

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
const maximizeToggleTitle = computed(() => {
  const label = effectiveNarrow.value
    ? (rightDrawerMaximized.value ? "还原右栏" : "放大右栏")
    : (inspectorMaximized.value ? "还原三栏视图" : "放大右栏");
  const hint = appShortcutHint?.("harness.toggleMaximize");
  return hint ? `${label} (${hint})` : label;
});
function openGitInspector() {
  inspectorTab.value = "git";
  expandRight();
  void rightInspectorRef.value?.refreshGit();
}

function openSearchModal() {
  searchModalVisible.value = true;
}

function openFileInInspector(path: string, line?: number) {
  inspectorTab.value = "files";
  expandRight();
  void nextTick(() => {
    void rightInspectorRef.value?.openFile(path, line);
  });
}

// 中栏选区与链接层只在会话露着时响应。
const stageActive = computed(() => pageVisible.value && !centerDockHidden.value && !leftDrawerOpen.value && !rightDrawerOpen.value
  && !searchModalVisible.value && !settingsVisible.value && Boolean(currentDirectory.value));

/** 会话里的路径按哪里解析：远程会话在它的主机上，依次试终端用过的目录与会话目录。 */
const linkPlace = computed(() => {
  if (!isRemoteTuiKernel(activeKernel.value)) return currentDirectory.value ? { directories: [currentDirectory.value] } : undefined;
  const session = ccStore.activeSession.value;
  if (!session) return undefined;
  const terminal = ccStore.activeTerminal.value;
  return { hostId: session.hostId, directories: [...new Set([...(terminal ? dirsOf(terminal) : []), session.cwd])] };
});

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
      toggleInspectorMaximize();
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

// 与切换分支同一条规则：同仓库还有回合或后台任务在跑时不放弃修改。
function beforeGitDiscard(): boolean {
  const kernels = findRunningCheckoutKernels(displayDirectory.value);
  if (!kernels.length) return true;
  toast.warning(`当前工程或同仓库目录下仍有对话或后台任务正在执行（${kernels.join("、")}），请等待结束后再放弃修改`);
  return false;
}

function onBranchSwitched(branch: string) {
  gitSummary.branch = branch;
  rightInspectorRef.value?.refreshAfterTurn();
  if ((!rightInspectorRef.value || !gitTabVisible.value) && displayDirectory.value) {
    void refreshGitSummary(displayDirectory.value);
  }
}


watch(
  kernelChoices,
  () => {
    void nextTick(updateKernelThumb);
  },
  { immediate: true },
);

provide(openTerminalChatKey, async terminalId => {
  const directory = currentDirectory.value;
  if (!directory) {
    toast.info("请先打开工程，再将终端接入中栏");
    return;
  }
  const target = remoteSession.terminals.value.find(t => t.terminalId === terminalId);
  if (!target || target.agent.adapter === "generic" || target.status !== "running") return;
  const existing = ccStore.sessions.value.find(s => s.terminalId === terminalId && sessionAdapter(s) === target.agent.adapter);
  const id = existing?.sessionId ?? await ccStore.attachTerminal(terminalId, directory, false);
  if (!id || directory !== currentDirectory.value || remoteSession.activeTerminal.value?.terminalId !== terminalId) return;
  const item = ccStore.sessionById(id);
  if (!item || sessionAdapter(item) !== target.agent.adapter) return;
  if (effectiveNarrow.value && rightDrawerOpen.value && !(await closeRightDrawer())) return;
  inspectorMaximized.value = false;
  await selectProjectSession(item.project || directory, tuiFileKey(sessionAdapter(item), id));
});
const availableActions = computed(() => availableSlashActions(isGuidePreview.value));
const sessionSlashActions = computed(() => availableActions.value.map(({ id, name, title, description, keywords }) => ({
  name, title, description, keywords, run: () => onSearchCommand(id),
})));
provide(agentScopeKey, {
  kind: "project",
  surface: "harness",
  sessionStart,
  fileMentionMenu,
  slashActions: () => sessionSlashActions.value,
  directory: () => currentDirectory.value || undefined,
  beginHistoryRead: projection.beginAgentHistoryRead,
  beginRename(directory, file) {
    const commit = projection.beginSessionChange(directory, file);
    return name => commit({ name });
  },
  openBrowserInSidebar,
});

const { onOpenSessionTerminal, onCloseSessionTerminal } = useSessionTerminals({
  ccStore, remoteSession, selectProjectSession, openCcTerminal,
  isCurrent: (directory, file) => directory === currentDirectory.value && displaySessionFile.value === file,
});

function onOpenSessionTerminalFromDrawer(directory: string, file: string) {
  leftDrawerOpen.value = false;
  void onOpenSessionTerminal(directory, file);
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
const openWorkspaceHook = async (directory: string) => await activateDirectory(directory) === "done";
const openSessionHook = async (directory: string, file: string) => await selectProjectSession(directory, file) === "done";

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
  openSession: openSessionHook,
};

const unregisterLinkHooks = linkStore.registerHooks(linkHooks);

// 中栏顶栏的「联调」按钮：远程会话所在的终端，以及要联调的绑定（主机没连上且没在联调时缺省，由「连接主机」代替）。
// 远程会话取它所在主机、所在目录的绑定；其余会话取正在联调的，再取右栏所选主机的。
const stageTerminal = computed(() => {
  const terminal = isRemoteTuiKernel(activeKernel.value) ? ccStore.activeTerminal.value : undefined;
  return terminal?.status === "ended" ? undefined : terminal;
});
const linkMirror = computed(() => {
  if (isGuidePreview.value || !currentDirectory.value) return undefined;
  const linkOf = (item: HarnessSyncStatus) => {
    const link = linkStore.links.value[item.binding.bindingId];
    return link?.active ? link : undefined;
  };
  const isRemote = isRemoteTuiKernel(activeKernel.value);
  const hostId = isRemote ? activeQuotaHostId.value : remoteSession.selectedHostId.value;
  const terminal = stageTerminal.value;
  const cwd = isRemote ? terminal?.workDir ?? ccStore.activeSession.value?.cwd ?? "" : "";
  const mirrors = syncStore.forProject(currentDirectory.value).filter(item => !isRemote || item.binding.hostId === hostId);
  // 已经加入联调的终端看那个联调；否则取它所在目录最里层的绑定：工作树另开成工程后有自己的绑定，本机命令要落在那个工程里。
  const around = [...mirrors, ...syncStore.forHost(hostId)]
    .filter(item => pathWithin(cwd, item.binding.remotePath))
    .sort((a, b) => normalizePath(b.binding.remotePath).length - normalizePath(a.binding.remotePath).length);
  const mirror = (terminal && syncStore.forHost(hostId).find(item => linkOf(item)?.settings.terminals.includes(linkTerminalKey(terminal))))
    ?? around[0]
    ?? mirrors.find(linkOf)
    ?? mirrors.find(item => item.binding.hostId === hostId)
    ?? mirrors[0];
  if (!mirror) return undefined;
  const connected = remoteSession.hostStates.value[mirror.binding.hostId]?.status === "connected";
  return connected || linkOf(mirror) ? mirror : undefined;
});

watch(currentDirectory, directory => {
  syncStore.workspaceDirectory.value = directory;
  focusMirrorTerminal(directory);
  if (directory && isAcpKernel(activeKernel.value) && pendingProjectAction.value?.kind !== "select" && pendingProjectAction.value?.kind !== "newChat") {
    void prepareAcpDraft(directory);
  }
}, { immediate: true });
// 远程面板点终端标签时据此找到绑定所属的工程（绑定可落在工程子目录里）。
watch(() => displayProjects.value.map(item => item.directory), directories => {
  syncStore.projectDirectories.value = directories;
}, { immediate: true });

const { hasMoreSessionsByDirectory, loadingMoreSessionsByDirectory, onExpandProjectMore, syncAllBoundRemoteHistory } =
  useRemoteHistory({ displayProjects, currentDirectory, isGuidePreview, remoteSession, ccStore, allAcpStores });

// 各供应商就绪（已探测到且已认证）后读取各工程的历史会话；若当前正停在该内核的空态则自动补建草稿。
for (const store of allAcpStores) {
  watch(
    () => store.status.value?.available && store.status.value.authState === "authenticated",
    authenticated => {
      if (!authenticated || (isGuidePreview.value && !currentDirectory.value)) return;
      for (const project of displayProjects.value) {
        void store.loadDirectorySessions(project.directory);
      }
      if (activeKernel.value === store.kernel && currentDirectory.value && !store.activeSessionId.value && pendingProjectAction.value?.kind !== "select") {
        void prepareAcpDraft(currentDirectory.value, store);
      }
    },
  );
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
  onSelectSession(file);
}

// 与会话里子代理小块同一套状态图标；进行中没有图标，画呼吸光点。
const subAgentMarks: Record<AgentSubAgent["status"], { label: string; icon?: Component }> = {
  running: { label: "进行中" },
  completed: { label: "已完成", icon: IconCheck },
  error: { label: "失败", icon: IconAlertCircle },
  limited: { label: "达到限制", icon: IconPlayerStop },
  cancelled: { label: "已取消", icon: IconPlayerStop },
  inputRequired: { label: "等待补充", icon: IconClock },
};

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
  const label = target === "tui:codex" ? "远程 Codex" : target === "acp:agy"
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

function onKernelMenu(command: HarnessKernelId | "manage") {
  if (command === "manage") openSettingsPanel("kernels");
  else selectKernel(command);
}

function selectKernel(target: HarnessKernelId, rememberLocation = false) {
  if (switchingDirectory.value) return;
  startupKernelPending = false;
  if (rememberLocation && (target === "acp:codex" || target === "tui:codex")) {
    preferredCodexKernel.value = target;
  }
  if (rememberLocation && (target === "acp:agy" || target === "tui:agy")) {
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

// 首次打开时停在新对话页：等本机探测与远程主机读完再换到默认内核；期间主人已经操作过、或带着跳转目标进来就不再换。
let startupKernelPending = !isGuidePreview.value && !pendingPulseTarget?.value && !pendingNewsDraft?.value
  && Boolean(kernelPrefs?.value.default || kernelPrefs?.value.hidden.length);

function applyStartupKernel() {
  if (!startupKernelPending) return;
  if (switchingDirectory.value) {
    const stop = watch(switchingDirectory, busy => {
      if (busy) return;
      stop();
      applyStartupKernel();
    });
    return;
  }
  startupKernelPending = false;
  if (activeKernel.value === "codacli" && isCurrentSessionDraft.value && !agentView.value?.isBusy()) selectKernel(freshKernel());
}

function onNewChat() {
  return navigate({ kind: "newChat", directory: currentDirectory.value });
}

async function createChat(kernel: HarnessKernelId, signal: AbortSignal): Promise<NavigationResult> {
  if (effectiveNarrow.value && rightDrawerOpen.value && !(await closeRightDrawer())) return "cancelled";
  if (signal.aborted) return "cancelled";
  searchModalVisible.value = false;
  leftDrawerOpen.value = false;
  subAgentsVisible.value = false;
  editingTitle.value = false;
  if (!effectiveNarrow.value && inspectorMaximized.value && !maximizedChatOpen.value) {
    maximizedChatOpen.value = true;
  }
  const directory = currentDirectory.value;
  activeKernel.value = kernel;
  if (isAcpKernel(kernel)) {
    await prepareAcpDraft(directory);
  } else if (isRemoteTuiKernel(kernel)) {
    ccStore.clearActive();
    remoteSession.start();
  } else {
    await agentView.value?.newConversation?.();
  }
  await nextTick();
  if (signal.aborted || currentDirectory.value !== directory || activeKernel.value !== kernel) return "cancelled";
  if (isPageActive()) focusActiveInput();
  return "done";
}

function onNewChatFromDrawer() {
  leftDrawerOpen.value = false;
  void onNewChat();
}

function onNewChatInProject(directory: string) {
  void navigate({ kind: "newChat", directory });
}

function onNewChatInProjectFromDrawer(directory: string) {
  leftDrawerOpen.value = false;
  onNewChatInProject(directory);
}

function onRefreshSessions() {
  void agentView.value?.loadHistory?.(!agentState.initialized);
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
  void selectProjectSession(currentDirectory.value, file);
}

async function selectSession(file: string, signal: AbortSignal): Promise<NavigationResult> {
  const tui = parseTuiFileKey(file);
  const acp = parseAcpTarget(file);
  if (tui) {
    activeKernel.value = `tui:${tui.adapter}`;
    ccStore.select(tui.sessionId);
    remoteSession.start();
  } else if (acp) {
    activeKernel.value = acp.kernel;
    if (!await acp.store.openSession(currentDirectory.value, acp.sessionId)) return "failed";
  } else {
    activeKernel.value = "codacli";
    await agentView.value?.selectConversation?.(file);
  }
  await nextTick();
  if (signal.aborted) return "cancelled";
  if (displaySessionFile.value !== file) return "failed";
  if (tui) ccViewRef.value?.scrollToBottom?.();
  if (acp) acpViewRef.value?.scrollToBottom?.();
  return "done";
}

function onSelectSessionFromDrawer(file: string) {
  leftDrawerOpen.value = false;
  onSelectSession(file);
}

function onSelectProjectSession(directory: string, file: string) {
  void selectProjectSession(directory, file);
}

function selectProjectSession(directory: string, file: string) {
  return file ? navigate({ kind: "select", directory, file }) : Promise.resolve("failed" as const);
}

function onSelectProjectSessionFromDrawer(directory: string, file: string) {
  leftDrawerOpen.value = false;
  onSelectProjectSession(directory, file);
}

const { onRenameProjectSession, onArchiveProjectSession, onRemoveProjectSession, forgetSessions } =
  useSessionActions({ currentDirectory, isGuidePreview, agentView, ccStore, preferences, projection, onSelectSession });

function onTogglePinProject(directory: string) {
  if (!directory) return;
  const exists = pinnedProjects.value.includes(directory);
  const next = exists
    ? pinnedProjects.value.filter(item => item !== directory)
    : [directory, ...pinnedProjects.value];
  pinnedProjects.value = next;
  saveStringArray(pinnedProjectsStorageKey, next);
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

function activateDirectory(directory: string, silent = false) {
  return navigate({ kind: "open", directory, silent });
}

function enterFreshKernel() {
  const kernel = freshKernel();
  if (activeKernel.value === kernel) return;
  activeKernel.value = kernel;
  if (isRemoteTuiKernel(kernel)) {
    ccStore.clearActive();
    remoteSession.start();
  }
}

async function openDirectory(directory: string, silent: boolean, signal: AbortSignal, fresh: boolean): Promise<NavigationResult> {
  try {
    const opened = await workspaceStore.addProject(directory, undefined, signal);
    if (signal.aborted) return "cancelled";
    if (opened.project.directory !== currentDirectory.value && agentView.value?.isBusy()) {
      agentView.value.stopAll?.();
    }
    // 先换内核再换工程：外部内核的草稿由工程变化时统一准备。
    if (fresh && opened.project.directory !== currentDirectory.value) enterFreshKernel();
    currentDirectory.value = opened.project.directory;
    return "done";
  } catch (error) {
    if (signal.aborted) return "cancelled";
    if (!silent) throw error;
    if (currentDirectory.value && agentView.value?.isBusy()) agentView.value.stopAll?.();
    currentDirectory.value = "";
    return "failed";
  }
}

async function runProjectAction(action: ProjectAction, signal: AbortSignal): Promise<NavigationResult> {
  if (action.kind !== "open" || !action.silent) startupKernelPending = false;
  if (action.kind === "remove") return removeProject(action.directory, signal);
  // 使用宿主目录原值，避免把 Unix 文件名中的反斜杠当成路径分隔符。
  const switching = action.directory !== currentDirectory.value;
  if (switching || action.kind === "open") {
    const silent = action.kind === "open" && action.silent;
    if (switching && !silent && !(await confirmProjectSwitch())) return "cancelled";
    if (signal.aborted) return "cancelled";
    if (action.kind === "select") {
      const acp = parseAcpTarget(action.file);
      if (acp) void acp.store.prefetchSession(action.directory, acp.sessionId);
    }
    const result = await openDirectory(action.directory, silent, signal, action.kind === "open");
    if (action.kind === "open" || result !== "done") return result;
  }
  if (signal.aborted) return "cancelled";
  const kernel = action.kind === "newChat" ? freshKernel() : activeKernel.value;
  const external = action.kind === "select"
    ? isAcpFileKey(action.file) || parseTuiFileKey(action.file)
    : isAcpKernel(kernel) || isRemoteTuiKernel(kernel);
  if (!external && (switching || action.kind === "select")) {
    const directory = currentDirectory.value;
    await waitForHistory(signal, agentState);
    if (signal.aborted || currentDirectory.value !== directory) return "cancelled";
    // 列表失败时左栏仍可能有可用条目。明确选中的文件可以单独读取并完成初始化。
    if (action.kind !== "select" && !agentState.initialized) return "failed";
  }
  return action.kind === "select" ? selectSession(action.file, signal) : createChat(kernel, signal);
}

// 更新先征求同意，其他窗口确认期间的输入变化会撤销本轮同意。日常离开不复用更新的确认。
const updateApproval = ref<string>();
// 合成字符串再比较，会话列表刷新等无关变化不撤销同意。
const acpUnfinished = computed(() => allAcpStores.map(store => Object.values(store.unfinished.value).join()).join("|"));
watch(
  () => updateApproval.value && [
    rightInspectorRef.value?.dirtyRevision(), ccViewRef.value?.draftRevision,
    ccStore.unsent, ccStore.drafts, ccStore.sendingKeys, agentView.value?.isBusy(),
    acpUnfinished.value, acpViewRef.value?.draftRevision,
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
    if (!(await confirmLeave(Boolean(update))) || signal?.aborted) {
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
// 外部内核由后端运行：更新重启会中断它们，只离开页面时在后台继续。
async function confirmLeave(updating: boolean): Promise<boolean> {
  if (pendingLeaveConfirm) return pendingLeaveConfirm;
  const dirty = Boolean(rightInspectorRef.value?.isDirty());
  const busy = Boolean(agentView.value?.isBusy());
  const drafts = ccStore.unsent.size || ccStore.drafts.size || ccStore.sendingKeys.size || ccViewRef.value?.hasDraft();
  const kernelsWith = (match: (store: AcpSessionStore) => unknown) =>
    allAcpStores.filter(match).map(store => acpVendorLabels[store.vendor]).join("、");
  const acpRunning = kernelsWith(store => store.unfinished.value.running || store.unfinished.value.background);
  const acpQueued = kernelsWith(store => store.unfinished.value.queued);
  const acpDrafts = kernelsWith(store => store.unfinished.value.drafts || (store === activeAcpStore.value && acpViewRef.value?.hasDraft?.()));
  if (!dirty && !busy && !drafts && !acpRunning && !acpQueued && !acpDrafts) return true;
  const message = [
    dirty && "右侧文件编辑器中未保存的修改将丢失。",
    drafts && "远程终端中未发送、待取回或正在发送的草稿不会保留。",
    acpDrafts && `${acpDrafts} 输入框中未发送的草稿不会保留。`,
    acpQueued && `${acpQueued} 排队中的消息不会发出。`,
    busy && "正在进行的对话或会话目标将暂停。",
    acpRunning && `${acpRunning} 仍有回合或后台任务在运行，${updating ? "将被中断" : "离开后会在后台继续"}。`,
    "确定离开 Harness 吗？",
  ].filter(Boolean).join("");
  pendingLeaveConfirm = confirmDialog
    .confirm(message, "离开页面", {
      type: "warning",
      confirmButtonText: dirty || drafts || acpDrafts || acpQueued
        ? "放弃未保存内容并离开"
        : busy ? "暂停并离开" : updating ? "中断并离开" : "离开",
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
    void activateDirectory(value);
  }
}

function onSelectProjectFromDrawer(value: string) {
  leftDrawerOpen.value = false;
  selectProjectDirectory(value);
}

function removeProjectRecord(directory: string) {
  workspaceStore.removeProject?.(directory);
  forgetSessions(directory);
  // 输入框切走时才存下草稿，等它存完再清。
  void nextTick(() => forgetNewAcpDrafts(directory));
  clearActiveRecent(directory);
  if (pinnedProjects.value.includes(directory)) {
    pinnedProjects.value = pinnedProjects.value.filter(item => item !== directory);
    saveStringArray(pinnedProjectsStorageKey, pinnedProjects.value);
  }
}

function onRemoveProject(directory: string) {
  if (workspaceStore.removeProject) void navigate({ kind: "remove", directory });
}

// 仅移除工程列表记录。切到后继目录仍在本次移除操作内，不再次申请切换。
async function removeProject(directory: string, signal: AbortSignal): Promise<NavigationResult> {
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
  if (!confirmed || signal.aborted) return "cancelled";

  if (directory !== currentDirectory.value) {
    removeProjectRecord(directory);
    return "done";
  }

  const nextProject = displayProjects.value.find(item => item.directory !== directory);
  if (nextProject) {
    if (activeAcpStore.value) activeAcpStore.value.clearActiveDraft();
    else if (isRemoteTuiKernel(activeKernel.value)) ccStore.clearActive();
    await openDirectory(nextProject.directory, true, signal, true);
    if (signal.aborted) return "cancelled";
    if (currentDirectory.value === directory) {
      if (agentView.value?.isBusy()) agentView.value.stopAll?.();
      currentDirectory.value = "";
    }
    removeProjectRecord(directory);
    return "done";
  }

  if (agentView.value?.isBusy()) agentView.value.stopAll?.();
  for (const store of allAcpStores) store.clearActiveDraft();
  ccStore.clearActive();
  currentDirectory.value = "";
  leftDrawerOpen.value = false;
  removeProjectRecord(directory);
  return "done";
}

async function pickProjectDirectory() {
  const chosen = await directoryPickerRef.value?.chooseDirectory();
  if (chosen) await activateDirectory(chosen);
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
function applyPulseTarget(target: HarnessPulseTarget) {
  if (target.source === "remote" || target.terminalId || target.hostId) {
    focusRemoteTarget(target);
    return;
  }
  const directory = target.directory || currentDirectory.value;
  const pulseStore = target.source === "acp" || target.requestId ? acpStores[target.vendor ?? "agy"] : null;
  if (target.sessionId && directory) {
    void selectProjectSession(directory, pulseStore ? pulseStore.fileKey(target.sessionId) : target.sessionId);
  } else if (directory && directory !== currentDirectory.value) {
    void activateDirectory(directory);
  } else if (!switchingDirectory.value) {
    activeKernel.value = pulseStore?.kernel ?? "codacli";
  }
  if (inspectorMaximized.value && !maximizedChatOpen.value) maximizedChatOpen.value = true;
}

// 留在后台时不提前切换工程：等真正切到 Harness（导航可能被别的页面取消）再处理。
watch(
  () => (appMode.value !== "harness" ? undefined : pendingDirectory?.value),
  dir => {
    if (!dir) return;
    if (pendingDirectory) pendingDirectory.value = undefined;
    void activateDirectory(dir);
  },
);

watch(
  () => {
    const action = pendingProjectAction.value;
    if (appMode.value !== "harness" || !mountedReady.value || (action?.kind === "open" && action.silent)) return;
    return pendingPulseTarget?.value;
  },
  target => {
    if (!target) return;
    if (pendingPulseTarget) pendingPulseTarget.value = undefined;
    applyPulseTarget(target);
  },
  { immediate: true },
);

let applyingNewsDraftKey = "";
let openingNewsDraft: HarnessNewsDraft | undefined;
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
    if (!ready || !draft || switching) return;
    const draftKey = draft.requestId ?? draft.prompt;
    if (draft.directory && dir !== draft.directory) {
      // 释放导航时 watcher 可能先于 await 续体运行。失败或取消也只处理一次。
      if (openingNewsDraft === draft) return;
      openingNewsDraft = draft;
      const result = await activateDirectory(draft.directory);
      if (openingNewsDraft === draft) openingNewsDraft = undefined;
      if (pendingNewsDraft?.value === draft) {
        if (result === "done" && draft.directory !== currentDirectory.value) {
          pendingNewsDraft.value = { ...draft, directory: currentDirectory.value };
        } else if (result !== "done" && result !== "busy") {
          pendingNewsDraft.value = undefined;
        }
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
    const stillCurrent = () => pendingNewsDraft?.value === draft && !switchingDirectory.value && activeKernel.value === kernel && currentDirectory.value === dir;
    if (isAcpKernel(kernel)) {
      if (!acpAvail || acpAuth === "authRequired" || acpLoading || !acpView?.fillPrompt) return;
      if (applyingNewsDraftKey === draftKey) return;
      applyingNewsDraftKey = draftKey;
      try {
        await nextTick();
        if (!stillCurrent()) return;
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
        if (!stillCurrent()) return;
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
      if (!stillCurrent()) return;
      let applied = Boolean(await agentView.value?.fillPrompt?.(draft.prompt, { append: true }));
      if (!applied && !openedNew && retriedNewsDraftConvKey !== draftKey && stillCurrent()) {
        openedNew = true;
        retriedNewsDraftConvKey = draftKey;
        await codacliView.newConversation?.();
        await nextTick();
        if (!stillCurrent()) return;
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

watch(() => [agentState.sessionFile, agentState.parentFile], () => {
  editingTitle.value = false;
  subAgentsVisible.value = false;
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
  window.addEventListener("keydown", onWindowKeydown);
  if (pageRef.value) disposeScrollReveal = installScrollReveal(pageRef.value);
  if (!isGuidePreview.value) {
    // dsh / codex 只做轻量探测（`connect=0`，不拉起进程），探测到才在顶栏显示对应的内核段。
    const probes = allAcpStores.map(store => store.refreshStatus(false));
    if (startupKernelPending) void Promise.allSettled([...probes, remoteSession.refresh()]).then(applyStartupKernel);
  }
  const initialPulse = pendingPulseTarget?.value;
  const initialPulseHasOtherLocalDir = Boolean(
    initialPulse
    && initialPulse.source !== "remote"
    && !initialPulse.terminalId
    && !initialPulse.hostId
    && initialPulse.directory
    && initialPulse.directory !== currentDirectory.value,
  );
  const initialDraftHasOtherDir = Boolean(
    pendingNewsDraft?.value?.directory
    && pendingNewsDraft.value.directory !== currentDirectory.value,
  );
  if (currentDirectory.value && !initialPulseHasOtherLocalDir && !initialDraftHasOtherDir) {
    void activateDirectory(currentDirectory.value, true);
  }
  mountedReady.value = true;
});

onBeforeUnmount(() => {
  gitSummaryAbort?.abort();
  gitSummarySeq++;
  if (pendingNewsDraft?.value) {
    pendingNewsDraft.value = undefined;
  }
  agentView.value?.stopAll?.();
  // 只清本页登记的钩子，不清之后挂载的页面登记的。
  if (syncStore.hooks.openWorkspace === openWorkspaceHook) syncStore.hooks.openWorkspace = undefined;
  if (syncStore.hooks.openSession === openSessionHook) syncStore.hooks.openSession = undefined;
  if (syncStore.hooks.send === sendHook) syncStore.hooks.send = undefined;
  startupKernelPending = false;
  unregisterLinkHooks();
  disposeRemotePanel();
  for (const store of allAcpStores) store.stop();
  disposeScrollReveal?.();
  disposeScrollReveal = undefined;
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

    // 抽屉打开时遮罩铺满整页，拖动带提到遮罩之上，顶边仍可拖动窗口。
    &.aboveDrawer { z-index: calc(var(--uiZModeOverlay) + 1); }
  }

  .harnessMarkFallback {
    display: inline-block;
    flex-shrink: 0;
    width: var(--markSize);
    height: var(--markSize);

    .markInk,
    .markSlash {
      fill: none;
      stroke: var(--uiTextPrimary);
      stroke-width: 2;
      stroke-linecap: round;
      stroke-linejoin: round;
    }
    .markSlash {
      stroke: var(--uiBrand);
      stroke-width: 1.9;
    }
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
    // 右上角固定按钮组（放大 + 收放）的总宽，贴右的顶栏按它预留；窄屏只有收放一个。
    --workspaceRightTogglesWidth: calc(28px + var(--uiSpace2) + 28px);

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
      --workspaceRightTogglesWidth: 28px;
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

      &.maximize {
        right: calc(var(--workspacePadRight) + var(--workspaceToggleInset) + 28px + var(--uiSpace2));
      }

      &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }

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
          padding-right: calc(var(--workspaceToggleInset) + var(--workspaceRightTogglesWidth) + var(--uiSpace6));
        }

        .barLeft,
        .barRight {
          display: flex;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;
        }

        // 顶栏变窄时两侧都让：右侧的分支名先截断，左侧至少留 140px，再窄随顶栏减到 0，放不下的裁掉，不会压到右侧的按钮下面。
        // 撑满栏高，聚焦时的底板不被上下裁掉。
        .barLeft {
          flex: 1;
          align-self: stretch;
          min-width: clamp(0px, 100cqi - 402px, 140px);
          overflow: hidden;
        }

        // 越窄越先保会话标题：工程名让给标题；不足 480px 时各胶囊只留图标或数字，内核切换条只留当前内核；再窄收起镜像标签（状态点在「远程」按钮上也有）；
        // 分屏里最窄时收起额度。
        @container (max-width: 620px) {
          .barLeft.titled .stageProjectPill { display: none; }
        }

        @container (max-width: 480px) {
          .barRight { gap: var(--uiSpace4); }
        }

        @container (max-width: 400px) {
          .barLeft.titled .mirrorTag { display: none; }
        }

        @container (max-width: 290px) {
          .accountQuotaWrap { display: none; }
        }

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
            height: 22px;
            padding: 0 var(--uiSpace6);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            cursor: pointer;

            &:focus-visible {
              outline: none;
              background: var(--uiFocusPlate);
            }

            .kernelLogo {
              opacity: 0.72;
              transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
            }

            &.active .kernelLogo,
            &:hover .kernelLogo,
            &:focus-visible .kernelLogo {
              opacity: 1;
            }
          }

          &:not(.ready) .kernelSwitchBtn.active {
            background: var(--uiSegIndicator);
            box-shadow: none;
          }

          @container (max-width: 480px) { display: none; }
        }

        .kernelFold {
          display: none;
          flex-shrink: 0;

          .kernelFoldCaret { color: var(--uiTextTertiary); }

          @container (max-width: 480px) { display: flex; }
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
      // 遮罩铺满整页；抽屉与工作区同一套外边距起排，避开窗口按钮与一级入口导航轨。
      position: absolute;
      inset: 0;
      z-index: var(--uiZModeOverlay);
      display: flex;
      box-sizing: border-box;
      padding:
        var(--workspacePadTop)
        var(--workspacePadRight)
        var(--workspacePadBottom)
        var(--workspacePadLeft);
      background: var(--uiScrim);

      &.right { justify-content: flex-end; }

      // 只在放大 / 还原时过渡宽度；进出场期间不写，免得盖掉滑入滑出的 transform 过渡。
      &:not([class*="-active"]) .drawerSheet.right {
        transition: width var(--uiDurationFold) var(--uiEaseOutExpo);
      }

      .drawerSheet {
        height: 100%;
        border-radius: var(--uiRadiusMd);
        // 抽屉压在对话之上，用实色底：macGlass 下 --uiBgSurface 半透明，会透出后面的输入框与顶栏。
        background: var(--uiBgElevated);
        box-shadow: var(--uiShadowModal);
        overflow: hidden;

        &.left { width: min(280px, 100%); }

        &.right {
          width: min(480px, calc(100% - var(--uiSpace32)));

          &.maximized { width: 100%; }
        }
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

    @container (max-width: 480px) {
      .reconnectLabel { display: none; }
    }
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

// 内核标志与角上的提示点：切换条、窄屏按钮与菜单共用；菜单挂在 body 下，所以写在页面样式外面。
.kernelMark {
  position: relative;
  display: inline-flex;
  flex-shrink: 0;

  .kernelLogo {
    width: 16px;
    height: 16px;
    object-fit: contain;

    &.monochrome {
      .dark & { filter: invert(1); }
    }
  }

  .kernelWarnDot {
    position: absolute;
    top: -1px;
    right: -4px;
    width: 6px;
    height: 6px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningIcon);
  }
}

.subAgentPopList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  max-height: 360px;
  margin: 0;
  padding: 0;
  list-style: none;
  overflow-y: auto;

  .subAgentPopItem {
    display: grid;
    grid-template-columns: 24px minmax(0, 1fr) auto;
    align-items: center;
    column-gap: var(--uiSpace10);
    width: 100%;
    min-height: 44px;
    padding: var(--uiSpace6) var(--uiSpace10) var(--uiSpace6) var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: transparent;
    color: var(--uiTextPrimary);
    text-align: left;
    cursor: pointer;

    &:hover, &:focus-visible { outline: none; background: var(--uiFillSubtle); }
    &.selected { background: var(--uiFillDefault); }

    .subPopMark {
      display: grid;
      grid-row: 1 / span 2;
      place-items: center;
      width: 24px;
      height: 24px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);

      .subPopPulse {
        width: 7px;
        height: 7px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
        animation: subPopPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
      }
    }

    &[data-status="running"] .subPopMark { background: var(--uiBrandContainer); }

    &[data-status="error"] .subPopMark {
      background: var(--uiDangerTint);
      color: var(--uiDangerIcon);
    }

    .subPopName {
      min-width: 0;
      overflow: hidden;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);
      text-overflow: ellipsis;
      white-space: nowrap;

      // 没有第二行时名称与图标居中对齐。
      &:nth-last-child(1), &:nth-last-child(2):has(+ .subPopFork) { grid-row: 1 / span 2; }
    }

    .subPopFork {
      color: var(--uiTextTertiary);

      &:last-child { grid-row: 1 / span 2; }
    }

    .subPopSummary {
      grid-row: 2;
      grid-column: 2 / -1;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }
}

@keyframes subPopPulse {
  0%, 100% { transform: scale(1); opacity: 0.92; }
  50% { transform: scale(1.16); opacity: 1; }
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
    .drawerBackdrop:not([class*="-active"]) .drawerSheet.right,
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

  .subAgentPopList .subPopPulse { animation: none; }
}
</style>

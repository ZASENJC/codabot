<template>
  <main class="modulePage" :class="{ embedded: !!embeddedName }">
    <div v-if="hasInsetTitlebar" class="windowDragRegion electrobun-webkit-app-region-drag" aria-hidden="true" />
    <div v-if="isDshModule" class="dshPage" :class="{ sidebarCollapsed }">
      <div
        v-if="!sidebarCollapsed"
        class="sidebarBackdrop"
        aria-hidden="true"
        @click="sidebarCollapsed = true" />
      <aside id="dshSidebar" class="dshSidebar" aria-label="项目文件夹与对话">
        <div class="sidebarTop">
          <button
            class="exitHomeButton"
            type="button"
            :aria-label="exitLabel"
            :title="exitLabel"
            @click="safeGoHome">
            <icon-arrow-left :size="16" aria-hidden="true" />
            <span class="exitText">{{ embeddedName ? "返回工作台" : "退出 Coda Bot Work" }}</span>
          </button>
          <div class="sidebarTopActions">
            <button
              class="iconActionButton"
              type="button"
              aria-label="更换本地 harness"
              title="更换本地 harness"
              aria-haspopup="dialog"
              @click="harnessPickerVisible = true">
              <icon-switch-horizontal :size="16" aria-hidden="true" />
            </button>
            <button
              class="iconActionButton"
              type="button"
              :aria-label="sidebarCollapsed ? '展开侧栏' : '收起侧栏'"
              :title="sidebarCollapsed ? '展开侧栏' : '收起侧栏'"
              :aria-expanded="!sidebarCollapsed"
              aria-controls="dshSidebar"
              @click="sidebarCollapsed = !sidebarCollapsed">
              <icon-layout-sidebar-left-expand v-if="sidebarCollapsed" :size="16" aria-hidden="true" />
              <icon-layout-sidebar-left-collapse v-else :size="16" aria-hidden="true" />
            </button>
          </div>
        </div>

        <div class="sidebarPrimaryActions">
          <button
            class="newChatButton"
            type="button"
            :disabled="!envInfo.installed || startingEngine"
            aria-label="新建对话"
            title="新建对话"
            @click="createNewSession()">
            <span class="newChatMain">
              <icon-message-plus :size="16" aria-hidden="true" />
              <span class="newChatLabel">新建对话</span>
            </span>
            <span class="newChatShortcut">⌘N</span>
          </button>
        </div>

        <div class="sidebarSectionHeader">
          <span class="sectionTitle">项目文件夹</span>
          <div class="sectionTools">
            <button
              class="iconActionButton smallIcon"
              :class="{ activeControl: searchExpanded || Boolean(searchQuery) }"
              type="button"
              aria-label="搜索项目或对话"
              title="搜索项目或对话"
              @click="toggleSearch">
              <icon-search :size="14" aria-hidden="true" />
            </button>
            <button
              class="iconActionButton smallIcon"
              type="button"
              :disabled="!envInfo.installed || startingEngine"
              aria-label="添加项目文件夹"
              title="添加项目文件夹"
              @click="addWorkspaceFolder">
              <icon-folder-plus :size="15" aria-hidden="true" />
            </button>
          </div>
        </div>

        <div v-if="searchExpanded || searchQuery" class="sidebarSearchBox">
          <textInput
            v-model="searchQuery"
            size="small"
            clearable
            placeholder="搜索项目文件夹或对话…"
            aria-label="搜索项目文件夹或对话" />
        </div>

        <div class="sidebarScroll">
          <div v-if="startingEngine && !dshState.workspaces.length" class="sidebarLoadingState" role="status">
            <icon-loader-2 class="spinIcon" :size="16" aria-hidden="true" />
            <span>正在连接本地 DSH…</span>
          </div>

          <div v-else-if="filteredWorkspaces.length || ungroupedSessions.length" class="workspaceTree" role="list" aria-label="项目文件夹列表">
            <div
              v-for="ws in filteredWorkspaces"
              :key="ws.workspaceId"
              class="workspaceGroup"
              role="listitem">
              <div
                class="workspaceRow"
                :class="{ selectedWorkspace: currentWorkspaceId === ws.workspaceId }"
                :title="ws.path"
                role="button"
                tabindex="0"
                :aria-expanded="!collapsedWorkspaces.has(ws.workspaceId)"
                @click="selectAndToggleWorkspace(ws)"
                @keydown.enter.prevent="selectAndToggleWorkspace(ws)"
                @keydown.space.prevent="selectAndToggleWorkspace(ws)">
                <span class="workspaceChevron" aria-hidden="true">
                  <icon-chevron-right
                    :size="14"
                    class="chevronIcon"
                    :class="{ expanded: !collapsedWorkspaces.has(ws.workspaceId) }" />
                </span>
                <icon-folder :size="16" class="workspaceFolderIcon" aria-hidden="true" />
                <span class="workspaceTitle">{{ ws.title }}</span>
                <div class="rowHoverActions" @click.stop>
                  <button
                    class="miniIconButton"
                    type="button"
                    :aria-label="`在 ${ws.title} 新建对话`"
                    title="在此项目新建对话"
                    @click="createNewSession(ws.workspaceId)">
                    <icon-plus :size="14" aria-hidden="true" />
                  </button>
                  <button
                    class="miniIconButton"
                    type="button"
                    :aria-label="`重命名项目 ${ws.title}`"
                    title="重命名项目"
                    @click="promptRenameWorkspace(ws)">
                    <icon-edit :size="14" aria-hidden="true" />
                  </button>
                  <button
                    class="miniIconButton dangerMini"
                    type="button"
                    :aria-label="`移除项目 ${ws.title}`"
                    title="从列表移除项目（不删除本地文件）"
                    @click="removeWorkspace(ws)">
                    <icon-trash :size="14" aria-hidden="true" />
                  </button>
                </div>
              </div>

              <div v-if="!collapsedWorkspaces.has(ws.workspaceId)" class="workspaceSessions">
                <div
                  v-for="sess in ws.sessions"
                  :key="sess.sessionId"
                  class="sessionRow"
                  :class="{ activeSession: activeSessionId === sess.sessionId }"
                  role="button"
                  tabindex="0"
                  :title="sess.title || '新对话'"
                  @click="selectSession(sess.sessionId, ws.workspaceId)"
                  @keydown.enter.prevent="selectSession(sess.sessionId, ws.workspaceId)"
                  @keydown.space.prevent="selectSession(sess.sessionId, ws.workspaceId)">
                  <span class="sessionLeading" aria-hidden="true">
                    <span v-if="sess.running" class="runningDot" />
                    <icon-pin v-else-if="pinnedSet.has(sess.sessionId)" :size="13" class="pinIcon" />
                    <icon-message-circle v-else :size="14" class="chatIcon" />
                  </span>
                  <span class="sessionTitleText">{{ sess.title || "新对话" }}</span>
                  <span class="sessionTimeText">{{ formatRelativeTime(sess.updatedAt) }}</span>
                  <div class="rowHoverActions" @click.stop>
                    <button
                      class="miniIconButton"
                      type="button"
                      :aria-label="pinnedSet.has(sess.sessionId) ? '取消置顶' : '置顶对话'"
                      :title="pinnedSet.has(sess.sessionId) ? '取消置顶' : '置顶对话'"
                      @click="togglePinSession(sess.sessionId)">
                      <icon-pin :size="13" aria-hidden="true" />
                    </button>
                    <button
                      class="miniIconButton"
                      type="button"
                      aria-label="重命名对话"
                      title="重命名对话"
                      @click="promptRenameSession(sess)">
                      <icon-edit :size="13" aria-hidden="true" />
                    </button>
                    <button
                      class="miniIconButton"
                      type="button"
                      aria-label="归档对话"
                      title="归档对话"
                      @click="archiveSessionItem(sess.sessionId)">
                      <icon-archive :size="13" aria-hidden="true" />
                    </button>
                  </div>
                </div>

                <button
                  v-if="!ws.sessions.length"
                  class="emptySessionAdd"
                  type="button"
                  @click="createNewSession(ws.workspaceId)">
                  <icon-plus :size="13" aria-hidden="true" />
                  <span>新建项目对话</span>
                </button>
              </div>
            </div>

            <div v-if="ungroupedSessions.length" class="workspaceGroup ungroupedGroup">
              <div class="ungroupedLabel">未分组对话</div>
              <div class="workspaceSessions">
                <div
                  v-for="sess in ungroupedSessions"
                  :key="sess.sessionId"
                  class="sessionRow"
                  :class="{ activeSession: activeSessionId === sess.sessionId }"
                  role="button"
                  tabindex="0"
                  :title="sess.title || '新对话'"
                  @click="selectSession(sess.sessionId)"
                  @keydown.enter.prevent="selectSession(sess.sessionId)">
                  <span class="sessionLeading" aria-hidden="true">
                    <span v-if="sess.running" class="runningDot" />
                    <icon-message-circle v-else :size="14" class="chatIcon" />
                  </span>
                  <span class="sessionTitleText">{{ sess.title || "新对话" }}</span>
                  <span class="sessionTimeText">{{ formatRelativeTime(sess.updatedAt) }}</span>
                  <div class="rowHoverActions" @click.stop>
                    <button
                      class="miniIconButton"
                      type="button"
                      aria-label="重命名对话"
                      title="重命名对话"
                      @click="promptRenameSession(sess)">
                      <icon-edit :size="13" aria-hidden="true" />
                    </button>
                    <button
                      class="miniIconButton"
                      type="button"
                      aria-label="归档对话"
                      title="归档对话"
                      @click="archiveSessionItem(sess.sessionId)">
                      <icon-archive :size="13" aria-hidden="true" />
                    </button>
                  </div>
                </div>
              </div>
            </div>
          </div>

          <div v-else class="sidebarEmptyBox">
            <icon-folder :size="24" class="emptyFolderIcon" aria-hidden="true" />
            <p class="emptyText">尚未添加项目文件夹</p>
            <div class="emptyActions">
              <actionButton variant="secondary" compactTouch @click="addWorkspaceFolder">选择本地文件夹</actionButton>
              <actionButton
                v-if="workspaceStore.projectList.length"
                compactTouch
                @click="importCodaProjects">
                导入现有项目
              </actionButton>
            </div>
          </div>
        </div>

        <div class="sidebarFooter">
          <button
            class="envFooterButton"
            type="button"
            aria-label="本地 DSH 环境设置"
            title="查看或配置本地 DSH 环境"
            @click="openEnvSettingsDialog">
            <span class="statusDot" :class="{ online: dshState.running, warning: !envInfo.installed }" />
            <span class="envFooterMeta">
              <span class="envFooterTitle">DSH {{ envInfo.version ? `v${envInfo.version}` : "未就绪" }}</span>
              <span class="envFooterSub">{{ dshState.running ? "本机环境运行中" : envInfo.installed ? "点击查看环境" : "点击配置环境" }}</span>
            </span>
            <icon-settings :size="16" class="envSettingsIcon" aria-hidden="true" />
          </button>
        </div>
      </aside>

      <section class="dshMain" aria-label="对话工作区">
        <header class="conversationHeader">
          <div class="headerLeft">
            <template v-if="sidebarCollapsed">
              <button
                class="exitHomeButton compactExit"
                type="button"
                :aria-label="exitLabel"
                :title="exitLabel"
                @click="safeGoHome">
                <icon-arrow-left :size="16" aria-hidden="true" />
                <span>{{ embeddedName ? "返回工作台" : "退出 Coda Bot Work" }}</span>
              </button>
              <button
                class="iconActionButton"
                type="button"
                aria-label="展开侧栏"
                title="展开侧栏"
                @click="sidebarCollapsed = false">
                <icon-layout-sidebar-left-expand :size="16" aria-hidden="true" />
              </button>
              <button
                class="iconActionButton"
                type="button"
                aria-label="新建对话"
                title="新建对话"
                @click="createNewSession()">
                <icon-message-plus :size="16" aria-hidden="true" />
              </button>
            </template>

            <div class="headerSessionMeta">
              <button
                v-if="activeSessionId"
                class="headerSessionTitle"
                type="button"
                title="点击重命名对话"
                @click="promptRenameActiveSession">
                <span class="titleText">{{ currentSessionTitle }}</span>
                <icon-edit :size="13" class="titleEditHint" aria-hidden="true" />
              </button>
              <span v-else class="headerSessionTitle staticTitle">
                <span class="titleText">新对话</span>
              </span>

              <dropdownMenu
                v-if="dshState.workspaces.length"
                trigger="click"
                @command="handleWorkspaceSwitch">
                <button class="workspacePill" type="button" :title="currentWorkspacePath || '选择项目文件夹'">
                  <icon-folder :size="13" aria-hidden="true" />
                  <span class="workspacePillText">{{ currentWorkspaceLabel }}</span>
                  <icon-chevron-down :size="12" aria-hidden="true" />
                </button>
                <template #dropdown>
                  <dropdownItem
                    v-for="ws in dshState.workspaces"
                    :key="ws.workspaceId"
                    :command="ws.workspaceId"
                    :selected="currentWorkspaceId === ws.workspaceId">
                    <icon-folder :size="15" aria-hidden="true" />
                    <span>{{ ws.title }}</span>
                  </dropdownItem>
                  <dropdownItem divided command="__add__">
                    <icon-folder-plus :size="15" aria-hidden="true" />
                    <span>添加项目文件夹…</span>
                  </dropdownItem>
                </template>
              </dropdownMenu>
              <button v-else class="workspacePill" type="button" @click="addWorkspaceFolder">
                <icon-folder-plus :size="13" aria-hidden="true" />
                <span>添加项目文件夹</span>
              </button>
            </div>
          </div>

          <div v-if="dshState.identityLost" class="headerRight">
            <span class="statusBanner warningBanner" role="status">
              <icon-alert-circle :size="14" aria-hidden="true" />
              <span>账号状态已变更</span>
              <button class="inlineActionBtn" type="button" @click="refreshAccountModels">重新同步</button>
            </span>
          </div>
        </header>

        <div ref="chatViewportRef" class="conversationViewport" @scroll="handleViewportScroll">
          <div v-if="!activeMessages.length" class="heroStage">
            <div class="heroCard">
              <h1 class="heroTitle">在项目文件夹中开始对话</h1>

              <div class="heroWorkspaceBar">
                <span class="heroWorkspaceLabel">当前项目文件夹</span>
                <div class="heroWorkspaceControls">
                  <selectBox
                    v-if="dshState.workspaces.length"
                    :modelValue="currentWorkspaceId"
                    placeholder="选择项目文件夹"
                    size="default"
                    class="heroWorkspaceSelect"
                    aria-label="选择项目文件夹"
                    @change="selectWorkspaceById(String($event))">
                    <selectOption
                      v-for="ws in dshState.workspaces"
                      :key="ws.workspaceId"
                      :label="`${ws.title} (${ws.path})`"
                      :value="ws.workspaceId" />
                  </selectBox>
                  <actionButton class="addFolderBtn" variant="secondary" size="medium" compactTouch @click="addWorkspaceFolder">
                    <icon-folder-plus :size="16" aria-hidden="true" />
                    <span>添加文件夹</span>
                  </actionButton>
                </div>
              </div>

              <div class="heroQuickPrompts" role="list" aria-label="快捷指令">
                <button
                  v-for="item in quickPrompts"
                  :key="item.title"
                  class="quickPromptChip"
                  type="button"
                  role="listitem"
                  @click="useQuickPrompt(item.prompt)">
                  <icon-sparkles :size="15" class="chipIcon" aria-hidden="true" />
                  <span class="chipContent">
                    <span class="chipTitle">{{ item.title }}</span>
                    <span class="chipDesc">{{ item.desc }}</span>
                  </span>
                </button>
              </div>
            </div>
          </div>

          <div v-else class="transcriptContainer" role="log" aria-label="对话消息记录">
            <article
              v-for="message in activeMessages"
              :key="message.id"
              class="turnArticle"
              :class="{ userTurn: message.role === 'user', assistantTurn: message.role === 'assistant' }">
              <div v-if="message.role === 'user'" class="userBubble">
                <div class="userText">{{ message.content }}</div>
              </div>

              <div v-else class="assistantBody">
                <template v-if="message.steps && message.steps.length">
                  <template v-for="step in message.steps" :key="step.id">
                    <details
                      v-if="step.type === 'thinking'"
                      class="processStep thinkingStep"
                      :open="Boolean(step.streaming)">
                      <summary class="processSummary">
                        <icon-chevron-right :size="14" class="stepChevron" aria-hidden="true" />
                        <icon-sparkles :size="14" class="stepIcon" aria-hidden="true" />
                        <span class="stepLabel">{{ step.streaming ? "正在思考…" : "思考过程" }}</span>
                      </summary>
                      <div class="processContent thinkingText">
                        <messageMarkdown :content="step.content" :streaming="Boolean(step.streaming)" :directory="currentWorkspacePath" />
                      </div>
                    </details>

                    <details
                      v-else-if="step.type === 'tool'"
                      class="processStep toolStep"
                      :class="{ toolError: step.status === 'error' }">
                      <summary class="processSummary">
                        <icon-chevron-right :size="14" class="stepChevron" aria-hidden="true" />
                        <icon-loader-2 v-if="step.status === 'running'" :size="14" class="stepIcon spinIcon" aria-hidden="true" />
                        <icon-alert-circle v-else-if="step.status === 'error'" :size="14" class="stepIcon errorIcon" aria-hidden="true" />
                        <icon-check v-else :size="14" class="stepIcon successIcon" aria-hidden="true" />
                        <span class="stepToolName">{{ step.name }}</span>
                        <span v-if="step.args" class="stepArgsPreview">{{ summarizeToolArgs(step.args) }}</span>
                        <span class="stepStatusTag" :class="step.status">
                          {{ step.status === "running" ? "执行中" : step.status === "error" ? "失败" : "完成" }}
                        </span>
                      </summary>
                      <div class="processContent toolDetails">
                        <div v-if="step.args" class="toolCodeBlock">
                          <div class="toolCodeHeader">调用参数</div>
                          <pre class="toolCodePre"><code>{{ formatJsonSafe(step.args) }}</code></pre>
                        </div>
                        <div v-if="step.result" class="toolCodeBlock">
                          <div class="toolCodeHeader">返回结果</div>
                          <pre class="toolCodePre"><code>{{ step.result }}</code></pre>
                        </div>
                      </div>
                    </details>

                    <div v-else-if="step.type === 'text' && step.content" class="assistantMarkdownWrap">
                      <messageMarkdown
                        :content="step.content"
                        :streaming="Boolean(step.streaming)"
                        :directory="currentWorkspacePath" />
                    </div>
                  </template>
                </template>

                <div v-else-if="message.content" class="assistantMarkdownWrap">
                  <messageMarkdown
                    :content="message.content"
                    :streaming="Boolean(message.streaming)"
                    :directory="currentWorkspacePath" />
                </div>

                <div v-if="message.streaming && (!message.steps || !message.steps.length) && !message.content" class="streamingIndicator" role="status">
                  <icon-loader-2 :size="15" class="spinIcon" aria-hidden="true" />
                  <span>正在思考与生成回复…</span>
                </div>

                <div v-if="message.error" class="turnErrorAlert" role="alert">
                  <icon-alert-circle :size="16" class="alertIcon" aria-hidden="true" />
                  <span>{{ message.error }}</span>
                </div>

                <footer v-if="!message.streaming && (message.content || message.model || message.usage)" class="turnFooter">
                  <div class="turnMetaInfo">
                    <span v-if="message.model" class="metaItem">{{ message.model }}</span>
                    <span v-if="message.usage" class="metaItem tabularNums">
                      输入 {{ message.usage.inputTokens }} · 输出 {{ message.usage.outputTokens }} tokens
                    </span>
                    <span v-if="message.interrupted" class="metaItem interruptedTag">已中断</span>
                  </div>
                  <div class="turnActions">
                    <button
                      v-if="message.content"
                      class="miniIconButton"
                      type="button"
                      aria-label="复制回复内容"
                      title="复制回复内容"
                      @click="copyText(message.content)">
                      <icon-copy :size="14" aria-hidden="true" />
                    </button>
                  </div>
                </footer>
              </div>
            </article>
          </div>
        </div>

        <div class="composerDock">
          <div class="composerContainer">
            <div v-if="composerError" class="composerErrorBanner" role="alert">
              <icon-alert-circle :size="15" class="alertIcon" aria-hidden="true" />
              <span class="errorMessageText">{{ composerError }}</span>
              <button class="miniIconButton" type="button" aria-label="关闭错误提示" @click="composerError = ''">
                <icon-x :size="14" aria-hidden="true" />
              </button>
            </div>

            <div class="composerSurface" :class="{ focused: composerFocused }">
              <textarea
                ref="composerTextareaRef"
                v-model="promptDraft"
                class="composerTextarea"
                rows="3"
                :disabled="!envInfo.installed"
                placeholder="输入消息或编码任务，Enter 发送，Shift + Enter 换行…"
                aria-label="对话消息输入"
                @focus="composerFocused = true"
                @blur="composerFocused = false"
                @keydown="handleComposerKeydown" />

              <div class="composerToolbar">
                <div class="composerLeftControls">
                  <selectBox
                    v-if="availableModelOptions.length"
                    v-model="selectedModelKey"
                    size="small"
                    filterable
                    placeholder="选择模型"
                    class="modelSelectControl"
                    popperClass="codaModelSelectPopper"
                    aria-label="选择对话模型"
                    @change="handleModelChange">
                    <template #prefix>
                      <modelIcon v-if="currentModelOption" :model="currentModelOption.model" :size="15" />
                    </template>
                    <selectGroup
                      v-for="group in modelGroups"
                      :key="group.id"
                      :label="group.name">
                      <selectOption
                        v-for="model in group.models"
                        :key="`${model.provider}:::${model.id}`"
                        :label="model.name || model.id"
                        :value="`${model.provider}:::${model.id}`">
                        <div class="modelOptionRow">
                          <modelIcon :model="model.id" :size="16" />
                          <span class="modelOptionName">
                            <span class="modelScrollText">{{ model.name || model.id }}</span>
                          </span>
                        </div>
                      </selectOption>
                    </selectGroup>
                  </selectBox>

                  <selectBox
                    v-if="currentReasoningEfforts.length"
                    v-model="selectedReasoningEffort"
                    size="small"
                    placeholder="思考强度"
                    class="effortSelectControl"
                    aria-label="选择思考强度"
                    @change="handleModelChange">
                    <selectOption
                      v-for="effort in currentReasoningEfforts"
                      :key="effort.id"
                      :label="effort.name || effort.id"
                      :value="effort.id" />
                  </selectBox>

                  <button
                    v-if="!accountInfo.signedIn && !dshState.accountModels"
                    class="cwdChipButton loginChipButton"
                    type="button"
                    title="登录 Coda Bot 账号"
                    @click="accountDialogVisible = true">
                    <icon-user :size="13" aria-hidden="true" />
                    <span>登录 Coda Bot 账号</span>
                  </button>

                  <button
                    class="cwdChipButton"
                    type="button"
                    :title="currentWorkspacePath || '点击选择项目文件夹'"
                    @click="addWorkspaceFolder">
                    <icon-folder :size="13" aria-hidden="true" />
                    <span>{{ currentWorkspaceLabel }}</span>
                  </button>
                </div>

                <div class="composerRightControls">
                  <button
                    v-if="isCurrentRunning && !promptDraft.trim()"
                    class="stopRoundButton"
                    type="button"
                    aria-label="停止生成"
                    title="停止生成 (Esc)"
                    @click="stopCurrentSession">
                    <icon-player-stop-filled :size="14" aria-hidden="true" />
                  </button>
                  <button
                    v-else
                    class="sendRoundButton"
                    type="button"
                    :disabled="!canSubmitPrompt"
                    :aria-label="sendingPrompt ? '正在发送' : '发送消息'"
                    :title="sendingPrompt ? '正在发送' : '发送消息 (Enter)'"
                    @click="submitPrompt">
                    <icon-loader-2 v-if="sendingPrompt" :size="16" class="spinIcon" aria-hidden="true" />
                    <icon-arrow-up v-else :size="16" aria-hidden="true" />
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
      </section>

      <modalDialog
        v-model="firstOpenDialogVisible"
        title="已自动检测并启用本地 DSH"
        width="420px"
        alignCenter
        :closeOnClickModal="false"
        @close="acknowledgeFirstOpen">
        <template #header="{ titleId, titleClass }">
          <span class="dialogBadge" data-tone="success"><icon-check aria-hidden="true" /></span>
          <span :id="titleId" :class="titleClass">已自动检测并启用本地 DSH</span>
        </template>
        <div class="dshDialogBody">
          <div class="envInfoCard">
            <div class="envInfoRow">
              <span class="envInfoLabel">检测状态</span>
              <span class="envBadge successBadge">
                <icon-check :size="13" aria-hidden="true" />
                <span>已自动选择本机环境</span>
              </span>
            </div>
            <div class="envInfoRow">
              <span class="envInfoLabel">DSH 版本</span>
              <span class="envInfoValue monoValue">v{{ envInfo.version }}</span>
            </div>
            <div class="envInfoRow">
              <span class="envInfoLabel">本地路径</span>
              <span class="envInfoValue monoValue" :title="envInfo.executable">{{ envInfo.executable }}</span>
            </div>
          </div>
        </div>
        <template #footer>
          <actionButton variant="secondary" size="medium" @click="switchToManualLocate">手动定位其他路径</actionButton>
          <actionButton variant="primary" size="medium" @click="confirmFirstOpen">开始使用</actionButton>
        </template>
      </modalDialog>

      <modalDialog
        v-model="envSetupDialogVisible"
        :title="envInfo.installed ? '本地 DeepSeek Harness 环境' : '未检测到本地 DeepSeek Harness'"
        width="520px"
        alignCenter
        :closeOnClickModal="envInfo.installed"
        :closeOnPressEscape="envInfo.installed"
        :showClose="envInfo.installed">
        <template #header="{ titleId, titleClass }">
          <span class="dialogBadge" :data-tone="envInfo.installed ? 'info' : 'warning'">
            <icon-settings v-if="envInfo.installed" aria-hidden="true" />
            <icon-alert-circle v-else aria-hidden="true" />
          </span>
          <span :id="titleId" :class="titleClass">{{ envInfo.installed ? "本地 DeepSeek Harness 环境" : "未检测到本地 DeepSeek Harness" }}</span>
        </template>
        <div class="dshDialogBody">
          <template v-if="envInfo.installed">
            <div class="envInfoCard">
              <div class="envInfoRow">
                <span class="envInfoLabel">当前状态</span>
                <span class="envBadge" :class="dshState.running ? 'successBadge' : 'infoBadge'">
                  <span>{{ dshState.running ? "运行中" : "已就绪" }}</span>
                </span>
              </div>
              <div class="envInfoRow">
                <span class="envInfoLabel">当前版本</span>
                <span class="envInfoValue monoValue">v{{ envInfo.version }}</span>
              </div>
              <div class="envInfoRow">
                <span class="envInfoLabel">程序路径</span>
                <span class="envInfoValue monoValue" :title="envInfo.executable">{{ envInfo.executable }}</span>
              </div>
              <div class="envInfoRow">
                <span class="envInfoLabel">账号站点模型</span>
                <div class="siteSwitchInline">
                  <selectBox
                    :modelValue="currentSiteId"
                    size="small"
                    class="siteSelectControl"
                    aria-label="选择账号站点"
                    @change="handleSiteSelectChange(String($event) as SiteId)">
                    <selectOption v-for="(label, id) in tenantLabels" :key="id" :label="label" :value="id" />
                  </selectBox>
                  <actionButton variant="secondary" compactTouch :loading="refreshingModels" @click="refreshAccountModels">
                    刷新模型
                  </actionButton>
                </div>
              </div>
            </div>
          </template>

          <template v-else>
            <div class="warningCallout" role="status">
              <icon-alert-circle :size="18" class="calloutIcon" aria-hidden="true" />
              <div class="calloutBody">
                <div class="calloutTitle">
                  {{ envInfo.unsupportedVersion ? `检测到不兼容版本 v${envInfo.unsupportedVersion}（需 0.2.x）` : "系统环境中未找到 DeepSeek Harness (dsh)" }}
                </div>
                <div class="calloutDesc">
                  在终端执行以下命令安装，或手动定位程序位置。
                </div>
              </div>
            </div>
          </template>

          <div class="setupSection">
            <div class="setupSectionTitle">方式一：使用命令行安装（要求 0.2.x 版本）</div>
            <div class="commandBox">
              <code class="commandCode">{{ envInfo.installGuide.npm }}</code>
              <actionButton variant="secondary" compactTouch @click="copyText(envInfo.installGuide.npm)">复制命令</actionButton>
            </div>
            <div class="commandBox">
              <code class="commandCode">{{ envInfo.installGuide.pnpm }}</code>
              <actionButton variant="secondary" compactTouch @click="copyText(envInfo.installGuide.pnpm)">复制命令</actionButton>
            </div>
          </div>

          <div class="setupSection">
            <div class="setupSectionTitle">方式二：手动定位本地 DSH 路径</div>
            <div class="locateInputRow">
              <textInput
                v-model="manualPathInput"
                class="locateInput"
                placeholder="输入 dsh 可执行文件路径或所在目录，如 /opt/homebrew/bin/dsh"
                aria-label="DSH 程序路径"
                @keydown.enter.prevent="submitManualLocate" />
              <actionButton variant="secondary" size="medium" compactTouch @click="browseManualLocateDirectory">浏览目录</actionButton>
              <actionButton
                variant="primary"
                size="medium"
                compactTouch
                :loading="locatingPath"
                :disabled="!manualPathInput.trim()"
                @click="submitManualLocate">
                定位并验证
              </actionButton>
            </div>
            <div v-if="locateError" class="locateErrorBox" role="alert">
              <icon-alert-circle :size="15" aria-hidden="true" />
              <span>{{ locateError }}</span>
            </div>
          </div>
        </div>

        <template #footer>
          <actionButton v-if="!envInfo.installed" variant="secondary" size="medium" @click="safeGoHome">{{ embeddedName ? "返回工作台" : "退出回首页" }}</actionButton>
          <actionButton variant="secondary" size="medium" :loading="inspectingEnv" @click="recheckEnvironment">重新检测环境</actionButton>
          <actionButton v-if="envInfo.installed" variant="primary" size="medium" @click="envSetupDialogVisible = false">完成</actionButton>
        </template>
      </modalDialog>

      <modalDialog
        v-model="accountDialogVisible"
        class="accountLoginDialog"
        title="账号登录"
        width="420px"
        alignCenter>
        <template #header="{ titleId, titleClass }">
          <span class="dialogBadge" data-tone="brand"><icon-user aria-hidden="true" /></span>
          <span :id="titleId" :class="titleClass">账号登录</span>
        </template>
        <accountPanel v-if="accountDialogVisible" offlineEntry @authenticated="onAccountAuthenticated" @openProviders="onAccountDialogOpenProviders" />
      </modalDialog>

      <workspacePicker ref="directoryPickerRef" hideTrigger />
      <harnessPicker v-model="harnessPickerVisible" @select="changeHarness" />
    </div>

    <piAgent
      v-else-if="isPiModule"
      ref="piAgentRef"
      :embedded="!!embeddedName"
      :projectDirectory="projectDirectory"
      @exit="safeGoHome"
      @changeHarness="changeHarness" />

    <template v-else>
      <div class="moduleToolbar">
        <actionButton class="homeButton" variant="secondary" size="medium" compactTouch aria-label="返回首页" title="返回首页" @click="safeGoHome">
          <icon-arrow-left :size="16" aria-hidden="true" />
          <span>返回首页</span>
        </actionButton>
      </div>
      <iframe
        v-if="viewUrl"
        ref="moduleFrame"
        class="moduleFrame"
        :src="viewUrl"
        :title="moduleLabel || moduleName"
        @load="handleSiteChange" />
    </template>
    <settings v-if="!embeddedName" v-model="settingsVisible" />
  </main>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, reactive, ref, watch } from "vue";
import { useMenuCommand } from "@/lib/menuCommand";
import { useRoute, useRouter } from "vue-router";
import { ElMessage, ElMessageBox } from "element-plus";
import {
  IconArrowLeft,
  IconArrowUp,
  IconAlertCircle,
  IconArchive,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconCopy,
  IconEdit,
  IconFolder,
  IconFolderPlus,
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconLoader2,
  IconMessageCircle,
  IconMessagePlus,
  IconPin,
  IconPlayerStopFilled,
  IconPlus,
  IconSearch,
  IconSettings,
  IconSparkles,
  IconTrash,
  IconUser,
  IconX,
} from "@tabler/icons-vue";
import { hasInsetTitlebar } from "@/lib/platform";
import { hostCapabilities } from "@/lib/host";
import { appMode } from "@/lib/appMode";
import { isStaleAccountError, peekDesktopAccount, readAccount, selectedSite, selectSite, type DesktopAccount } from "@/lib/cloudClient";
import type { SiteId } from "@/lib/projectManifest";
import { tenantLabels } from "@coda/identity/types";
import { writeClipboardText } from "@/lib/clipboard";
import { modelIcon } from "@coda/model-icons";
import { modelChoices, refreshAiModels } from "@/stores/settings";
import { useWorkspaceStore } from "@/stores/workspace";
import settings from "@/components/settings/index.vue";
import accountPanel from "@/components/settings/panels/account.vue";
import messageMarkdown from "@/components/messageMarkdown.vue";
import workspacePicker from "@/pages/home/workspacePicker.vue";
import harnessPicker from "@/components/harnessPicker.vue";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { isBuiltinHarness, type LocalHarness } from "@/lib/codaWork";

const piAgent = defineAsyncComponent(() => import("./piAgent.vue"));

type HostModule = {
  id: string;
  label: string;
  enabled: boolean;
};

type DshSessionSummary = {
  sessionId: string;
  title: string;
  updatedAt: number;
  running: boolean;
  blank: boolean;
  cwd?: string;
  error?: string;
};

type DshWorkspace = {
  workspaceId: string;
  path: string;
  title: string;
  sessionIds: string[];
  sessions: DshSessionSummary[];
};

type DshConversationStep =
  | { id: string; type: "thinking"; content: string; streaming?: boolean }
  | { id: string; type: "tool"; callId: string; name: string; args: string; result?: string; isError?: boolean; status: "running" | "completed" | "error" }
  | { id: string; type: "text"; content: string; streaming?: boolean };

type DshConversationMessage = {
  id: string;
  role: "user" | "assistant";
  turn?: number;
  time: number;
  content: string;
  model?: string;
  provider?: string;
  streaming?: boolean;
  interrupted?: boolean;
  error?: string;
  usage?: { inputTokens: number; outputTokens: number };
  steps?: DshConversationStep[];
};

type DshModelGroup = {
  id: string;
  name: string;
  models: Array<{
    id: string;
    name: string;
    provider?: string;
    category?: string;
    categoryOrder?: number;
    description?: string;
    reasoning?: {
      efforts: Array<{ id: string; name: string; description?: string }>;
      defaultEffort?: string;
    };
  }>;
};

type DshDisplayModelGroup = {
  id: string;
  name: string;
  models: Array<{
    id: string;
    name: string;
    provider: string;
    category?: string;
    categoryOrder?: number;
    description?: string;
    reasoning?: {
      efforts: Array<{ id: string; name: string; description?: string }>;
      defaultEffort?: string;
    };
  }>;
};

// 嵌入工作区时由宿主指定模块和项目文件夹，退出与更换 harness 交给宿主处理。
const props = defineProps<{ embeddedName?: string; projectDirectory?: string }>();
const emit = defineEmits<{ exit: []; changeHarness: [module: string] }>();
const route = useRoute();
const router = useRouter();
const harnessPickerVisible = ref(false);
const exitLabel = computed(() => props.embeddedName ? "返回 Coda Bot 工作台" : "退出 Coda Bot Work 回到首页");
const workspaceStore = useWorkspaceStore();
const canUseModules = hostCapabilities.modules;
const moduleHeaders = { "x-coda-workspace": "1" };
const pageLifetime = new AbortController();
const moduleFrame = ref<HTMLIFrameElement>();
const piAgentRef = ref<InstanceType<typeof piAgent>>();
const directoryPickerRef = ref<InstanceType<typeof workspacePicker>>();
defineExpose({ isBusy: () => piAgentRef.value?.isBusy() ?? false });
const chatViewportRef = ref<HTMLElement>();
const composerTextareaRef = ref<HTMLTextAreaElement>();
const moduleReady = ref(false);
const moduleLabel = ref("");
let verifyRequestId = 0;
let navigatingHome = false;
let pollTimer: ReturnType<typeof setInterval> | undefined;

const moduleName = computed(() => {
  if (props.embeddedName) return props.embeddedName;
  const param = route.params.name;
  const query = route.query.name ?? route.query.id;
  const raw = Array.isArray(param) ? param[0] : param || (Array.isArray(query) ? query[0] : query);
  return typeof raw === "string" ? raw.trim() : "";
});

const isDshModule = computed(() => moduleName.value === "deepseekHarness");
const isPiModule = computed(() => isBuiltinHarness(moduleName.value));

const viewUrl = computed(() =>
  canUseModules && moduleReady.value && moduleName.value && !isDshModule.value && !isPiModule.value
    ? `/api/modules/view?name=${encodeURIComponent(moduleName.value)}`
    : "",
);

const sidebarCollapsed = ref(false);
const searchExpanded = ref(false);
const searchQuery = ref("");
const collapsedWorkspaces = ref(new Set<string>());
const currentWorkspaceId = ref("");
const ungroupedSessionSelected = ref(false);
const activeSessionId = ref("");
const promptDraft = ref("");
const composerFocused = ref(false);
const composerError = ref("");
const sendingPrompt = ref(false);
const startingEngine = ref(false);
const inspectingEnv = ref(false);
const locatingPath = ref(false);
const refreshingModels = ref(false);
const firstOpenDialogVisible = ref(false);
const envSetupDialogVisible = ref(false);
const accountDialogVisible = ref(false);
const settingsVisible = ref(false);
useMenuCommand("settings", () => { if (!props.embeddedName) settingsVisible.value = true; });
const accountInfo = ref<DesktopAccount>({ enabled: false, signedIn: false });
const manualPathInput = ref("");
const locateError = ref("");
const currentSiteId = ref<SiteId>(selectedSite());
const selectedModelKey = ref("");
const selectedReasoningEffort = ref("");
let followBottom = true;
let sessionBlanked = false;

const envInfo = reactive({
  installed: false,
  firstOpen: false,
  version: "",
  executable: "",
  unsupportedVersion: "",
  installGuide: {
    npm: "npm install -g @deepseek-ai/dsh",
    pnpm: "pnpm add -g @deepseek-ai/dsh",
    requirement: "DeepSeek Harness 0.2.x",
  },
});

const dshState = reactive<{
  running: boolean;
  version: string;
  executable: string;
  accountModels: number;
  accountError: string;
  identityLost: boolean;
  workspaces: DshWorkspace[];
  sessions: DshSessionSummary[];
  pinnedSessionIds: string[];
  modelCatalog: {
    default?: { provider: string; model: string; reasoningEffort?: string };
    groups?: DshModelGroup[];
  } | null;
  activeSession: {
    sessionId: string;
    title: string;
    cwd: string;
    running: boolean;
    error?: string;
    modelSelection?: { provider: string; model: string; reasoningEffort?: string } | null;
    messages: DshConversationMessage[];
  } | null;
}>({
  running: false,
  version: "",
  executable: "",
  accountModels: 0,
  accountError: "",
  identityLost: false,
  workspaces: [],
  sessions: [],
  pinnedSessionIds: [],
  modelCatalog: null,
  activeSession: null,
});

const quickPrompts = [
  {
    title: "梳理项目架构与模块职责",
    desc: "快速扫描当前项目目录并总结关键模块结构",
    prompt: "请帮我浏览当前项目目录结构，梳理核心模块职责与关键入口文件。",
  },
  {
    title: "排查代码潜在问题并修复",
    desc: "定位异常逻辑、类型错误或边界隐患",
    prompt: "请检查当前工作区中的代码，排查潜在的逻辑问题或类型错误并给出修复方案。",
  },
  {
    title: "规划并实现新功能特性",
    desc: "结合现有代码规范编写最小可运行实现",
    prompt: "我需要在此项目中开发一个新功能，请先阅读现有代码约定并与我确认实现方案。",
  },
];

const pinnedSet = computed(() => new Set(dshState.pinnedSessionIds));

const filteredWorkspaces = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return dshState.workspaces;
  return dshState.workspaces
    .map(ws => {
      const titleMatch = ws.title.toLowerCase().includes(q) || ws.path.toLowerCase().includes(q);
      const matchedSessions = ws.sessions.filter(s => (s.title || "新对话").toLowerCase().includes(q));
      if (titleMatch) return ws;
      if (matchedSessions.length) return { ...ws, sessions: matchedSessions };
      return null;
    })
    .filter((ws): ws is DshWorkspace => ws !== null);
});

const ungroupedSessions = computed(() => {
  const groupedIds = new Set(dshState.workspaces.flatMap(w => w.sessionIds));
  const q = searchQuery.value.trim().toLowerCase();
  return dshState.sessions.filter(s => {
    if (groupedIds.has(s.sessionId)) return false;
    if (s.blank && s.sessionId !== activeSessionId.value) return false;
    if (!q) return true;
    return (s.title || "新对话").toLowerCase().includes(q);
  });
});

const currentWorkspace = computed(() => ungroupedSessionSelected.value ? null :
  dshState.workspaces.find(w => w.workspaceId === currentWorkspaceId.value) ?? dshState.workspaces[0] ?? null,
);

const currentWorkspacePath = computed(() => {
  if (currentWorkspace.value) return currentWorkspace.value.path;
  if (!activeSessionId.value) return "";
  return (dshState.activeSession?.sessionId === activeSessionId.value ? dshState.activeSession.cwd : "")
    || dshState.sessions.find(s => s.sessionId === activeSessionId.value)?.cwd || "";
});

const currentWorkspaceLabel = computed(() => {
  if (currentWorkspace.value) return currentWorkspace.value.title;
  const cwd = currentWorkspacePath.value;
  return cwd ? cwd.split(/[\\/]/).filter(Boolean).at(-1) || cwd : "选择项目文件夹";
});

const currentSessionTitle = computed(() => {
  if (dshState.activeSession?.sessionId === activeSessionId.value && dshState.activeSession.title) {
    return dshState.activeSession.title;
  }
  const found = dshState.sessions.find(s => s.sessionId === activeSessionId.value);
  return found?.title || "新对话";
});

const activeMessages = computed(() =>
  dshState.activeSession?.sessionId === activeSessionId.value
    ? dshState.activeSession.messages
    : [],
);

const isCurrentRunning = computed(() => {
  if (dshState.activeSession?.sessionId === activeSessionId.value && dshState.activeSession.running) {
    return true;
  }
  const found = dshState.sessions.find(s => s.sessionId === activeSessionId.value);
  return Boolean(found?.running);
});

const modelGroups = computed<DshDisplayModelGroup[]>(() => {
  const catalogGroups = dshState.modelCatalog?.groups ?? [];
  const choiceById = new Map(modelChoices.value.map(item => [item.modelId, item]));
  const defaultCodaLabel = `Coda Bot · ${tenantLabels[currentSiteId.value]}`;
  const catalogCodaGroup = catalogGroups.find(g => g.id === "coda" && g.models.length > 0);
  const rawCodaModels = catalogCodaGroup
    ? catalogCodaGroup.models
    : modelChoices.value
        .filter(m => m.streaming !== false)
        .map(m => ({
          id: m.modelId,
          name: m.label || m.modelId,
          category: m.category || m.providerLabel || m.group || m.vendor,
          categoryOrder: m.categoryOrder,
        }));

  const codaBuckets = new Map<string, { id: string; name: string; order: number; firstIndex: number; models: DshDisplayModelGroup["models"] }>();
  rawCodaModels.forEach((model, index) => {
    const matched = choiceById.get(model.id);
    const label = model.category?.trim()
      || matched?.category?.trim()
      || matched?.providerLabel?.trim()
      || matched?.group?.trim()
      || matched?.vendor?.trim()
      || catalogCodaGroup?.name
      || defaultCodaLabel;
    const rawOrder = model.categoryOrder ?? matched?.categoryOrder;
    const order = typeof rawOrder === "number" && Number.isFinite(rawOrder) ? rawOrder : Infinity;
    let bucket = codaBuckets.get(label);
    if (!bucket) {
      bucket = { id: `coda:${label}`, name: label, order, firstIndex: index, models: [] };
      codaBuckets.set(label, bucket);
    } else if (order < bucket.order) {
      bucket.order = order;
    }
    bucket.models.push({
      ...model,
      provider: "coda",
    });
  });

  const sortedCodaGroups: DshDisplayModelGroup[] = [...codaBuckets.values()]
    .sort((left, right) => left.order - right.order || left.firstIndex - right.firstIndex)
    .map(({ id, name, models }) => ({ id, name, models }));

  const otherGroups: DshDisplayModelGroup[] = catalogGroups
    .filter(g => g.id !== "coda")
    .map(g => ({
      id: g.id,
      name: g.name,
      models: g.models.map(m => ({
        ...m,
        provider: g.id,
      })),
    }));

  return [...sortedCodaGroups, ...otherGroups];
});

const availableModelOptions = computed(() =>
  modelGroups.value.flatMap(g => g.models.map(m => ({
    key: `${m.provider}:::${m.id}`,
    provider: m.provider,
    providerName: g.name,
    model: m.id,
    modelName: m.name || m.id,
    reasoning: m.reasoning,
  }))),
);

const currentModelOption = computed(() =>
  availableModelOptions.value.find(item => item.key === selectedModelKey.value) ?? null,
);

const currentReasoningEfforts = computed(() =>
  currentModelOption.value?.reasoning?.efforts ?? [],
);

const canSubmitPrompt = computed(() =>
  envInfo.installed && !sendingPrompt.value && Boolean(promptDraft.value.trim()),
);

async function callDsh<T = any>(action: string, input: Record<string, unknown> = {}): Promise<T> {
  const { data } = await axios.post<{ code?: number; data?: T; message?: string }>(
    "/api/modules/run",
    { name: "deepseekHarness", action, input },
    { headers: moduleHeaders, signal: pageLifetime.signal },
  );
  if (data.code !== 200) {
    throw new Error(data.message || "模块操作失败");
  }
  return data.data as T;
}

function applyStateSnapshot(snapshot: any) {
  if (!snapshot || typeof snapshot !== "object") return;
  dshState.running = Boolean(snapshot.running);
  if (typeof snapshot.version === "string" && snapshot.version) {
    dshState.version = snapshot.version;
    envInfo.version = snapshot.version;
  }
  if (typeof snapshot.executable === "string" && snapshot.executable) {
    dshState.executable = snapshot.executable;
    envInfo.executable = snapshot.executable;
  }
  dshState.accountModels = typeof snapshot.accountModels === "number" ? snapshot.accountModels : 0;
  dshState.accountError = typeof snapshot.accountError === "string" ? snapshot.accountError : "";
  dshState.identityLost = Boolean(snapshot.identityLost);
  if (Array.isArray(snapshot.sessions)) {
    dshState.sessions = snapshot.sessions;
  }
  if (Array.isArray(snapshot.workspaces)) {
    dshState.workspaces = snapshot.workspaces;
    if (!ungroupedSessionSelected.value) {
      if (!currentWorkspaceId.value && dshState.workspaces.length > 0) {
        currentWorkspaceId.value = dshState.workspaces[0]!.workspaceId;
      } else if (currentWorkspaceId.value && !dshState.workspaces.some(w => w.workspaceId === currentWorkspaceId.value)) {
        currentWorkspaceId.value = dshState.workspaces[0]?.workspaceId ?? "";
      }
    }
    syncSessionWithWorkspace(currentWorkspaceId.value);
  }
  if (Array.isArray(snapshot.pinnedSessionIds)) {
    dshState.pinnedSessionIds = snapshot.pinnedSessionIds;
  }
  if (snapshot.modelCatalog) {
    dshState.modelCatalog = snapshot.modelCatalog;
    syncSelectedModelFromCatalog();
  }
  if (snapshot.activeSession) {
    if (!activeSessionId.value && !sessionBlanked && sessionBelongsToWorkspace(snapshot.activeSession.sessionId)) {
      activeSessionId.value = snapshot.activeSession.sessionId;
    }
    if (activeSessionId.value === snapshot.activeSession.sessionId && sessionBelongsToWorkspace(snapshot.activeSession.sessionId)) {
      dshState.activeSession = snapshot.activeSession;
      const sel = snapshot.activeSession.modelSelection;
      if (sel?.provider && sel?.model) {
        const key = `${sel.provider}:::${sel.model}`;
        if (availableModelOptions.value.some(opt => opt.key === key)) {
          selectedModelKey.value = key;
          selectedReasoningEffort.value = sel.reasoningEffort || "";
        }
      }
      if (followBottom) {
        void scrollToBottom();
      }
    } else {
      if (activeSessionId.value === snapshot.activeSession.sessionId) {
        activeSessionId.value = "";
      }
      dshState.activeSession = null;
    }
  } else {
    dshState.activeSession = null;
  }
}

function syncSelectedModelFromCatalog() {
  const codaOption = availableModelOptions.value.find(item => item.provider === "coda");
  if (selectedModelKey.value && availableModelOptions.value.some(item => item.key === selectedModelKey.value)) {
    if (codaOption && !selectedModelKey.value.startsWith("coda:::") && !dshState.activeSession?.modelSelection) {
      selectedModelKey.value = codaOption.key;
      selectedReasoningEffort.value = codaOption.reasoning?.defaultEffort || "";
    }
    return;
  }
  if (codaOption) {
    selectedModelKey.value = codaOption.key;
    selectedReasoningEffort.value = codaOption.reasoning?.defaultEffort || "";
    return;
  }
  const def = dshState.modelCatalog?.default;
  if (def?.provider && def?.model) {
    const defKey = `${def.provider}:::${def.model}`;
    const matched = availableModelOptions.value.find(item => item.key === defKey);
    if (matched) {
      selectedModelKey.value = matched.key;
      selectedReasoningEffort.value = def.reasoningEffort || matched.reasoning?.defaultEffort || "";
      return;
    }
  }
  const first = availableModelOptions.value[0];
  if (first) {
    selectedModelKey.value = first.key;
    selectedReasoningEffort.value = first.reasoning?.defaultEffort || "";
  }
}

let moduleAccountRequest = 0;
async function refreshModuleAccount() {
  const current = ++moduleAccountRequest;
  const snapshot = peekDesktopAccount();
  if (!snapshot) {
    accountInfo.value = { enabled: hostCapabilities.desktopAccount, signedIn: false };
  }
  try {
    const status = await readAccount(currentSiteId.value);
    if (current !== moduleAccountRequest) return;
    accountInfo.value = status;
    await refreshAiModels().catch(() => {});
    if (current === moduleAccountRequest) syncSelectedModelFromCatalog();
  } catch (error) {
    if (isStaleAccountError(error) || current !== moduleAccountRequest) return;
    if (axios.isAxiosError(error) && error.response?.status === 401) {
      accountInfo.value = { enabled: true, signedIn: false };
    } else {
      const latestSnapshot = peekDesktopAccount();
      accountInfo.value = latestSnapshot ?? { enabled: hostCapabilities.desktopAccount, signedIn: false };
    }
    await refreshAiModels().catch(() => {});
    if (current === moduleAccountRequest) syncSelectedModelFromCatalog();
  }
}

async function onAccountAuthenticated() {
  accountDialogVisible.value = false;
  await refreshModuleAccount();
  await refreshAccountModels();
}

function onAccountInvalidated() {
  moduleAccountRequest += 1;
  accountInfo.value = { enabled: hostCapabilities.desktopAccount, signedIn: false };
  syncSelectedModelFromCatalog();
}

function onAccountReplaced() {
  const latest = peekDesktopAccount();
  if (!latest) return;
  moduleAccountRequest += 1;
  accountInfo.value = latest;
  syncSelectedModelFromCatalog();
}

function onAccountDialogOpenProviders() {
  accountDialogVisible.value = false;
  settingsVisible.value = true;
}

async function onProvidersUpdated() {
  await refreshAiModels().catch(() => {});
  syncSelectedModelFromCatalog();
  if (envInfo.installed) {
    await refreshAccountModels().catch(() => {});
  }
}

async function initializeDshEnvironment() {
  inspectingEnv.value = true;
  try {
    void refreshModuleAccount();
    const result = await callDsh("inspect");
    envInfo.installed = Boolean(result.installed);
    envInfo.firstOpen = Boolean(result.firstOpen);
    envInfo.version = result.version || result.selected?.version || "";
    envInfo.executable = result.executable || result.selected?.executable || "";
    envInfo.unsupportedVersion = result.unsupportedVersion || "";
    if (result.installGuide) {
      Object.assign(envInfo.installGuide, result.installGuide);
    }
    manualPathInput.value = envInfo.executable;

    if (!envInfo.installed) {
      envSetupDialogVisible.value = true;
      return;
    }

    if (envInfo.firstOpen) {
      firstOpenDialogVisible.value = true;
    }

    await startAndLoadDsh();
  } catch (error) {
    composerError.value = error instanceof Error ? error.message : "检测本地 DSH 环境失败";
    envSetupDialogVisible.value = true;
  } finally {
    inspectingEnv.value = false;
  }
}

async function startAndLoadDsh() {
  if (!envInfo.installed || startingEngine.value) return;
  startingEngine.value = true;
  composerError.value = "";
  try {
    const started = await callDsh("ensureRunning", {
      siteId: currentSiteId.value,
      executable: envInfo.executable || undefined,
    });
    if (started?.state) {
      applyStateSnapshot(started.state);
    }
    if (!dshState.workspaces.length && workspaceStore.projectList.length) {
      await importCodaProjects();
    }
    await openProjectFolder();
  } catch (error) {
    composerError.value = error instanceof Error ? error.message : "启动本地 DSH 失败";
  } finally {
    startingEngine.value = false;
  }
}

async function acknowledgeFirstOpen() {
  if (!envInfo.firstOpen) return;
  envInfo.firstOpen = false;
  await callDsh("acknowledge").catch(() => {});
}

async function confirmFirstOpen() {
  await acknowledgeFirstOpen();
  firstOpenDialogVisible.value = false;
  composerTextareaRef.value?.focus();
}

function switchToManualLocate() {
  void acknowledgeFirstOpen();
  firstOpenDialogVisible.value = false;
  locateError.value = "";
  manualPathInput.value = envInfo.executable;
  envSetupDialogVisible.value = true;
}

function openEnvSettingsDialog() {
  locateError.value = "";
  manualPathInput.value = envInfo.executable;
  envSetupDialogVisible.value = true;
}

async function recheckEnvironment() {
  locateError.value = "";
  inspectingEnv.value = true;
  try {
    const result = await callDsh("inspect");
    envInfo.installed = Boolean(result.installed);
    envInfo.firstOpen = Boolean(result.firstOpen);
    envInfo.version = result.version || result.selected?.version || "";
    envInfo.executable = result.executable || result.selected?.executable || "";
    envInfo.unsupportedVersion = result.unsupportedVersion || "";
    if (envInfo.installed) {
      manualPathInput.value = envInfo.executable;
      ElMessage.success(`已检测到本地 DSH v${envInfo.version}`);
      envSetupDialogVisible.value = false;
      if (envInfo.firstOpen) {
        firstOpenDialogVisible.value = true;
      }
      await startAndLoadDsh();
    } else {
      locateError.value = envInfo.unsupportedVersion
        ? `检测到版本 v${envInfo.unsupportedVersion}，请安装 0.2.x 版本`
        : "仍未在系统环境中检测到可用的 DSH，请确认已安装或手动定位路径";
    }
  } catch (error) {
    locateError.value = error instanceof Error ? error.message : "环境检测失败";
  } finally {
    inspectingEnv.value = false;
  }
}

async function browseManualLocateDirectory() {
  const chosen = await directoryPickerRef.value?.chooseDirectory();
  if (chosen) {
    manualPathInput.value = chosen;
    locateError.value = "";
  }
}

async function submitManualLocate() {
  const path = manualPathInput.value.trim();
  if (!path || locatingPath.value) return;
  locatingPath.value = true;
  locateError.value = "";
  try {
    const result = await callDsh("locate", { path });
    envInfo.installed = true;
    envInfo.version = result.version;
    envInfo.executable = result.executable;
    manualPathInput.value = result.executable;
    await callDsh("acknowledge").catch(() => {});
    envInfo.firstOpen = false;
    envSetupDialogVisible.value = false;
    ElMessage.success(`已定位并启用本地 DSH v${result.version}`);
    await startAndLoadDsh();
  } catch (error) {
    locateError.value = error instanceof Error ? error.message : "无法验证该路径下的 DSH 程序";
  } finally {
    locatingPath.value = false;
  }
}

async function addWorkspaceFolder() {
  const directory = await directoryPickerRef.value?.chooseDirectory();
  if (!directory) return;
  try {
    const res = await callDsh("createWorkspace", { path: directory });
    if (res?.state) applyStateSnapshot(res.state);
    if (res?.workspace?.workspaceId) {
      selectWorkspaceById(res.workspace.workspaceId);
    }
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "添加项目文件夹失败");
  }
}

async function importCodaProjects() {
  for (const proj of workspaceStore.projectList.slice(0, 8)) {
    if (!proj.directory) continue;
    try {
      const res = await callDsh("createWorkspace", { path: proj.directory });
      if (res?.state) applyStateSnapshot(res.state);
    } catch { /* 忽略不存在的旧工程目录 */ }
  }
}

function findSessionWorkspaceId(sessionId: string) {
  if (!sessionId) return "";
  const byId = dshState.workspaces.find(w => w.sessionIds.includes(sessionId));
  if (byId) return byId.workspaceId;
  const sess = dshState.sessions.find(s => s.sessionId === sessionId)
    ?? (dshState.activeSession?.sessionId === sessionId ? dshState.activeSession : undefined);
  if (sess?.cwd) {
    const byPath = dshState.workspaces.find(w => w.path === sess.cwd);
    if (byPath) return byPath.workspaceId;
  }
  return "";
}

function sessionBelongsToWorkspace(sessionId: string, workspaceId = currentWorkspace.value?.workspaceId || currentWorkspaceId.value) {
  if (!sessionId) return false;
  const ownerId = findSessionWorkspaceId(sessionId);
  if (!workspaceId) return !ownerId;
  return ownerId === workspaceId;
}

function syncSessionWithWorkspace(workspaceId = currentWorkspaceId.value) {
  if (activeSessionId.value && !sessionBelongsToWorkspace(activeSessionId.value, workspaceId)) {
    resetActiveSessionBlank();
  }
}

function selectAndToggleWorkspace(ws: DshWorkspace) {
  ungroupedSessionSelected.value = false;
  currentWorkspaceId.value = ws.workspaceId;
  syncSessionWithWorkspace(ws.workspaceId);
  if (collapsedWorkspaces.value.has(ws.workspaceId)) {
    collapsedWorkspaces.value.delete(ws.workspaceId);
  } else {
    collapsedWorkspaces.value.add(ws.workspaceId);
  }
}

function selectWorkspaceById(workspaceId: string) {
  ungroupedSessionSelected.value = false;
  currentWorkspaceId.value = workspaceId;
  if (workspaceId) collapsedWorkspaces.value.delete(workspaceId);
  syncSessionWithWorkspace(workspaceId);
}

function handleWorkspaceSwitch(command: string) {
  if (command === "__add__") {
    void addWorkspaceFolder();
    return;
  }
  selectWorkspaceById(command);
}

async function createNewSession(workspaceId?: string) {
  const targetWsId = workspaceId || currentWorkspaceId.value || dshState.workspaces[0]?.workspaceId;
  if (targetWsId) {
    selectWorkspaceById(targetWsId);
  }
  composerError.value = "";
  try {
    const res = await callDsh("createSession", {
      ...(targetWsId ? { workspaceId: targetWsId } : {}),
    });
    if (res?.sessionId) {
      sessionBlanked = false;
      activeSessionId.value = res.sessionId;
    }
    if (res?.state) {
      applyStateSnapshot(res.state);
    }
    await nextTick();
    composerTextareaRef.value?.focus();
  } catch (error) {
    resetActiveSessionBlank();
    ElMessage.error(error instanceof Error ? error.message : "新建对话失败");
  }
}

function resetActiveSessionBlank() {
  sessionBlanked = true;
  activeSessionId.value = "";
  dshState.activeSession = null;
}

async function selectSession(sessionId: string, workspaceId?: string) {
  if (!sessionId) return;
  const ownerWsId = workspaceId || findSessionWorkspaceId(sessionId);
  ungroupedSessionSelected.value = !ownerWsId;
  currentWorkspaceId.value = ownerWsId;
  if (ownerWsId) {
    collapsedWorkspaces.value.delete(ownerWsId);
  }
  sessionBlanked = false;
  activeSessionId.value = sessionId;
  followBottom = true;
  try {
    const res = await callDsh("openSession", { sessionId });
    if (res?.state) applyStateSnapshot(res.state);
    await scrollToBottom();
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "打开对话失败");
  }
}

async function promptRenameWorkspace(ws: DshWorkspace) {
  const result = await ElMessageBox.prompt("请输入项目文件夹显示名称", "重命名项目", {
    inputValue: ws.title,
    confirmButtonText: "保存",
    cancelButtonText: "取消",
    inputValidator: value => Boolean(value?.trim()) || "名称不能为空",
  }).catch(() => null);
  if (!result) return;
  try {
    const res = await callDsh("renameWorkspace", { workspaceId: ws.workspaceId, title: result.value.trim() });
    if (res?.state) applyStateSnapshot(res.state);
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "重命名项目失败");
  }
}

async function removeWorkspace(ws: DshWorkspace) {
  const confirmed = await ElMessageBox.confirm(
    `从侧边栏移除项目“${ws.title}”？本地文件夹及已有对话历史将完整保留。`,
    "移除项目文件夹",
    { confirmButtonText: "移除", cancelButtonText: "取消", type: "warning" },
  ).then(() => true, () => false);
  if (!confirmed) return;
  try {
    const res = await callDsh("deleteWorkspace", { workspaceId: ws.workspaceId });
    if (currentWorkspaceId.value === ws.workspaceId) {
      resetActiveSessionBlank();
    }
    if (res?.state) applyStateSnapshot(res.state);
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "移除项目失败");
  }
}

async function promptRenameSession(sess: DshSessionSummary) {
  const result = await ElMessageBox.prompt("请输入对话标题", "重命名对话", {
    inputValue: sess.title === "新对话" ? "" : sess.title,
    confirmButtonText: "保存",
    cancelButtonText: "取消",
    inputValidator: value => Boolean(value?.trim()) || "标题不能为空",
  }).catch(() => null);
  if (!result) return;
  try {
    const res = await callDsh("renameSession", { sessionId: sess.sessionId, title: result.value.trim() });
    if (res?.state) applyStateSnapshot(res.state);
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "重命名对话失败");
  }
}

function promptRenameActiveSession() {
  if (!activeSessionId.value) return;
  const found = dshState.sessions.find(s => s.sessionId === activeSessionId.value) ?? {
    sessionId: activeSessionId.value,
    title: currentSessionTitle.value,
    updatedAt: Date.now(),
    running: false,
    blank: false,
  };
  void promptRenameSession(found);
}

async function togglePinSession(sessionId: string) {
  const action = pinnedSet.value.has(sessionId) ? "unpinSession" : "pinSession";
  try {
    const res = await callDsh(action, { sessionId });
    if (res?.state) applyStateSnapshot(res.state);
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "操作失败");
  }
}

async function archiveSessionItem(sessionId: string) {
  try {
    const res = await callDsh("archiveSession", { sessionId });
    if (activeSessionId.value === sessionId) {
      activeSessionId.value = "";
      dshState.activeSession = null;
    }
    if (res?.state) applyStateSnapshot(res.state);
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "归档对话失败");
  }
}

async function handleModelChange() {
  const opt = currentModelOption.value;
  if (!opt) return;
  if (opt.reasoning?.efforts?.length) {
    if (!opt.reasoning.efforts.some(e => e.id === selectedReasoningEffort.value)) {
      selectedReasoningEffort.value = opt.reasoning.defaultEffort || opt.reasoning.efforts[0]!.id;
    }
  } else {
    selectedReasoningEffort.value = "";
  }
  if (!activeSessionId.value) return;
  try {
    const res = await callDsh("selectModel", {
      sessionId: activeSessionId.value,
      provider: opt.provider,
      model: opt.model,
      reasoningEffort: selectedReasoningEffort.value || undefined,
    });
    if (res?.state) applyStateSnapshot(res.state);
  } catch (error) {
    composerError.value = error instanceof Error ? error.message : "切换模型失败";
  }
}

async function submitPrompt() {
  const draftSnapshot = promptDraft.value;
  const text = draftSnapshot.trim();
  if (!text || sendingPrompt.value || !envInfo.installed) return;
  if (activeSessionId.value && !sessionBelongsToWorkspace(activeSessionId.value)) {
    resetActiveSessionBlank();
  }
  if (ungroupedSessionSelected.value && (!activeSessionId.value || !currentWorkspacePath.value)) {
    composerError.value = "无法确认当前对话的工作目录，请重新打开对话";
    return;
  }
  const sessionId = activeSessionId.value || undefined;
  sendingPrompt.value = true;
  composerError.value = "";
  followBottom = true;
  const opt = currentModelOption.value;
  try {
    const res = await callDsh("sendPrompt", {
      sessionId,
      workspaceId: currentWorkspace.value?.workspaceId || currentWorkspaceId.value || undefined,
      cwd: currentWorkspacePath.value || undefined,
      text,
      mode: sessionId && isCurrentRunning.value ? "steer" : "queue",
      provider: opt?.provider,
      model: opt?.model,
      reasoningEffort: selectedReasoningEffort.value || undefined,
    });
    if (promptDraft.value === draftSnapshot || promptDraft.value === text) {
      promptDraft.value = "";
    }
    if (res?.sessionId) {
      sessionBlanked = false;
      activeSessionId.value = res.sessionId;
    }
    if (res?.state) {
      applyStateSnapshot(res.state);
    }
    await scrollToBottom();
  } catch (error) {
    composerError.value = error instanceof Error ? error.message : "发送消息失败";
  } finally {
    sendingPrompt.value = false;
  }
}

async function stopCurrentSession() {
  if (!activeSessionId.value) return;
  try {
    const res = await callDsh("cancelSession", { sessionId: activeSessionId.value });
    if (res?.state) applyStateSnapshot(res.state);
  } catch (error) {
    composerError.value = error instanceof Error ? error.message : "停止生成失败";
  }
}

function useQuickPrompt(text: string) {
  promptDraft.value = text;
  composerTextareaRef.value?.focus();
}

function handleComposerKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && isCurrentRunning.value) {
    event.preventDefault();
    void stopCurrentSession();
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing && event.keyCode !== 229) {
    event.preventDefault();
    void submitPrompt();
  }
}

function handleGlobalKeydown(event: KeyboardEvent) {
  if (!isDshModule.value || appMode.value !== "harness") return;
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "n") {
    event.preventDefault();
    void createNewSession();
  }
}

function toggleSearch() {
  searchExpanded.value = !searchExpanded.value;
  if (!searchExpanded.value) searchQuery.value = "";
}

async function handleSiteSelectChange(nextSite: SiteId) {
  currentSiteId.value = nextSite;
  selectSite(nextSite);
  await refreshAccountModels();
}

async function refreshAccountModels() {
  if (refreshingModels.value || !envInfo.installed) return;
  refreshingModels.value = true;
  try {
    const res = await callDsh("refresh", { siteId: currentSiteId.value });
    if (res?.state) applyStateSnapshot(res.state);
    ElMessage.success("已同步最新站点账号模型");
  } catch (error) {
    ElMessage.error(error instanceof Error ? error.message : "刷新模型失败");
  } finally {
    refreshingModels.value = false;
  }
}

function handleViewportScroll() {
  const el = chatViewportRef.value;
  if (!el) return;
  followBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 56;
}

async function scrollToBottom() {
  await nextTick();
  const el = chatViewportRef.value;
  if (el) el.scrollTop = el.scrollHeight;
}

function formatRelativeTime(timestamp: number) {
  if (!timestamp) return "";
  const diffSec = Math.max(0, Math.floor((Date.now() - timestamp) / 1000));
  if (diffSec < 60) return "刚刚";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}分钟前`;
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) return `${diffHour}小时前`;
  const date = new Date(timestamp);
  return `${date.getMonth() + 1}/${date.getDate()}`;
}

function summarizeToolArgs(raw: string) {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  try {
    const parsed = JSON.parse(trimmed);
    if (parsed && typeof parsed === "object") {
      const firstVal = Object.values(parsed).find(v => typeof v === "string" && v.trim());
      if (typeof firstVal === "string") return firstVal.slice(0, 60);
    }
  } catch {}
  return trimmed.replace(/\s+/g, " ").slice(0, 60);
}

function formatJsonSafe(raw: string) {
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

async function copyText(text: string) {
  try {
    await writeClipboardText(text);
    ElMessage.success("已复制到剪贴板");
  } catch {
    ElMessage.error("复制失败");
  }
}

function normalizeModule(raw: unknown): HostModule | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const id = typeof record.id === "string" && record.id.trim()
    ? record.id.trim()
    : typeof record.name === "string" && record.name.trim()
    ? record.name.trim()
    : "";
  if (!id) return null;
  const label = typeof record.label === "string" && record.label.trim()
    ? record.label.trim()
    : typeof record.displayName === "string" && record.displayName.trim()
    ? record.displayName.trim()
    : id;
  return { id, label, enabled: record.enabled === true };
}

async function safeGoHome() {
  if (pageLifetime.signal.aborted) return;
  if (props.embeddedName) return void emit("exit");
  if (navigatingHome) return;
  navigatingHome = true;
  moduleReady.value = false;
  await router.replace("/home").catch(() => {});
}

function changeHarness(harness: LocalHarness) {
  if (harness.module === moduleName.value) return;
  if (props.embeddedName) emit("changeHarness", harness.module);
  else void router.replace(`/module/${encodeURIComponent(harness.module)}`);
}

// 宿主传入的工作区目录作为 DSH 项目文件夹打开并选中；DSH 按路径去重，重复调用返回已有项目。
let openedProjectDirectory = "";
async function openProjectFolder() {
  const directory = props.projectDirectory;
  if (!directory || directory === openedProjectDirectory || !dshState.running) return;
  openedProjectDirectory = directory;
  try {
    const res = await callDsh("createWorkspace", { path: directory });
    if (res?.state) applyStateSnapshot(res.state);
    if (res?.workspace?.workspaceId && props.projectDirectory === directory) {
      selectWorkspaceById(res.workspace.workspaceId);
    }
  } catch (error) {
    openedProjectDirectory = "";
    ElMessage.error(error instanceof Error ? error.message : "打开工作区项目文件夹失败");
  }
}

async function verifyModule() {
  const targetName = moduleName.value;
  if (isPiModule.value) {
    if (!hostCapabilities.agent) {
      await safeGoHome();
      return;
    }
    moduleLabel.value = "Pi Coding Agent";
    moduleReady.value = true;
    return;
  }
  if (!canUseModules || !targetName) {
    await safeGoHome();
    return;
  }
  const requestId = ++verifyRequestId;
  try {
    const { data } = await axios.get<{ code?: number; data?: unknown }>("/api/modules/list", {
      headers: moduleHeaders,
      signal: pageLifetime.signal,
    });
    if (requestId !== verifyRequestId || pageLifetime.signal.aborted) return;
    const list = data?.code === 200 && Array.isArray(data.data)
      ? data.data.map(normalizeModule).filter((item): item is HostModule => item !== null)
      : [];
    const matched = list.find(item => item.id === targetName && item.enabled);
    if (!matched) {
      await safeGoHome();
      return;
    }
    moduleLabel.value = matched.label;
    moduleReady.value = true;
    if (isDshModule.value && !dshState.running && !startingEngine.value && !inspectingEnv.value) {
      await initializeDshEnvironment();
    }
  } catch {
    if (requestId === verifyRequestId && !pageLifetime.signal.aborted) {
      await safeGoHome();
    }
  }
}

async function pollDshState() {
  if (!isDshModule.value || !moduleReady.value || !envInfo.installed || startingEngine.value || inspectingEnv.value) {
    return;
  }
  try {
    const snapshot = await callDsh("state", {
      sessionId: activeSessionId.value,
      siteId: currentSiteId.value,
    });
    applyStateSnapshot(snapshot);
  } catch { /* 轮询暂时失败不打断用户当前输入 */ }
}

function handleModulesUpdated(event: Event) {
  const detail = (event as CustomEvent<{ name?: string; action?: string }>).detail;
  if (detail?.name === moduleName.value && (detail.action === "disable" || detail.action === "uninstall")) {
    void safeGoHome();
    return;
  }
  void verifyModule();
}

function handleVisibilityChange() {
  if (!document.hidden) void verifyModule();
}

function handleSiteChange() {
  const next = selectedSite();
  currentSiteId.value = next;
  moduleFrame.value?.contentWindow?.postMessage({ type: "coda:site-changed", siteId: next }, window.location.origin);
}

async function handleFrameMessage(event: MessageEvent) {
  if (!canUseModules || event.origin !== window.location.origin || !moduleFrame.value?.contentWindow) return;
  if (event.source !== moduleFrame.value.contentWindow) return;
  const payload = event.data;
  if (!payload || typeof payload !== "object") return;
  const message = payload as Record<string, unknown>;
  if (message.type === "coda:select-site" && (message.siteId === "coda" || message.siteId === "siteA" || message.siteId === "siteB")) {
    selectSite(message.siteId);
    return;
  }
  if (message.type === "coda:module-home" || message.action === "goHome") {
    await safeGoHome();
    return;
  }
  if (message.type === "coda:module-run" && typeof message.action === "string" && message.action.trim()) {
    const action = message.action.trim();
    const requestId = message.requestId;
    try {
      const { data } = await axios.post<{ code?: number; data?: unknown; message?: string }>(
        "/api/modules/run",
        { name: moduleName.value, action, input: message.input ?? {} },
        { headers: moduleHeaders, signal: pageLifetime.signal },
      );
      moduleFrame.value?.contentWindow?.postMessage(
        { type: "coda:module-run-result", requestId, ...data },
        window.location.origin,
      );
      if (action === "disable" || action === "uninstall") {
        await safeGoHome();
      }
    } catch (err) {
      if (axios.isAxiosError(err) && err.response?.status === 404) {
        await safeGoHome();
        return;
      }
      moduleFrame.value?.contentWindow?.postMessage(
        {
          type: "coda:module-run-result",
          requestId,
          code: axios.isAxiosError(err) ? (err.response?.status ?? 500) : 500,
          data: null,
          message: axios.isAxiosError<{ message?: string }>(err)
            ? err.response?.data?.message || err.message
            : err instanceof Error ? err.message : "模块调用失败",
        },
        window.location.origin,
      );
    }
  }
}

watch(() => [props.projectDirectory, dshState.running] as const, () => void openProjectFolder());

watch(moduleName, () => {
  navigatingHome = false;
  moduleReady.value = false;
  void verifyModule();
}, { immediate: true });

onMounted(() => {
  void refreshModuleAccount();
  window.addEventListener("coda:modules-updated", handleModulesUpdated);
  window.addEventListener("coda:cloud-site-changed", handleSiteChange);
  window.addEventListener("coda:account-authenticated", onAccountAuthenticated);
  window.addEventListener("coda:account-scope-changed", onAccountAuthenticated);
  window.addEventListener("coda:account-replaced", onAccountReplaced);
  window.addEventListener("coda:account-invalidated", onAccountInvalidated);
  window.addEventListener("coda:providers-updated", onProvidersUpdated);
  window.addEventListener("focus", handleVisibilityChange);
  window.addEventListener("message", handleFrameMessage);
  window.addEventListener("keydown", handleGlobalKeydown);
  document.addEventListener("visibilitychange", handleVisibilityChange);
  pollTimer = setInterval(() => {
    void pollDshState();
  }, 1200);
});

onUnmounted(() => {
  pageLifetime.abort();
  if (pollTimer) clearInterval(pollTimer);
  window.removeEventListener("coda:modules-updated", handleModulesUpdated);
  window.removeEventListener("coda:cloud-site-changed", handleSiteChange);
  window.removeEventListener("coda:account-authenticated", onAccountAuthenticated);
  window.removeEventListener("coda:account-scope-changed", onAccountAuthenticated);
  window.removeEventListener("coda:account-replaced", onAccountReplaced);
  window.removeEventListener("coda:account-invalidated", onAccountInvalidated);
  window.removeEventListener("coda:providers-updated", onProvidersUpdated);
  window.removeEventListener("focus", handleVisibilityChange);
  window.removeEventListener("message", handleFrameMessage);
  window.removeEventListener("keydown", handleGlobalKeydown);
  document.removeEventListener("visibilitychange", handleVisibilityChange);
});
</script>

<style lang="scss" scoped>
// macOS 窗口顶部留出拖动带；Work 层覆盖全局拖动条，模块页自带一条。
.modulePage {
  position: relative;
  box-sizing: border-box;
  width: 100%;
  height: 100dvh;
  padding-top: var(--windowInsetTop);
  overflow: hidden;
  background: var(--uiBgCanvas);
  color: var(--uiTextPrimary);

  // 嵌入工作区时让出与文件模式相同的共享顶栏空间；独立打开时布局不变。
  &.embedded { padding-top: var(--workspaceHeaderHeight, calc(64px + var(--windowInsetTop))); }

  .dshPage {
    --sidebarWidth: 272px;
    position: relative;
    display: flex;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: var(--uiBgCanvas);

    .sidebarBackdrop {
      display: none;
    }

    &.sidebarCollapsed {
      .dshSidebar {
        width: 0;
        min-width: 0;
        padding-inline: 0;
        border-inline-end-color: transparent;
        opacity: 0;
        pointer-events: none;
      }
    }

    @media (max-width: 860px) {
      .sidebarBackdrop {
        display: block;
        position: absolute;
        inset: 0;
        z-index: 25;
        background: var(--uiScrim);
      }

      .dshSidebar {
        position: absolute;
        inset-block: 0;
        inset-inline-start: 0;
        z-index: var(--uiZFloatingPanel);
        box-shadow: var(--uiShadowMenu);
      }
    }

    .exitHomeButton {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      height: 32px;
      padding: 0 14px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 500;
      cursor: pointer;
      white-space: nowrap;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

      &:hover {
        background: var(--uiFillStrong);
      }

      &:active {
        transform: scale(0.97);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
      }
    }

    .iconActionButton {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 32px;
      height: 32px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      flex-shrink: 0;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &.smallIcon {
        width: 28px;
        height: 28px;
      }

      &:hover:not(:disabled),
      &.activeControl {
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
        color: var(--uiTextPrimary);
      }

      &:disabled {
        color: var(--uiTextDisabled);
        cursor: not-allowed;
      }
    }

    .miniIconButton {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 24px;
      height: 24px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &.dangerMini:hover {
        background: var(--uiDangerTint);
        color: var(--uiDangerText);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiBrandTintStrong);
      }
    }

    .dshSidebar {
      width: var(--sidebarWidth);
      min-width: var(--sidebarWidth);
      height: 100%;
      display: flex;
      flex-direction: column;
      padding: var(--uiSpace12);
      background: var(--uiBgSurface);
      border-inline-end: 1px solid var(--uiBorderDefault);
      transition: width var(--uiDurationBase) var(--uiEaseStandard), min-width var(--uiDurationBase) var(--uiEaseStandard), padding var(--uiDurationBase) var(--uiEaseStandard), opacity var(--uiDurationFast) var(--uiEaseStandard);
      overflow: hidden;

      .sidebarTop {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
        margin-bottom: var(--uiSpace12);

        .sidebarTopActions {
          display: flex;
          align-items: center;
          gap: var(--uiSpace4);
        }
      }

      .sidebarPrimaryActions {
        margin-bottom: var(--uiSpace12);

        .newChatButton {
          width: 100%;
          height: 36px;
          padding: 0 14px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          font-weight: 500;
          display: flex;
          align-items: center;
          justify-content: space-between;
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

          .newChatMain {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace8);
          }

          .newChatShortcut {
            font-size: var(--uiFontLabel);
            color: var(--uiTextTertiary);
            font-weight: 400;
          }

          &:hover:not(:disabled) {
            background: var(--uiFillStrong);
          }

          &:active:not(:disabled) {
            transform: scale(0.98);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiBrandTintStrong);
          }

          &:disabled {
            opacity: 0.45;
            cursor: not-allowed;
          }
        }
      }

      .sidebarSectionHeader {
        display: flex;
        align-items: center;
        justify-content: space-between;
        height: 28px;
        padding: 0 var(--uiMenuItemPaddingX);
        margin-bottom: var(--uiSpace4);

        .sectionTitle {
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          font-weight: 500;
          color: var(--uiTextTertiary);
        }

        .sectionTools {
          display: flex;
          align-items: center;
          gap: var(--uiSpace2);
        }
      }

      .sidebarSearchBox {
        padding: 0 var(--uiSpace4) var(--uiSpace8);
      }

      .sidebarScroll {
        flex: 1;
        min-height: 0;
        overflow-y: auto;

        .sidebarLoadingState {
          display: flex;
          align-items: center;
          justify-content: center;
          gap: var(--uiSpace8);
          padding: var(--uiSpace24) var(--uiSpace12);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBodySm);
        }

        .workspaceTree {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace6);
          padding-bottom: var(--uiSpace12);

          .workspaceGroup {
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace2);

            .workspaceRow {
              display: flex;
              align-items: center;
              gap: var(--uiSpace6);
              min-height: 34px;
              padding: 4px var(--uiMenuItemPaddingX);
              border-radius: var(--uiRadiusMd);
              color: var(--uiTextPrimary);
              font-size: var(--uiFontBodySm);
              line-height: var(--uiLineBodySm);
              font-weight: 500;
              cursor: pointer;
              user-select: none;
              transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

              .workspaceChevron {
                display: inline-flex;
                align-items: center;
                justify-content: center;
                color: var(--uiTextTertiary);

                .chevronIcon {
                  transition: transform var(--uiDurationFast) var(--uiEaseStandard);

                  &.expanded {
                    transform: rotate(90deg);
                  }
                }
              }

              .workspaceFolderIcon {
                flex-shrink: 0;
                color: var(--uiTextSecondary);
              }

              .workspaceTitle {
                flex: 1;
                min-width: 0;
                overflow: hidden;
                text-overflow: ellipsis;
                white-space: nowrap;
              }

              .rowHoverActions {
                display: none;
                align-items: center;
                gap: var(--uiSpace2);
              }

              &:hover,
              &:focus-visible {
                outline: none;
                background: var(--uiFillDefault);

                .rowHoverActions {
                  display: inline-flex;
                }
              }

              &.selectedWorkspace {
                background: var(--uiFillSubtle);

                .workspaceFolderIcon {
                  color: var(--uiBrand);
                }
              }
            }

            .workspaceSessions {
              display: flex;
              flex-direction: column;
              gap: var(--uiSpace2);
              padding-inline-start: var(--uiSpace16);

              .sessionRow {
                display: flex;
                align-items: center;
                gap: var(--uiSpace8);
                min-height: 32px;
                padding: 4px var(--uiMenuItemPaddingX);
                border-radius: var(--uiRadiusMd);
                color: var(--uiTextSecondary);
                font-size: var(--uiFontBodySm);
                line-height: var(--uiLineBodySm);
                cursor: pointer;
                transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

                .sessionLeading {
                  display: inline-flex;
                  align-items: center;
                  justify-content: center;
                  width: 14px;
                  height: 14px;
                  flex-shrink: 0;

                  .runningDot {
                    width: 8px;
                    height: 8px;
                    border-radius: var(--uiRadiusFull);
                    background: var(--uiBrand);
                  }

                  .pinIcon {
                    color: var(--uiBrandText);
                  }

                  .chatIcon {
                    color: var(--uiTextTertiary);
                  }
                }

                .sessionTitleText {
                  flex: 1;
                  min-width: 0;
                  overflow: hidden;
                  text-overflow: ellipsis;
                  white-space: nowrap;
                }

                .sessionTimeText {
                  font-size: var(--uiFontCaption);
                  line-height: var(--uiLineCaption);
                  color: var(--uiTextTertiary);
                  flex-shrink: 0;
                  font-variant-numeric: tabular-nums;
                }

                .rowHoverActions {
                  display: none;
                  align-items: center;
                  gap: var(--uiSpace2);
                }

                &:hover,
                &:focus-visible {
                  outline: none;
                  background: var(--uiFillDefault);
                  color: var(--uiTextPrimary);

                  .sessionTimeText {
                    display: none;
                  }

                  .rowHoverActions {
                    display: inline-flex;
                  }
                }

                &.activeSession {
                  background: var(--uiFillDefault);
                  color: var(--uiTextPrimary);
                  font-weight: 500;

                  .chatIcon {
                    color: var(--uiBrandText);
                  }
                }
              }

              .emptySessionAdd {
                display: inline-flex;
                align-items: center;
                gap: var(--uiSpace6);
                height: 28px;
                padding: 0 var(--uiMenuItemPaddingX);
                border: 0;
                border-radius: var(--uiRadiusMd);
                background: transparent;
                color: var(--uiTextTertiary);
                font-size: var(--uiFontLabel);
                cursor: pointer;

                &:hover {
                  background: var(--uiFillSubtle);
                  color: var(--uiTextSecondary);
                }
              }
            }

            &.ungroupedGroup {
              margin-top: var(--uiSpace8);
              padding-top: var(--uiSpace8);
              border-top: 1px solid var(--uiBorderSubtle);

              .ungroupedLabel {
                padding: 0 var(--uiMenuItemPaddingX) var(--uiSpace4);
                font-size: var(--uiFontCaption);
                color: var(--uiTextTertiary);
              }

              .workspaceSessions {
                padding-inline-start: 0;
              }
            }
          }
        }

        .sidebarEmptyBox {
          display: flex;
          flex-direction: column;
          align-items: center;
          text-align: center;
          gap: var(--uiSpace8);
          padding: var(--uiSpace32) var(--uiSpace12);
          color: var(--uiTextSecondary);

          .emptyFolderIcon {
            color: var(--uiTextTertiary);
          }

          .emptyText {
            margin: 0;
            font-size: var(--uiFontBodySm);
          }

          .emptyActions {
            display: flex;
            flex-wrap: wrap;
            justify-content: center;
            gap: var(--uiSpace6);
            margin-top: var(--uiSpace4);
          }
        }
      }

      .sidebarFooter {
        padding-top: var(--uiSpace8);
        border-top: 1px solid var(--uiBorderSubtle);

        .envFooterButton {
          width: 100%;
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          padding: var(--uiSpace8) var(--uiMenuItemPaddingX);
          border: 0;
          border-radius: var(--uiRadiusMd);
          background: var(--uiFillSubtle);
          color: var(--uiTextPrimary);
          cursor: pointer;
          text-align: left;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

          .envFooterMeta {
            flex: 1;
            min-width: 0;
            display: flex;
            flex-direction: column;

            .envFooterTitle {
              font-size: var(--uiFontLabel);
              line-height: var(--uiLineLabel);
              font-weight: 600;
              overflow: hidden;
              text-overflow: ellipsis;
              white-space: nowrap;
            }

            .envFooterSub {
              font-size: var(--uiFontCaption);
              line-height: var(--uiLineCaption);
              color: var(--uiTextTertiary);
            }
          }

          .envSettingsIcon {
            color: var(--uiTextSecondary);
            flex-shrink: 0;
          }

          &:hover {
            background: var(--uiFillDefault);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiBrandTintStrong);
          }
        }
      }
    }

    .statusDot {
      width: 8px;
      height: 8px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextTertiary);
      flex-shrink: 0;

      &.online {
        background: var(--uiSuccessIcon);
      }

      &.warning {
        background: var(--uiWarningIcon);
      }
    }

    .dshMain {
      flex: 1;
      min-width: 0;
      height: 100%;
      display: flex;
      flex-direction: column;
      background: var(--uiBgCanvas);

      .conversationHeader {
        height: 52px;
        flex-shrink: 0;
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace12);
        padding: 0 var(--uiSpace20);
        border-bottom: 1px solid var(--uiBorderSubtle);
        background: var(--uiBgCanvas);

        .headerLeft {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          min-width: 0;
          flex: 1;
          overflow: hidden;

          .headerSessionMeta {
            display: flex;
            align-items: center;
            gap: var(--uiSpace8);
            min-width: 0;
            overflow: hidden;

            .headerSessionTitle {
              display: inline-flex;
              align-items: center;
              gap: var(--uiSpace6);
              max-width: 280px;
              min-width: 0;
              height: 30px;
              padding: 0 var(--uiSpace8);
              border: 0;
              border-radius: var(--uiRadiusSm);
              background: transparent;
              color: var(--uiTextPrimary);
              font-size: var(--uiFontTitleSm);
              line-height: var(--uiLineTitleSm);
              font-weight: 600;
              white-space: nowrap;
              cursor: pointer;

              .titleText {
                overflow: hidden;
                text-overflow: ellipsis;
                white-space: nowrap;
              }

              .titleEditHint {
                opacity: 0;
                color: var(--uiTextTertiary);
                transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
              }

              &:hover {
                background: var(--uiFillSubtle);

                .titleEditHint {
                  opacity: 1;
                }
              }

              &.staticTitle {
                cursor: default;

                &:hover {
                  background: transparent;
                }
              }
            }

            .workspacePill {
              display: inline-flex;
              align-items: center;
              gap: var(--uiSpace6);
              height: 28px;
              padding: 0 10px;
              border: 0;
              border-radius: var(--uiRadiusFull);
              background: var(--uiFillDefault);
              color: var(--uiTextSecondary);
              font-size: var(--uiFontLabel);
              line-height: var(--uiLineLabel);
              font-weight: 500;
              cursor: pointer;
              transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

              .workspacePillText {
                max-width: 180px;
                overflow: hidden;
                text-overflow: ellipsis;
                white-space: nowrap;
              }

              &:hover {
                background: var(--uiFillStrong);
                color: var(--uiTextPrimary);
              }
            }
          }
        }

        .headerRight {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          flex-shrink: 0;

          .statusBanner {
            display: inline-flex;
            align-items: center;
            gap: var(--uiSpace6);
            height: 28px;
            padding: 0 10px;
            border-radius: var(--uiRadiusFull);
            font-size: var(--uiFontLabel);

            &.warningBanner {
              background: var(--uiWarningTint);
              color: var(--uiWarningText);
            }

            .inlineActionBtn {
              border: 0;
              background: transparent;
              color: inherit;
              font-weight: 600;
              text-decoration: underline;
              cursor: pointer;
              padding: 0;
            }
          }
        }
      }

      .conversationViewport {
        flex: 1;
        min-height: 0;
        overflow-y: auto;
        overscroll-behavior: contain;
        padding: var(--uiSpace24) var(--uiSpace24) var(--uiSpace16);
        display: flex;
        flex-direction: column;

        .heroStage {
          flex: 1;
          display: flex;
          align-items: center;
          justify-content: center;
          padding: var(--uiSpace20) 0;

          .heroCard {
            width: 100%;
            max-width: 680px;
            display: flex;
            flex-direction: column;
            align-items: center;
            text-align: center;
            gap: var(--uiSpace16);

            .heroTitle {
              margin: 0;
              font-size: var(--uiFontHeading);
              line-height: var(--uiLineHeading);
              font-weight: 600;
              color: var(--uiTextPrimary);
            }

            .heroWorkspaceBar {
              width: 100%;
              max-width: 540px;
              padding: var(--uiSpace16);
              border-radius: var(--uiRadiusMd);
              background: var(--uiBgSurface);
              box-shadow: var(--uiShadowNode);
              display: flex;
              flex-direction: column;
              align-items: flex-start;
              gap: var(--uiSpace8);
              text-align: left;

              .heroWorkspaceLabel {
                font-size: var(--uiFontLabel);
                line-height: var(--uiLineLabel);
                color: var(--uiTextTertiary);
                font-weight: 500;
              }

              .heroWorkspaceControls {
                width: 100%;
                display: flex;
                align-items: center;
                gap: var(--uiSpace8);

                .heroWorkspaceSelect {
                  flex: 1;
                  min-width: 0;
                }
              }
            }

            .heroQuickPrompts {
              width: 100%;
              display: grid;
              grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
              gap: var(--uiSpace12);
              margin-top: var(--uiSpace4);

              .quickPromptChip {
                display: flex;
                align-items: flex-start;
                gap: var(--uiSpace8);
                padding: var(--uiSpace12) var(--uiSpace16);
                border: 0;
                border-radius: var(--uiRadiusMd);
                background: var(--uiBgSurface);
                box-shadow: var(--uiShadowNode);
                color: var(--uiTextPrimary);
                text-align: left;
                cursor: pointer;
                transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

                .chipIcon {
                  color: var(--uiBrand);
                  flex-shrink: 0;
                  margin-top: 2px;
                }

                .chipContent {
                  display: flex;
                  flex-direction: column;
                  gap: var(--uiSpace4);
                  min-width: 0;

                  .chipTitle {
                    font-size: var(--uiFontBodySm);
                    line-height: var(--uiLineBodySm);
                    font-weight: 600;
                  }

                  .chipDesc {
                    font-size: var(--uiFontLabel);
                    line-height: var(--uiLineLabel);
                    color: var(--uiTextSecondary);
                  }
                }

                &:hover {
                  background: var(--uiFillSubtle);
                }

                &:active {
                  transform: scale(0.98);
                }
              }
            }
          }
        }

        .transcriptContainer {
          width: 100%;
          max-width: 820px;
          margin: 0 auto;
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace20);

          .turnArticle {
            display: flex;
            flex-direction: column;
            min-width: 0;

            &.userTurn {
              align-items: flex-end;

              .userBubble {
                max-width: min(78%, 620px);
                padding: 10px 14px;
                border-radius: var(--uiRadiusMd);
                background: var(--uiFillDefault);
                color: var(--uiTextPrimary);
                font-size: var(--uiFontBody);
                line-height: var(--uiLineBody);

                .userText {
                  white-space: pre-wrap;
                  overflow-wrap: anywhere;
                }
              }
            }

            &.assistantTurn {
              align-items: stretch;

              .assistantBody {
                display: flex;
                flex-direction: column;
                gap: var(--uiSpace8);
                min-width: 0;

                .processStep {
                  border-radius: var(--uiRadiusMd);
                  background: var(--uiFillSubtle);
                  overflow: hidden;

                  .processSummary {
                    display: flex;
                    align-items: center;
                    gap: var(--uiSpace6);
                    min-height: 32px;
                    padding: 4px var(--uiSpace12);
                    color: var(--uiTextSecondary);
                    font-size: var(--uiFontBodySm);
                    line-height: var(--uiLineBodySm);
                    cursor: pointer;
                    user-select: none;
                    list-style: none;

                    &::-webkit-details-marker {
                      display: none;
                    }

                    .stepChevron {
                      flex-shrink: 0;
                      color: var(--uiTextTertiary);
                      transition: transform var(--uiDurationFast) var(--uiEaseStandard);
                    }

                    .stepIcon {
                      flex-shrink: 0;
                      color: var(--uiTextSecondary);

                      &.successIcon {
                        color: var(--uiSuccessIcon);
                      }

                      &.errorIcon {
                        color: var(--uiDangerIcon);
                      }
                    }

                    .stepToolName {
                      font-family: var(--uiFontMono);
                      font-size: var(--uiFontLabel);
                      font-weight: 600;
                      color: var(--uiTextPrimary);
                    }

                    .stepArgsPreview {
                      flex: 1;
                      min-width: 0;
                      overflow: hidden;
                      text-overflow: ellipsis;
                      white-space: nowrap;
                      font-family: var(--uiFontMono);
                      font-size: var(--uiFontLabel);
                      color: var(--uiTextTertiary);
                    }

                    .stepStatusTag {
                      margin-inline-start: auto;
                      padding: 1px 8px;
                      border-radius: var(--uiRadiusFull);
                      font-size: var(--uiFontCaption);
                      line-height: var(--uiLineCaption);
                      background: var(--uiFillDefault);
                      color: var(--uiTextSecondary);

                      &.completed {
                        background: var(--uiSuccessTint);
                        color: var(--uiSuccessText);
                      }

                      &.error {
                        background: var(--uiDangerTint);
                        color: var(--uiDangerText);
                      }
                    }

                    &:hover {
                      background: var(--uiFillDefault);
                    }
                  }

                  &[open] > .processSummary .stepChevron {
                    transform: rotate(90deg);
                  }

                  .processContent {
                    padding: var(--uiSpace8) var(--uiSpace12) var(--uiSpace12);
                    font-size: var(--uiFontBodySm);
                    color: var(--uiTextSecondary);

                    &.toolDetails {
                      display: flex;
                      flex-direction: column;
                      gap: var(--uiSpace8);

                      .toolCodeBlock {
                        border-radius: var(--uiRadiusSm);
                        background: var(--uiBgSurface);
                        padding: var(--uiSpace8) var(--uiSpace12);

                        .toolCodeHeader {
                          font-size: var(--uiFontCaption);
                          color: var(--uiTextTertiary);
                          margin-bottom: var(--uiSpace4);
                        }

                        .toolCodePre {
                          margin: 0;
                          max-height: 240px;
                          overflow: auto;
                          font-family: var(--uiFontMono);
                          font-size: var(--uiFontLabel);
                          line-height: 18px;
                          color: var(--uiTextPrimary);
                          white-space: pre-wrap;
                          overflow-wrap: anywhere;
                        }
                      }
                    }
                  }
                }

                .assistantMarkdownWrap {
                  padding: var(--uiSpace4) 2px;
                  color: var(--uiTextPrimary);
                  font-size: var(--uiFontBody);
                  line-height: var(--uiLineBody);
                }

                .streamingIndicator {
                  display: inline-flex;
                  align-items: center;
                  gap: var(--uiSpace8);
                  padding: var(--uiSpace8) var(--uiSpace4);
                  color: var(--uiTextSecondary);
                  font-size: var(--uiFontBodySm);
                }

                .turnErrorAlert {
                  display: flex;
                  align-items: center;
                  gap: var(--uiSpace8);
                  padding: var(--uiSpace8) var(--uiSpace12);
                  border-radius: var(--uiRadiusMd);
                  background: var(--uiDangerTint);
                  color: var(--uiDangerText);
                  font-size: var(--uiFontBodySm);

                  .alertIcon {
                    color: var(--uiDangerIcon);
                    flex-shrink: 0;
                  }
                }

                .turnFooter {
                  display: flex;
                  align-items: center;
                  justify-content: space-between;
                  gap: var(--uiSpace8);
                  margin-top: var(--uiSpace4);
                  color: var(--uiTextTertiary);
                  font-size: var(--uiFontCaption);

                  .turnMetaInfo {
                    display: flex;
                    align-items: center;
                    flex-wrap: wrap;
                    gap: var(--uiSpace8);

                    .tabularNums {
                      font-variant-numeric: tabular-nums;
                    }

                    .interruptedTag {
                      padding: 1px 6px;
                      border-radius: var(--uiRadiusFull);
                      background: var(--uiWarningTint);
                      color: var(--uiWarningText);
                    }
                  }
                }
              }
            }
          }
        }
      }

      .composerDock {
        flex-shrink: 0;
        padding: var(--uiSpace8) var(--uiSpace24) var(--uiSpace20);

        .composerContainer {
          width: 100%;
          max-width: 820px;
          margin: 0 auto;
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace8);

          .composerErrorBanner {
            display: flex;
            align-items: center;
            gap: var(--uiSpace8);
            padding: var(--uiSpace8) var(--uiSpace12);
            border-radius: var(--uiRadiusMd);
            background: var(--uiDangerTint);
            color: var(--uiDangerText);
            font-size: var(--uiFontBodySm);

            .alertIcon {
              color: var(--uiDangerIcon);
              flex-shrink: 0;
            }

            .errorMessageText {
              flex: 1;
              min-width: 0;
            }
          }

          .composerSurface {
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace8);
            padding: var(--uiSpace12) var(--uiSpace16) var(--uiSpace12);
            border-radius: var(--uiRadiusLg);
            background: var(--uiBgElevated);
            box-shadow: var(--uiShadowFloat);
            transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

            .composerTextarea {
              width: 100%;
              min-height: 64px;
              max-height: 200px;
              padding: 0;
              border: 0;
              outline: 0;
              resize: none;
              background: transparent;
              color: var(--uiTextPrimary);
              caret-color: var(--uiBrand);
              font-family: var(--uiFontSans);
              font-size: var(--uiFontBody);
              line-height: var(--uiLineBody);

              &::placeholder {
                color: var(--uiTextTertiary);
              }
            }

            .composerToolbar {
              display: flex;
              align-items: center;
              justify-content: space-between;
              gap: var(--uiSpace8);
              flex-wrap: wrap;

              .composerLeftControls {
                display: flex;
                align-items: center;
                flex-wrap: wrap;
                gap: var(--uiSpace8);
                min-width: 0;

                .modelSelectControl {
                  width: 220px;

                  :deep(.selectTrigger) {
                    min-height: 28px;
                    padding: 0 10px;
                    gap: var(--uiSpace6);
                    border-radius: var(--uiRadiusFull);
                  }

                  :deep(.selectPrefix) {
                    display: inline-flex;
                    align-items: center;
                    flex-shrink: 0;
                  }
                }

                .effortSelectControl {
                  width: 112px;

                  :deep(.selectTrigger) {
                    min-height: 28px;
                    padding: 0 10px;
                    gap: var(--uiSpace6);
                    border-radius: var(--uiRadiusFull);
                  }
                }

                .cwdChipButton {
                  display: inline-flex;
                  align-items: center;
                  gap: var(--uiSpace6);
                  height: 28px;
                  padding: 0 10px;
                  border: 0;
                  border-radius: var(--uiRadiusFull);
                  background: var(--uiFillDefault);
                  color: var(--uiTextSecondary);
                  font-size: var(--uiFontLabel);
                  cursor: pointer;

                  span {
                    max-width: 160px;
                    overflow: hidden;
                    text-overflow: ellipsis;
                    white-space: nowrap;
                  }

                  &:hover {
                    background: var(--uiFillStrong);
                    color: var(--uiTextPrimary);
                  }

                  &.loginChipButton {
                    background: var(--uiBrandTint);
                    color: var(--uiBrandText);
                    font-weight: 500;

                    &:hover {
                      background: var(--uiBrandTintStrong);
                    }
                  }
                }
              }

              .composerRightControls {
                display: flex;
                align-items: center;
                gap: var(--uiSpace8);
                margin-inline-start: auto;

                .sendRoundButton,
                .stopRoundButton {
                  width: 32px;
                  height: 32px;
                  padding: 0;
                  border: 0;
                  border-radius: var(--uiRadiusFull);
                  display: inline-flex;
                  align-items: center;
                  justify-content: center;
                  cursor: pointer;
                  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);
                }

                .sendRoundButton {
                  background: var(--uiBrandFill);
                  color: #FFFFFF;

                  &:hover:not(:disabled) {
                    background: var(--uiBrandFillHover);
                  }

                  &:active:not(:disabled) {
                    background: var(--uiBrandFillPressed);
                    transform: scale(0.96);
                  }

                  &:disabled {
                    opacity: 0.4;
                    cursor: not-allowed;
                  }
                }

                .stopRoundButton {
                  background: var(--uiDangerTint);
                  color: var(--uiDangerText);

                  &:hover {
                    background: var(--uiDangerTintHover);
                  }
                }
              }
            }
          }
        }
      }
    }
  }

  .moduleToolbar {
    display: flex;
    align-items: center;
    padding: 8px 14px;
    box-sizing: border-box;
    height: 52px;
    gap: 8px;

    .homeButton.actionButton {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      height: 36px;
      padding: 0 14px;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiMaterialGlass);
      -webkit-backdrop-filter: blur(16px) saturate(140%);
      backdrop-filter: blur(16px) saturate(140%);
      box-shadow: var(--uiShadowFloat);
      color: var(--uiTextPrimary);
      font-weight: 500;
    }
  }

  .moduleFrame {
    display: block;
    width: 100%;
    height: calc(100% - 52px);
    border: 0;
    background: var(--uiBgCanvas);
  }
}

.dshDialogBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);

  .envInfoCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    padding: var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .envInfoRow {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);

      .envInfoLabel {
        font-size: var(--uiFontBodySm);
        color: var(--uiTextSecondary);
        flex-shrink: 0;
      }

      .envInfoValue {
        font-size: var(--uiFontBodySm);
        color: var(--uiTextPrimary);
        font-weight: 500;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;

        &.monoValue {
          font-family: var(--uiFontMono);
          font-size: var(--uiFontLabel);
        }
      }

      .siteSwitchInline {
        display: flex;
        align-items: center;
        flex-wrap: wrap;
        gap: var(--uiSpace6);

        .siteSelectControl {
          width: 150px;
        }
      }
    }

    .envBadge {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      padding: 2px 10px;
      border-radius: var(--uiRadiusFull);
      font-size: var(--uiFontLabel);
      font-weight: 500;

      &.successBadge {
        background: var(--uiSuccessTint);
        color: var(--uiSuccessText);
      }

      &.infoBadge {
        background: var(--uiInfoTint);
        color: var(--uiInfoText);
      }
    }
  }

  .warningCallout {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace12);
    padding: var(--uiSpace12) var(--uiSpace16);
    border-radius: var(--uiRadiusMd);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);

    .calloutIcon {
      color: var(--uiWarningIcon);
      flex-shrink: 0;
      margin-top: 2px;
    }

    .calloutBody {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);

      .calloutTitle {
        font-size: var(--uiFontBodySm);
        font-weight: 600;
      }

      .calloutDesc {
        font-size: var(--uiFontLabel);
        line-height: var(--uiLineLabel);
      }
    }
  }

  .setupSection {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .setupSectionTitle {
      font-size: var(--uiFontBodySm);
      font-weight: 600;
      color: var(--uiTextPrimary);
    }

    .commandBox {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);

      .commandCode {
        font-family: var(--uiFontMono);
        font-size: var(--uiFontLabel);
        color: var(--uiTextPrimary);
        user-select: all;
      }
    }

    .locateInputRow {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);

      .locateInput { flex: 1; min-width: 180px; }
    }

    .locateErrorBox {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      padding: var(--uiSpace8) var(--uiSpace12);
      border-radius: var(--uiRadiusSm);
      background: var(--uiDangerTint);
      color: var(--uiDangerText);
      font-size: var(--uiFontLabel);
    }
  }
}

.spinIcon {
  animation: dshSpin 1s linear infinite;
}

@keyframes dshSpin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}
</style>

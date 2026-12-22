<template>
  <aside class="leftRail" :class="{ isDraggingProject: Boolean(draggingDirectory) }" aria-label="工程与会话导航">
    <header
      class="railHeader electrobun-webkit-app-region-drag"
      :class="{ reserveLeft: reserveLeft && !showCollapseButton }">
      <button
        v-if="showCollapseButton"
        type="button"
        class="railIconBtn"
        aria-label="收起左栏"
        :title="withShortcut('收起左栏', 'toggleSidebar')"
        @click="emit('collapse')">
        <icon-layout-sidebar :size="16" aria-hidden="true" />
      </button>
      <div ref="brandRef" class="railBrand" title="Coda Harness">
        <component :is="harnessMark" v-if="harnessMark" :size="18" />
        <svg v-else class="harnessMarkFallback" viewBox="0 0 24 24" aria-hidden="true">
          <rect class="markTile" x="1" y="1" width="22" height="22" rx="6.5" />
          <line class="markSlash" x1="6" y1="17.5" x2="9.25" y2="6.5" />
          <line class="markSlash" x1="10.25" y1="17.5" x2="13.5" y2="6.5" />
          <rect class="markCursor" x="14.25" y="14.25" width="4.75" height="4.25" rx="1.4" />
        </svg>
        <span
          ref="titleRef"
          class="railTitle brandTitle"
          :class="{ iconOnlyHidden: titleCollapsed }"
          :aria-hidden="titleCollapsed || undefined">
          Harness
        </span>
      </div>
      <div class="headerBtns">
        <button
          type="button"
          class="railIconBtn"
          aria-label="全局快速搜索"
          :title="withShortcut('搜索会话、文件、工程与命令', 'harness.search')"
          @click="emit('openSearch')">
          <icon-search :size="15" aria-hidden="true" />
        </button>
        <button
          type="button"
          class="railIconBtn"
          :disabled="loadingSessions"
          aria-label="刷新会话列表"
          :title="withShortcut('刷新会话列表', 'harness.refreshSessions')"
          @click="emit('refreshSessions')">
          <icon-refresh :size="15" :class="{ spin: loadingSessions }" aria-hidden="true" />
        </button>
      </div>
    </header>

    <!-- 新建对话做成与下方工程行同一网格的行按钮（图标列、文字左缘对齐），不再用整条高亮胶囊抢视线 -->
    <div class="railActionRow">
      <button
        type="button"
        class="newChatRow"
        :disabled="!currentDirectory || loadingSessions || switchingDirectory"
        :title="withShortcut('新建对话', 'new')"
        @click="emit('newChat')">
        <icon-message-plus :size="15" aria-hidden="true" />
        <span>新建对话</span>
      </button>
      <button
        type="button"
        class="openFolderIconBtn"
        :disabled="pickingDirectory"
        aria-label="打开项目文件夹"
        :title="withShortcut('打开项目文件夹', 'harness.pickDirectory')"
        @click="emit('pickDirectory')">
        <icon-folder-plus :size="15" aria-hidden="true" />
      </button>
    </div>

    <div ref="railScrollRef" class="railScroll projectSelect" :aria-busy="loadingSessions || switchingDirectory">
      <!-- 多工程置顶与拖拽排序 + 各工程独立折叠展开历史会话 -->
      <section class="treeGroup" aria-label="工程与会话">
        <p v-if="!projects.length" class="groupEmpty">
          暂无工程，点击上方打开项目文件夹图标选择本地目录。
        </p>

        <ul v-else ref="projectListRef" class="projectList">
          <li
            v-for="project in projects"
            :key="project.directory"
            :data-project-dir="project.directory"
            class="projectGroup"
            :class="{
              current: project.directory === currentDirectory,
              worktreeChild: worktreeProjects?.[project.directory]?.nested,
              pinnedBoundary: project.directory === lastPinnedDirectory,
              isDragging: draggingDirectory === project.directory,
              dropBefore: dropIndicator?.directory === project.directory && dropIndicator.position === 'before',
              dropAfter: dropIndicator?.directory === project.directory && dropIndicator.position === 'after',
            }">
            <div
              class="projectRow"
              :class="{
                current: project.directory === currentDirectory,
                draftOpen: project.directory === currentDirectory && isDraftOpen,
                pinned: isProjectPinned(project.directory),
                menuOpen: openMenuKey === projectMenuKey(project.directory),
              }"
              @contextmenu="openProjectContextMenu(project, $event)">
              <button
                type="button"
                class="projectMainBtn"
                :disabled="switchingDirectory"
                :aria-current="project.directory === currentDirectory && isDraftOpen ? 'true' : undefined"
                :aria-expanded="isProjectExpanded(project.directory)"
                :title="projectTitle(project)"
                @pointerdown="onProjectPointerDown(project.directory, $event)"
                @click="onClickProject(project.directory)">
                <icon-git-branch
                  v-if="worktreeProjects?.[project.directory]"
                  :size="16"
                  stroke="1.7"
                  class="projectIcon"
                  :class="{ current: project.directory === currentDirectory }"
                  aria-label="工作树工程" />
                <icon-folder-open
                  v-else-if="isProjectExpanded(project.directory)"
                  :size="16"
                  stroke="1.7"
                  class="projectIcon"
                  :class="{ current: project.directory === currentDirectory }"
                  aria-hidden="true" />
                <icon-folder
                  v-else
                  :size="16"
                  stroke="1.7"
                  class="projectIcon"
                  :class="{ current: project.directory === currentDirectory }"
                  aria-hidden="true" />
                <span class="projectName">{{ project.name }}</span>
              </button>
              <div class="projectTrailing" @click.stop>
                <span
                  v-if="isProjectCollapsedUnread(project.directory)"
                  class="projectUnreadDot"
                  role="img"
                  aria-label="有已完成尚未查看的对话"
                  title="有已完成尚未查看的对话" />
                <span v-if="isProjectPinned(project.directory)" class="projectPinWrap" title="已置顶">
                  <icon-pinned :size="12" class="projectPinMark" aria-label="已置顶" />
                </span>
                <button
                  v-if="!isGuidePreview"
                  type="button"
                  class="projectMenuBtn"
                  aria-haspopup="menu"
                  :aria-expanded="openMenuKey === projectMenuKey(project.directory) ? 'true' : 'false'"
                  :aria-label="`更多操作 ${project.name}`"
                  title="更多操作"
                  @click="openProjectButtonMenu(project, $event)">
                  <icon-dots-vertical :size="15" aria-hidden="true" />
                </button>
                <button
                  type="button"
                  class="projectNewChatBtn"
                  :disabled="switchingDirectory"
                  :aria-label="`在 ${project.name} 新建对话`"
                  title="新建对话"
                  @click="onNewChatInProject(project.directory)">
                  <icon-plus :size="14" stroke="1.9" aria-hidden="true" />
                </button>
              </div>
            </div>

            <!-- 每个工程下均可独立折叠展开会话；若当前激活会话在此工程中，折叠时固定保留当前会话 -->
            <div class="projectSessions">
              <div
                v-if="failedDirectories?.[project.directory]"
                class="sessionFold"
                :class="{ collapsed: !isProjectExpanded(project.directory) }"
                :aria-hidden="!isProjectExpanded(project.directory) || undefined">
                <div class="sessionFoldInner">
                  <div class="sessionsFailed" role="status">
                    <span>{{ isProjectLoading(project.directory) ? "正在重新读取会话…" : "会话列表读取失败" }}</span>
                    <button
                      v-if="!isProjectLoading(project.directory)"
                      type="button"
                      @click="emit('reloadProjectSessions', project.directory)">
                      重试
                    </button>
                  </div>
                </div>
              </div>
              <ul v-if="showProjectDraft(project.directory) || activeSessionsForProject(project.directory).length" class="sessionList">
                <li v-if="showProjectDraft(project.directory)" class="sessionDraftSlot">
                  <div class="sessionItem active">
                    <div class="sessionMain">
                      <span class="sessionTitle">{{ activeSessionName || "新对话" }}</span>
                    </div>
                    <div class="sessionTrailing">
                      <span class="sessionMeta">
                        <span class="sessionLive" role="img" aria-label="进行中">
                          <component :is="spinnerIcon" :size="12" />
                        </span>
                      </span>
                    </div>
                  </div>
                </li>
                <li
                  v-for="sess in visibleSessionsForProject(project.directory)"
                  :key="sessionMenuKey(project.directory, sess.file)"
                  class="sessionFold"
                  :class="{ collapsed: !isProjectExpanded(project.directory) && !isCollapsedSessionKept(project.directory, sess.file) }"
                  :aria-hidden="(!isProjectExpanded(project.directory) && !isCollapsedSessionKept(project.directory, sess.file)) || undefined">
                  <div class="sessionFoldInner">
                    <div class="sessionBlock">
                      <div
                        class="sessionItem"
                        :class="{
                          active: isProjectSessionActive(project.directory, sess.file),
                          unread: isProjectSessionUnread(project.directory, sess.file),
                          hasMenu: !isGuidePreview,
                          menuOpen: openMenuKey === sessionMenuKey(project.directory, sess.file),
                        }"
                        @contextmenu="openSessionContextMenu(project.directory, sess, $event)">
                        <button
                          type="button"
                          class="sessionMain"
                          :aria-current="isProjectSessionActive(project.directory, sess.file) ? 'true' : undefined"
                          :title="sess.name || '未命名对话'"
                          @click="emit('selectProjectSession', project.directory, sess.file)">
                          <img
                            v-if="sess.kernel === 'acp:agy'"
                            class="kernelLogo"
                            :src="antigravityLogo"
                            width="14"
                            height="14"
                            alt="Antigravity"
                            title="Antigravity (ACP)">
                          <img
                            v-else-if="sess.kernel === 'acp:dsh'"
                            class="kernelLogo"
                            :src="deepseekLogo"
                            width="14"
                            height="14"
                            alt="DeepSeek Harness"
                            title="DeepSeek Harness（本机）">
                          <img
                            v-else-if="sess.kernel === 'acp:codex'"
                            class="kernelLogo monochrome"
                            :src="codexLogo"
                            width="14"
                            height="14"
                            alt="Codex"
                            title="Codex（本机）">
                          <span
                            v-else-if="sess.kernel === 'tui:agy' || sess.kernel === 'tui:codex'"
                            class="kernelLogoWrap remote"
                            :class="{ connected: sess.remoteConnected }"
                            :title="remoteKernelLabel(sess)">
                            <img
                              class="kernelLogo"
                              :class="{ monochrome: sess.kernel === 'tui:codex' }"
                              :src="sess.kernel === 'tui:codex' ? codexLogo : antigravityLogo"
                              width="14"
                              height="14"
                              :alt="remoteKernelLabel(sess)">
                            <svg
                              class="remoteCloudBadge"
                              viewBox="-1 2 26 19"
                              fill="none"
                              aria-hidden="true">
                              <path
                                class="remoteCloudPath"
                                d="M6.657 18c-2.572 0 -4.657 -2.007 -4.657 -4.483c0 -2.475 2.085 -4.482 4.657 -4.482c.393 -1.762 1.794 -3.2 3.675 -3.773c1.88 -.572 3.956 -.193 5.444 1c1.488 1.19 2.162 3.007 1.77 4.769h.99c1.913 0 3.464 1.56 3.464 3.486c0 1.927 -1.551 3.487 -3.465 3.487h-11.878z"
                                stroke-width="2.5"
                                stroke-linecap="round"
                                stroke-linejoin="round" />
                            </svg>
                          </span>
                          <img
                            v-else-if="sess.kernel === 'tui:claudeCode'"
                            class="kernelLogo"
                            :src="claudeCodeLogo"
                            width="14"
                            height="14"
                            alt="Claude Code"
                            title="远程 Claude Code">
                          <span class="sessionTitle">{{ sess.name || "未命名对话" }}</span>
                        </button>
                        <div class="sessionTrailing" @click.stop>
                          <span class="sessionMeta">
                            <icon-pinned
                              v-if="isSessionPinned(project.directory, sess.file)"
                              :size="11"
                              class="sessionPinMark"
                              aria-label="已置顶" />
                            <span
                              v-if="isProjectSessionUnread(project.directory, sess.file)"
                              class="sessionUnreadDot"
                              role="img"
                              aria-label="已完成，尚未查看"
                              title="已完成，尚未查看" />
                            <span
                              v-if="hasSessionServices(project.directory, sess.file)"
                              class="sessionLive"
                              role="img"
                              aria-label="有后台进程在运行">
                              <terminalLiveIcon />
                            </span>
                            <span
                              v-else-if="isProjectSessionRunning(project.directory, sess.file)"
                              class="sessionLive"
                              role="img"
                              aria-label="进行中">
                              <component :is="spinnerIcon" :size="12" />
                            </span>
                            <span v-else-if="formatShortTime(sess.modified)" class="sessionTime tabularNums">
                              {{ formatShortTime(sess.modified) }}
                            </span>
                          </span>
                          <span v-if="!isGuidePreview" class="sessionActions">
                            <button
                              type="button"
                              class="miniIconBtn sessionArchiveBtn"
                              :disabled="isProjectSessionRunning(project.directory, sess.file)"
                              :aria-label="`归档对话 ${sess.name || '未命名对话'}`"
                              :title="isProjectSessionRunning(project.directory, sess.file) ? '对话正在进行中，无法归档' : '归档对话'"
                              @click="emit('archiveProjectSession', project.directory, sess.file, true)">
                              <icon-archive :size="14" aria-hidden="true" />
                            </button>
                            <button
                              type="button"
                              class="miniIconBtn sessionMenuBtn"
                              aria-haspopup="menu"
                              :aria-expanded="openMenuKey === sessionMenuKey(project.directory, sess.file) ? 'true' : 'false'"
                              :aria-label="`更多操作 ${sess.name || '未命名对话'}`"
                              title="更多操作"
                              @click="openSessionButtonMenu(project.directory, sess, $event)">
                              <icon-dots :size="14" aria-hidden="true" />
                            </button>
                          </span>
                        </div>
                      </div>

                      <!-- 若当前激活会话或父会话有子 Agent，直接内嵌展示 -->
                      <ul
                        v-if="project.directory === currentDirectory && subAgents.length && (sess.file === activeSessionFile || sess.file === parentFile)"
                        class="subAgentList"
                        aria-label="子 Agent 列表">
                        <li v-for="sub in subAgents" :key="sub.file">
                          <button
                            type="button"
                            class="subAgentBtn"
                            :class="{ active: sub.file === activeSessionFile }"
                            :title="subAgentTitle(sub)"
                            @click="emit('selectSession', sub.file)">
                            <span class="subStatusDot" :data-status="sub.status" aria-hidden="true" />
                            <span class="subAgentName">{{ sub.name }}</span>
                            <span v-if="sub.context === 'fork'" class="subForkTag">分叉</span>
                          </button>
                        </li>
                      </ul>
                    </div>
                  </div>
                </li>
                <li
                  v-if="hasFoldedMore(project.directory) || loadingMoreDirectories?.[project.directory] || canCollapseMore(project.directory)"
                  class="sessionFold sessionMoreRow"
                  :class="{ collapsed: !isProjectExpanded(project.directory) }"
                  :aria-hidden="!isProjectExpanded(project.directory) || undefined">
                  <div class="sessionFoldInner">
                    <button
                      v-if="loadingMoreDirectories?.[project.directory]"
                      type="button"
                      class="sessionMoreBtn loading"
                      disabled>
                      <component :is="spinnerIcon" :size="11" />
                      <span>正在读取更多会话…</span>
                    </button>
                    <button
                      v-else-if="hasFoldedMore(project.directory)"
                      type="button"
                      class="sessionMoreBtn"
                      @click="onExpandProjectMore(project.directory)">
                      <icon-chevron-down :size="12" aria-hidden="true" />
                      <span>{{ moreButtonLabel(project.directory) }}</span>
                    </button>
                    <button
                      v-else-if="canCollapseMore(project.directory)"
                      type="button"
                      class="sessionMoreBtn"
                      @click="onCollapseProjectMore(project.directory)">
                      <icon-chevron-up :size="12" aria-hidden="true" />
                      <span>收起更早会话</span>
                    </button>
                  </div>
                </li>
              </ul>
              <div
                v-else-if="!failedDirectories?.[project.directory] && (isProjectLoading(project.directory) || !archivedSessionsForProject(project.directory).length)"
                class="sessionFold"
                :class="{ collapsed: !isProjectExpanded(project.directory) }"
                :aria-hidden="!isProjectExpanded(project.directory) || undefined">
                <div class="sessionFoldInner">
                  <p v-if="isProjectLoading(project.directory)" class="sessionEmpty">
                    正在加载会话…
                  </p>
                  <button
                    v-else
                    type="button"
                    class="emptyNewChatBtn"
                    @click="onNewChatInProject(project.directory)">
                    <icon-plus :size="12" aria-hidden="true" />
                    <span>新建对话</span>
                  </button>
                </div>
              </div>

              <!-- 已归档会话：按工程收起在列表底部，仅在存在归档项时显示 -->
              <ul v-if="archivedSessionsForProject(project.directory).length" class="sessionList archivedSessionList">
                <li
                  class="sessionFold sessionMoreRow"
                  :class="{ collapsed: !isProjectExpanded(project.directory) }"
                  :aria-hidden="!isProjectExpanded(project.directory) || undefined">
                  <div class="sessionFoldInner">
                    <button
                      type="button"
                      class="sessionMoreBtn archivedToggleBtn"
                      :aria-expanded="isArchivedExpanded(project.directory)"
                      @click="toggleArchivedSection(project.directory)">
                      <component :is="isArchivedExpanded(project.directory) ? IconChevronDown : IconChevronRight" :size="12" aria-hidden="true" />
                      <icon-archive :size="12" aria-hidden="true" />
                      <span>已归档</span>
                      <span class="archivedCount tabularNums">{{ archivedSessionsForProject(project.directory).length }}</span>
                    </button>
                  </div>
                </li>
                <li
                  v-for="sess in archivedSessionsForProject(project.directory)"
                  :key="'archived:' + sessionMenuKey(project.directory, sess.file)"
                  class="sessionFold"
                  :class="{ collapsed: !(isProjectExpanded(project.directory) && isArchivedExpanded(project.directory)) && !isCollapsedSessionKept(project.directory, sess.file) }"
                  :aria-hidden="(!(isProjectExpanded(project.directory) && isArchivedExpanded(project.directory)) && !isCollapsedSessionKept(project.directory, sess.file)) || undefined">
                  <div class="sessionFoldInner">
                    <div class="sessionBlock">
                      <div
                        class="sessionItem isArchived"
                        :class="{
                          active: isProjectSessionActive(project.directory, sess.file),
                          hasMenu: !isGuidePreview,
                          menuOpen: openMenuKey === sessionMenuKey(project.directory, sess.file),
                        }"
                        @contextmenu="openSessionContextMenu(project.directory, sess, $event)">
                        <button
                          type="button"
                          class="sessionMain"
                          :aria-current="isProjectSessionActive(project.directory, sess.file) ? 'true' : undefined"
                          :title="`${sess.name || '未命名对话'}（已归档）`"
                          @click="emit('selectProjectSession', project.directory, sess.file)">
                          <img
                            v-if="sess.kernel === 'acp:agy'"
                            class="kernelLogo"
                            :src="antigravityLogo"
                            width="14"
                            height="14"
                            alt="Antigravity"
                            title="Antigravity (ACP)">
                          <img
                            v-else-if="sess.kernel === 'acp:dsh'"
                            class="kernelLogo"
                            :src="deepseekLogo"
                            width="14"
                            height="14"
                            alt="DeepSeek Harness"
                            title="DeepSeek Harness（本机）">
                          <img
                            v-else-if="sess.kernel === 'acp:codex'"
                            class="kernelLogo monochrome"
                            :src="codexLogo"
                            width="14"
                            height="14"
                            alt="Codex"
                            title="Codex（本机）">
                          <span
                            v-else-if="sess.kernel === 'tui:agy' || sess.kernel === 'tui:codex'"
                            class="kernelLogoWrap remote"
                            :class="{ connected: sess.remoteConnected }"
                            :title="remoteKernelLabel(sess)">
                            <img
                              class="kernelLogo"
                              :class="{ monochrome: sess.kernel === 'tui:codex' }"
                              :src="sess.kernel === 'tui:codex' ? codexLogo : antigravityLogo"
                              width="14"
                              height="14"
                              :alt="remoteKernelLabel(sess)">
                            <svg
                              class="remoteCloudBadge"
                              viewBox="-1 2 26 19"
                              fill="none"
                              aria-hidden="true">
                              <path
                                class="remoteCloudPath"
                                d="M6.657 18c-2.572 0 -4.657 -2.007 -4.657 -4.483c0 -2.475 2.085 -4.482 4.657 -4.482c.393 -1.762 1.794 -3.2 3.675 -3.773c1.88 -.572 3.956 -.193 5.444 1c1.488 1.19 2.162 3.007 1.77 4.769h.99c1.913 0 3.464 1.56 3.464 3.486c0 1.927 -1.551 3.487 -3.465 3.487h-11.878z"
                                stroke-width="2.5"
                                stroke-linecap="round"
                                stroke-linejoin="round" />
                            </svg>
                          </span>
                          <img
                            v-else-if="sess.kernel === 'tui:claudeCode'"
                            class="kernelLogo"
                            :src="claudeCodeLogo"
                            width="14"
                            height="14"
                            alt="Claude Code"
                            title="远程 Claude Code">
                          <icon-archive
                            v-else
                            :size="13"
                            class="archivedRowIcon"
                            aria-hidden="true" />
                          <span class="sessionTitle">{{ sess.name || "未命名对话" }}</span>
                        </button>
                        <div class="sessionTrailing" @click.stop>
                          <span class="sessionMeta">
                            <span v-if="formatShortTime(sess.modified)" class="sessionTime tabularNums">
                              {{ formatShortTime(sess.modified) }}
                            </span>
                          </span>
                          <span v-if="!isGuidePreview" class="sessionActions">
                            <button
                              type="button"
                              class="miniIconBtn sessionArchiveBtn"
                              :aria-label="`取消归档 ${sess.name || '未命名对话'}`"
                              title="取消归档"
                              @click="emit('archiveProjectSession', project.directory, sess.file, false)">
                              <icon-archive-off :size="14" aria-hidden="true" />
                            </button>
                            <button
                              type="button"
                              class="miniIconBtn sessionMenuBtn"
                              aria-haspopup="menu"
                              :aria-expanded="openMenuKey === sessionMenuKey(project.directory, sess.file) ? 'true' : 'false'"
                              :aria-label="`更多操作 ${sess.name || '未命名对话'}`"
                              title="更多操作"
                              @click="openSessionButtonMenu(project.directory, sess, $event)">
                              <icon-dots :size="14" aria-hidden="true" />
                            </button>
                          </span>
                        </div>
                      </div>

                      <ul
                        v-if="project.directory === currentDirectory && subAgents.length && (sess.file === activeSessionFile || sess.file === parentFile)"
                        class="subAgentList"
                        aria-label="子 Agent 列表">
                        <li v-for="sub in subAgents" :key="sub.file">
                          <button
                            type="button"
                            class="subAgentBtn"
                            :class="{ active: sub.file === activeSessionFile }"
                            :title="subAgentTitle(sub)"
                            @click="emit('selectSession', sub.file)">
                            <span class="subStatusDot" :data-status="sub.status" aria-hidden="true" />
                            <span class="subAgentName">{{ sub.name }}</span>
                            <span v-if="sub.context === 'fork'" class="subForkTag">分叉</span>
                          </button>
                        </li>
                      </ul>
                    </div>
                  </div>
                </li>
              </ul>
            </div>
          </li>
        </ul>
      </section>
    </div>

    <dropdownMenu
      ref="itemMenuRef"
      virtualTriggering
      :virtualRef="menuAnchor"
      :placement="menuPlacement"
      :offset="menuOffset"
      :menuLabel="menuLabel"
      @visibleChange="onItemMenuVisible"
      @command="onItemMenuCommand">
      <template #dropdown>
        <template v-if="menuTarget?.kind === 'project'">
          <dropdownItem command="newChat" :icon="IconMessagePlus">新建对话</dropdownItem>
          <dropdownItem
            command="togglePin"
            :icon="isProjectPinned(menuTarget.project.directory) ? IconPinnedOff : IconPinned">
            {{ isProjectPinned(menuTarget.project.directory) ? "取消置顶" : "置顶项目" }}
          </dropdownItem>
          <dropdownItem
            command="toggleFold"
            :icon="isProjectExpanded(menuTarget.project.directory) ? IconFolder : IconFolderOpen">
            {{ isProjectExpanded(menuTarget.project.directory) ? "折叠会话" : "展开会话" }}
          </dropdownItem>
          <dropdownItem
            v-if="worktreeProjects?.[menuTarget.project.directory]"
            command="archiveWorktree"
            :icon="IconArchive"
            divided>
            归档工作树…
          </dropdownItem>
          <dropdownItem
            v-if="canRemoveProject"
            command="removeProject"
            :icon="IconTrash"
            divided
            danger>
            移除项目
          </dropdownItem>
        </template>
        <template v-else-if="menuTarget?.kind === 'session'">
          <dropdownItem
            v-if="!menuTarget.session.archived"
            command="togglePin"
            :icon="isSessionPinned(menuTarget.directory, menuTarget.session.file) ? IconPinnedOff : IconPinned">
            {{ isSessionPinned(menuTarget.directory, menuTarget.session.file) ? "取消置顶" : "置顶对话" }}
          </dropdownItem>
          <dropdownItem
            v-if="isTuiMenuSession && !props.isGuidePreview"
            command="openTerminal"
            :icon="IconTerminal2">
            打开终端
          </dropdownItem>
          <dropdownItem
            v-if="isTuiMenuSession && menuTarget.session.remoteConnected && !props.isGuidePreview"
            command="closeTerminal"
            :icon="IconPlayerStop">
            仅结束终端
          </dropdownItem>
          <dropdownItem
            v-if="!isAcpKernel(menuTarget.session.kernel) && menuTarget.session.kernel !== 'tui:claudeCode' && menuTarget.session.kernel !== 'tui:agy' && menuTarget.session.kernel !== 'tui:codex'"
            command="rename"
            :icon="IconPencil">
            重命名
          </dropdownItem>
          <dropdownItem
            :command="menuTarget.session.archived ? 'unarchive' : 'archive'"
            :icon="menuTarget.session.archived ? IconArchiveOff : IconArchive"
            :disabled="!menuTarget.session.archived && isProjectSessionRunning(menuTarget.directory, menuTarget.session.file)">
            {{ menuTarget.session.archived ? "取消归档" : "归档对话" }}
          </dropdownItem>
          <dropdownItem
            v-if="canRemoveMenuSession"
            command="remove"
            :icon="IconTrash"
            divided
            danger>
            {{ isAcpKernel(menuTarget.session.kernel) ? "移除会话" : "删除" }}
          </dropdownItem>
        </template>
      </template>
    </dropdownMenu>

    <footer class="railFooter">
      <button
        type="button"
        class="railFooterBtn"
        aria-label="设置"
        title="设置"
        @click="emit('openSettings')">
        <icon-settings :size="15" aria-hidden="true" />
        <span>设置</span>
      </button>
    </footer>
  </aside>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconArchive,
  IconArchiveOff,
  IconChevronDown,
  IconChevronRight,
  IconChevronUp,
  IconDots,
  IconDotsVertical,
  IconFolder,
  IconFolderOpen,
  IconFolderPlus,
  IconGitBranch,
  IconLayoutSidebar,
  IconMessagePlus,
  IconPencil,
  IconPinned,
  IconPinnedOff,
  IconPlayerStop,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconSettings,
  IconTerminal2,
  IconTrash,
} from "@tabler/icons-vue";
import type { AgentSubAgent } from "@coda/contracts/agent/types";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";
import { formatShortTime } from "../format";
import { useHost, type HarnessAgentHistory, type HarnessProject } from "../host";
import antigravityLogo from "../acp/antigravityLogo.svg";
import codexLogo from "../acp/codexLogo.svg";
import deepseekLogo from "../acp/deepseekLogo.svg";
import { isAcpKernel } from "../acp/acpSession";
import claudeCodeLogo from "../cc/claudeCodeLogo.svg";
import terminalLiveIcon from "./terminalLiveIcon.vue";

const {
  confirmDialog,
  services,
  appShortcutHint,
  components: { dropdownMenu, dropdownItem, harnessMark, spinnerIcon },
} = useHost();

function withShortcut(text: string, command: AppShortcutId) {
  const hint = appShortcutHint?.(command);
  return hint ? `${text} (${hint})` : text;
}

const props = defineProps<{
  isGuidePreview?: boolean;
  currentDirectory: string;
  projects: readonly HarnessProject[];
  pinnedProjects?: readonly string[];
  pinnedSessions?: Readonly<Record<string, readonly string[]>>;
  sessionsByDirectory?: Readonly<Record<string, readonly HarnessAgentHistory[]>>;
  loadingDirectories?: Readonly<Record<string, boolean>>;
  /** 会话列表最近一次读取失败的工程。 */
  failedDirectories?: Readonly<Record<string, boolean>>;
  hasMoreDirectories?: Readonly<Record<string, boolean>>;
  loadingMoreDirectories?: Readonly<Record<string, boolean>>;
  canRemoveProject?: boolean;
  /** 工作树工程（设计 §3.4）：分支名、主工程名，`nested` 时缩进在主工程之下。 */
  worktreeProjects?: Readonly<Record<string, { label: string; parentName: string; nested: boolean }>>;
  switchingDirectory?: boolean;
  pickingDirectory?: boolean;
  history: readonly HarnessAgentHistory[];
  activeSessionFile?: string;
  activeSessionName?: string;
  parentFile?: string;
  subAgents: readonly AgentSubAgent[];
  runningFiles: readonly string[];
  sessionRunning: (directory: string, file: string) => boolean;
  sessionUnread: (directory: string, file: string) => boolean;
  loadingSessions?: boolean;
  initialized?: boolean;
  reserveLeft?: boolean;
  showCollapseButton?: boolean;
}>();

const emit = defineEmits<{
  collapse: [];
  openSearch: [];
  openSettings: [];
  pickDirectory: [];
  selectProject: [directory: string];
  removeProject: [directory: string];
  archiveProject: [directory: string];
  reorderProject: [dragDirectory: string, targetDirectory: string, position: "before" | "after"];
  togglePinProject: [directory: string];
  togglePinSession: [directory: string, file: string];
  newChat: [];
  newChatInProject: [directory: string];
  refreshSessions: [];
  reloadProjectSessions: [directory: string];
  selectSession: [file: string];
  selectProjectSession: [directory: string, file: string];
  expandProjectMore: [directory: string];
  renameProjectSession: [directory: string, file: string, name: string];
  archiveProjectSession: [directory: string, file: string, archived: boolean];
  removeProjectSession: [directory: string, file: string];
  /** 远程 TUI 会话（Claude Code / Antigravity）在右栏打开终端：终端已结束时先在原目录续接（`TV-D19`）。 */
  openSessionTerminal: [directory: string, file: string];
  /** 远程 TUI 会话只结束远端终端（CLI 随之退出），左栏照常保留会话、可再「打开终端」续接。 */
  closeSessionTerminal: [directory: string, file: string];
}>();

type DropdownMenuHandle = {
  handleOpen?: () => void | Promise<void>;
  handleClose?: () => void;
};
type MenuAnchor = HTMLElement | { getBoundingClientRect: () => DOMRect };
type ItemMenuTarget =
  | { kind: "project"; project: HarnessProject; key: string }
  | { kind: "session"; directory: string; session: HarnessAgentHistory; key: string };
type ProjectDropIndicator = {
  directory: string;
  position: "before" | "after";
};
type PendingProjectDrag = {
  directory: string;
  pinned: boolean;
  pointerId: number;
  startX: number;
  startY: number;
  active: boolean;
};

const defaultVisibleSessions = 10;
const collapsedProjects = ref<Set<string>>(new Set());
const expandedMoreProjects = ref<Set<string>>(new Set());
const expandedArchivedProjects = ref<Set<string>>(new Set());
const openMenuKey = ref<string | null>(null);
const itemMenuRef = ref<DropdownMenuHandle>();
const menuTarget = ref<ItemMenuTarget | null>(null);
const menuAnchor = ref<MenuAnchor | null>(null);
const menuPlacement = ref<"bottom-start" | "bottom-end">("bottom-end");
const menuOffset = ref(4);
const railScrollRef = ref<HTMLElement>();
const projectListRef = ref<HTMLElement>();
const brandRef = ref<HTMLElement>();
const titleRef = ref<HTMLElement>();
const titleCollapsed = ref(false);
const draggingDirectory = ref<string | null>(null);
const dropIndicator = ref<ProjectDropIndicator | null>(null);

let brandObserver: ResizeObserver | undefined;
let cachedBrandWidth = 0;
let cachedTitleWidth = 0;
let lastClosedKey: string | null = null;
let lastClosedAt = 0;
let pendingDrag: PendingProjectDrag | null = null;
let suppressClickUntil = 0;
let prevBodyCursor = "";

function syncTitleCollapsed() {
  if (!brandRef.value || !titleRef.value) {
    titleCollapsed.value = false;
    return;
  }
  const available = cachedBrandWidth - 26;
  const collapsed = cachedTitleWidth > available;
  if (titleCollapsed.value !== collapsed) titleCollapsed.value = collapsed;
}

function measureTitleCollapsed() {
  if (!brandRef.value || !titleRef.value) {
    titleCollapsed.value = false;
    return;
  }
  cachedBrandWidth = brandRef.value.clientWidth;
  cachedTitleWidth = titleRef.value.offsetWidth;
  syncTitleCollapsed();
}

onMounted(() => {
  measureTitleCollapsed();
  if (typeof ResizeObserver !== "undefined" && brandRef.value) {
    brandObserver = new ResizeObserver(entries => {
      let changed = false;
      for (const entry of entries) {
        if (entry.target === brandRef.value) {
          const width = entry.contentRect.width;
          if (Math.abs(width - cachedBrandWidth) >= 0.5) {
            cachedBrandWidth = width;
            changed = true;
          }
        } else if (entry.target === titleRef.value) {
          const width = entry.borderBoxSize?.[0]?.inlineSize ?? entry.contentRect.width;
          if (Math.abs(width - cachedTitleWidth) >= 0.5) {
            cachedTitleWidth = width;
            changed = true;
          }
        }
      }
      if (changed) syncTitleCollapsed();
    });
    brandObserver.observe(brandRef.value);
    if (titleRef.value) brandObserver.observe(titleRef.value);
  }
  void document.fonts?.ready.then(measureTitleCollapsed);
});

onBeforeUnmount(() => {
  clearTimeout(serviceTimer);
  serviceController?.abort();
  brandObserver?.disconnect();
  cleanupProjectDrag();
});

const pinnedProjectSet = computed(() => new Set(props.pinnedProjects ?? []));

function isProjectPinned(directory: string): boolean {
  return pinnedProjectSet.value.has(directory);
}

const lastPinnedDirectory = computed(() => {
  if (!props.projects.length || !pinnedProjectSet.value.size) return "";
  let last = "";
  let hasUnpinned = false;
  for (const project of props.projects) {
    if (pinnedProjectSet.value.has(project.directory)) last = project.directory;
    else hasUnpinned = true;
  }
  return hasUnpinned ? last : "";
});

function pinnedSessionList(directory: string): readonly string[] {
  return props.pinnedSessions?.[directory] ?? [];
}

function isSessionPinned(directory: string, file: string): boolean {
  return pinnedSessionList(directory).includes(file);
}

function sortSessionsByPinned(directory: string, list: readonly HarnessAgentHistory[]): readonly HarnessAgentHistory[] {
  const pinned = pinnedSessionList(directory);
  if (!pinned.length || list.length <= 1) return list;
  const order = new Map<string, number>();
  pinned.forEach((file, idx) => order.set(file, idx));
  const pinnedItems: HarnessAgentHistory[] = [];
  const rest: HarnessAgentHistory[] = [];
  for (const item of list) {
    if (order.has(item.file)) pinnedItems.push(item);
    else rest.push(item);
  }
  if (!pinnedItems.length) return list;
  pinnedItems.sort((a, b) => (order.get(a.file) ?? 0) - (order.get(b.file) ?? 0));
  return [...pinnedItems, ...rest];
}

function rawSessionsForProject(directory: string): readonly HarnessAgentHistory[] {
  const cached = props.sessionsByDirectory?.[directory];
  if (cached) return cached;
  return directory === props.currentDirectory ? props.history : [];
}

function activeSessionsForProject(directory: string): readonly HarnessAgentHistory[] {
  return sortSessionsByPinned(
    directory,
    rawSessionsForProject(directory).filter(item => !item.archived),
  );
}

function archivedSessionsForProject(directory: string): readonly HarnessAgentHistory[] {
  return rawSessionsForProject(directory).filter(item => Boolean(item.archived));
}

function isArchivedExpanded(directory: string): boolean {
  return expandedArchivedProjects.value.has(directory);
}

function toggleArchivedSection(directory: string) {
  const next = new Set(expandedArchivedProjects.value);
  if (next.has(directory)) next.delete(directory);
  else next.add(directory);
  expandedArchivedProjects.value = next;
}

function expandArchivedSection(directory: string) {
  if (expandedArchivedProjects.value.has(directory)) return;
  const next = new Set(expandedArchivedProjects.value);
  next.add(directory);
  expandedArchivedProjects.value = next;
}

function isMoreExpanded(directory: string): boolean {
  return expandedMoreProjects.value.has(directory);
}

function visibleSessionsForProject(directory: string): readonly HarnessAgentHistory[] {
  const all = activeSessionsForProject(directory);
  if (isMoreExpanded(directory) || all.length <= defaultVisibleSessions) return all;
  const head = all.slice(0, defaultVisibleSessions);
  const seen = new Set(head.map(item => item.file));
  const activeKey = directory === props.currentDirectory ? (props.parentFile || props.activeSessionFile) : undefined;
  const extras = all.filter(item =>
    !seen.has(item.file)
    && (
      item.file === activeKey
      || isProjectSessionRunning(directory, item.file)
      || hasSessionServices(directory, item.file)
      || isProjectSessionUnread(directory, item.file)
    ),
  );
  return extras.length ? [...head, ...extras] : head;
}

function hiddenSessionsCount(directory: string): number {
  if (isMoreExpanded(directory)) return 0;
  return Math.max(0, activeSessionsForProject(directory).length - visibleSessionsForProject(directory).length);
}

function hasFoldedMore(directory: string): boolean {
  if (isMoreExpanded(directory)) return false;
  return hiddenSessionsCount(directory) > 0 || Boolean(props.hasMoreDirectories?.[directory]);
}

function canCollapseMore(directory: string): boolean {
  return isMoreExpanded(directory) && activeSessionsForProject(directory).length > defaultVisibleSessions;
}

function moreButtonLabel(directory: string): string {
  const hidden = hiddenSessionsCount(directory);
  const hasRemoteMore = Boolean(props.hasMoreDirectories?.[directory]);
  if (hidden > 0 && hasRemoteMore) return `展开更多（另有 ${hidden}+ 条）`;
  if (hidden > 0) return `展开其余 ${hidden} 条会话`;
  return "展开更多会话";
}

function onExpandProjectMore(directory: string) {
  if (!expandedMoreProjects.value.has(directory)) {
    const next = new Set(expandedMoreProjects.value);
    next.add(directory);
    expandedMoreProjects.value = next;
  }
  emit("expandProjectMore", directory);
}

function onCollapseProjectMore(directory: string) {
  if (!expandedMoreProjects.value.has(directory)) return;
  const next = new Set(expandedMoreProjects.value);
  next.delete(directory);
  expandedMoreProjects.value = next;
}

const isDraftRunning = computed(() => props.runningFiles.includes("__draft__"));
// 仅在草稿真实发出请求进入运行态时在左栏展示占位条目；单纯新建草稿或切换内核不提前占坑。
const showDraftRow = computed(() =>
  Boolean(props.currentDirectory)
  && !props.activeSessionFile
  && !props.parentFile
  && isDraftRunning.value,
);

// 当前工程开着还没发过消息的新对话：左栏不为它加占位条目，由工程行本身显示为选中；发出第一条后才出现会话条目（见上）。
const isDraftOpen = computed(() =>
  Boolean(props.currentDirectory)
  && !props.activeSessionFile
  && !props.parentFile
  && !isDraftRunning.value
  && !props.loadingSessions
  && !props.switchingDirectory,
);

function showProjectDraft(directory: string): boolean {
  return directory === props.currentDirectory && showDraftRow.value;
}

function isProjectLoading(directory: string): boolean {
  if (props.loadingDirectories?.[directory]) return true;
  return directory === props.currentDirectory && Boolean(props.loadingSessions) && !rawSessionsForProject(directory).length;
}

function isProjectSessionRunning(directory: string, file: string): boolean {
  return props.sessionRunning(directory, file);
}

function isProjectSessionUnread(directory: string, file: string): boolean {
  if (isProjectSessionActive(directory, file) || isProjectSessionRunning(directory, file)) return false;
  return props.sessionUnread(directory, file);
}

function isProjectCollapsedUnread(directory: string): boolean {
  if (isProjectExpanded(directory)) return false;
  return activeSessionsForProject(directory).some(
    sess => !isCollapsedSessionKept(directory, sess.file) && isProjectSessionUnread(directory, sess.file),
  );
}

// 挂着运行中后台进程的会话：按工程轮询，回合进行中（服务多在回合里启动）3 秒一次，否则 10 秒；回合开始或结束时立即重取。
const serviceSessions = ref<Readonly<Record<string, readonly string[]>>>({});
const serviceDirectories = computed(() => {
  if (props.isGuidePreview) return [];
  return props.projects.map(project => project.directory);
});
let serviceTimer: ReturnType<typeof setTimeout> | undefined;
let serviceController: AbortController | undefined;

async function refreshServiceSessions() {
  clearTimeout(serviceTimer);
  serviceController?.abort();
  const fetchSessions = services?.sessions?.bind(services);
  const directories = serviceDirectories.value;
  if (!fetchSessions || !directories.length) {
    serviceSessions.value = {};
    return;
  }
  const controller = new AbortController();
  serviceController = controller;
  const previous = serviceSessions.value;
  const results = await Promise.all(directories.map(directory =>
    fetchSessions(directory, controller.signal).then(
      files => [directory, files] as const,
      // 本机服务暂时不可用时保留该工程上次的结果，下一轮再取。
      () => [directory, previous[directory] ?? []] as const,
    )));
  if (controller.signal.aborted) return;
  serviceSessions.value = Object.fromEntries(results.filter(([, files]) => files.length));
  serviceTimer = setTimeout(() => void refreshServiceSessions(), props.runningFiles.length ? 3000 : 10000);
}

function hasSessionServices(directory: string, file: string): boolean {
  return Boolean(serviceSessions.value[directory]?.includes(file));
}

watch(
  [() => serviceDirectories.value.join("\n"), () => props.runningFiles.join("\n")],
  () => void refreshServiceSessions(),
  { immediate: true },
);

function isProjectSessionActive(directory: string, file: string): boolean {
  return directory === props.currentDirectory && file === props.activeSessionFile && !props.parentFile;
}

function isCollapsedSessionKept(directory: string, file: string): boolean {
  if (directory !== props.currentDirectory || showDraftRow.value) return false;
  return file === props.activeSessionFile || file === props.parentFile;
}

function projectMenuKey(directory: string): string {
  return `project::${directory}`;
}

function sessionMenuKey(directory: string, file: string): string {
  return JSON.stringify([directory, file]);
}

function isProjectExpanded(directory: string): boolean {
  return !collapsedProjects.value.has(directory);
}

function expandProject(directory: string) {
  if (!collapsedProjects.value.has(directory)) return;
  const next = new Set(collapsedProjects.value);
  next.delete(directory);
  collapsedProjects.value = next;
}

function toggleProjectFold(directory: string) {
  const next = new Set(collapsedProjects.value);
  if (next.has(directory)) next.delete(directory);
  else next.add(directory);
  collapsedProjects.value = next;
}

function onClickProject(directory: string) {
  if (performance.now() < suppressClickUntil) return;
  toggleProjectFold(directory);
}

function onNewChatInProject(directory: string) {
  expandProject(directory);
  emit("newChatInProject", directory);
}

watch(
  () => props.currentDirectory,
  dir => {
    itemMenuRef.value?.handleClose?.();
    openMenuKey.value = null;
    if (dir) expandProject(dir);
  },
);

watch(
  () => props.projects.map(project => `${project.directory}:${archivedSessionsForProject(project.directory).length}`).join("\n"),
  () => {
    if (!expandedArchivedProjects.value.size) return;
    let changed = false;
    const next = new Set(expandedArchivedProjects.value);
    for (const dir of next) {
      if (archivedSessionsForProject(dir).length === 0) {
        next.delete(dir);
        changed = true;
      }
    }
    if (changed) expandedArchivedProjects.value = next;
  },
);

watch(
  [() => props.currentDirectory, () => props.activeSessionFile, () => props.parentFile],
  ([dir, activeFile, parentFile]) => {
    const key = parentFile || activeFile;
    if (!dir || !key) return;
    if (archivedSessionsForProject(dir).some(item => item.file === key)) {
      expandArchivedSection(dir);
    }
  },
  { immediate: true },
);

const menuLabel = computed(() => {
  const target = menuTarget.value;
  if (!target) return "操作菜单";
  if (target.kind === "project") return `工程 ${target.project.name} 操作`;
  return `对话 ${target.session.name || "未命名对话"} 操作`;
});

// Harness 删到没有会话时回到空白新对话，任何会话都可删除（agy 为关闭）；不按合并后的条数判断，避免与删除方的条件对不上而点了没反应。
const canRemoveMenuSession = computed(() => menuTarget.value?.kind === "session" && !props.isGuidePreview);
const isTuiMenuSession = computed(() => {
  const target = menuTarget.value;
  return target?.kind === "session" && (target.session.kernel === "tui:claudeCode" || target.session.kernel === "tui:agy" || target.session.kernel === "tui:codex");
});

function createPointAnchor(x: number, y: number): MenuAnchor {
  return {
    getBoundingClientRect: () => new DOMRect(x, y, 0, 0),
  };
}

function openVirtualMenu(
  target: ItemMenuTarget,
  anchor: MenuAnchor,
  placement: "bottom-start" | "bottom-end",
  offset: number,
) {
  menuTarget.value = target;
  menuAnchor.value = anchor;
  menuPlacement.value = placement;
  menuOffset.value = offset;
  openMenuKey.value = target.key;
  void nextTick(() => {
    void itemMenuRef.value?.handleOpen?.();
  });
}

function openMenuFromButton(target: ItemMenuTarget, event: MouseEvent) {
  if (props.isGuidePreview) return;
  if (openMenuKey.value === target.key) {
    itemMenuRef.value?.handleClose?.();
    return;
  }
  if (lastClosedKey === target.key && performance.now() - lastClosedAt < 250) {
    lastClosedKey = null;
    return;
  }
  const triggerEl = event.currentTarget as HTMLElement | null;
  if (!triggerEl) return;
  openVirtualMenu(target, triggerEl, "bottom-end", 4);
}

function openMenuFromContext(target: ItemMenuTarget, event: MouseEvent) {
  if (props.isGuidePreview) return;
  event.preventDefault();
  lastClosedKey = null;
  openVirtualMenu(target, createPointAnchor(event.clientX, event.clientY), "bottom-start", 2);
}

function openProjectButtonMenu(project: HarnessProject, event: MouseEvent) {
  openMenuFromButton({ kind: "project", project, key: projectMenuKey(project.directory) }, event);
}

function openProjectContextMenu(project: HarnessProject, event: MouseEvent) {
  openMenuFromContext({ kind: "project", project, key: projectMenuKey(project.directory) }, event);
}

function openSessionButtonMenu(directory: string, session: HarnessAgentHistory, event: MouseEvent) {
  openMenuFromButton(
    { kind: "session", directory, session, key: sessionMenuKey(directory, session.file) },
    event,
  );
}

function openSessionContextMenu(directory: string, session: HarnessAgentHistory, event: MouseEvent) {
  openMenuFromContext(
    { kind: "session", directory, session, key: sessionMenuKey(directory, session.file) },
    event,
  );
}

function projectTitle(project: HarnessProject) {
  const tree = props.worktreeProjects?.[project.directory];
  return [project.name, project.directory, tree && `工作树 ${tree.label} · 主工程 ${tree.parentName}`].filter(Boolean).join("\n");
}

function subAgentTitle(sub: AgentSubAgent): string {
  const summary = sub.task || sub.name;
  if (sub.context !== "fork") return summary;
  const source = sub.forkedFrom
    ? (sub.forkedFrom.leafId
      ? `分叉自 节点 ${sub.forkedFrom.leafId.slice(0, 8)} · 来源文件 ${sub.forkedFrom.file}`
      : `分叉自 来源文件 ${sub.forkedFrom.file}`)
    : "分叉自当前对话上下文";
  return `${summary}\n${source}`;
}

function onItemMenuVisible(visible: boolean) {
  if (visible) {
    openMenuKey.value = menuTarget.value?.key ?? null;
  } else {
    lastClosedKey = openMenuKey.value;
    lastClosedAt = performance.now();
    openMenuKey.value = null;
  }
}

function onItemMenuCommand(command: unknown) {
  const target = menuTarget.value;
  if (!target) return;
  if (target.kind === "project") {
    const dir = target.project.directory;
    if (command === "newChat") {
      onNewChatInProject(dir);
    } else if (command === "togglePin") {
      emit("togglePinProject", dir);
    } else if (command === "toggleFold") {
      toggleProjectFold(dir);
    } else if (command === "removeProject") {
      emit("removeProject", dir);
    } else if (command === "archiveWorktree") {
      emit("archiveProject", dir);
    }
    return;
  }
  if (command === "togglePin") {
    emit("togglePinSession", target.directory, target.session.file);
  } else if (command === "rename") {
    void promptRename(target.session, target.directory);
  } else if (command === "archive") {
    emit("archiveProjectSession", target.directory, target.session.file, true);
  } else if (command === "unarchive") {
    emit("archiveProjectSession", target.directory, target.session.file, false);
  } else if (command === "remove") {
    void confirmRemoveSession(target.session, target.directory);
  } else if (command === "openTerminal") {
    emit("openSessionTerminal", target.directory, target.session.file);
  } else if (command === "closeTerminal") {
    emit("closeSessionTerminal", target.directory, target.session.file);
  }
}

function onProjectPointerDown(directory: string, event: PointerEvent) {
  if (props.isGuidePreview || props.switchingDirectory) return;
  if (event.button !== 0 || event.ctrlKey || event.pointerType === "touch") return;
  const pinned = isProjectPinned(directory);
  const samePartitionCount = props.projects.filter(item => isProjectPinned(item.directory) === pinned).length;
  if (samePartitionCount <= 1) return;
  cleanupProjectDrag();
  pendingDrag = {
    directory,
    pinned,
    pointerId: event.pointerId,
    startX: event.clientX,
    startY: event.clientY,
    active: false,
  };
  window.addEventListener("pointermove", onProjectPointerMove, { passive: false });
  window.addEventListener("pointerup", onProjectPointerUp);
  window.addEventListener("pointercancel", onProjectPointerCancel);
  window.addEventListener("keydown", onProjectDragKeydown, true);
}

function updateProjectDropIndicator(clientY: number) {
  if (!pendingDrag || !projectListRef.value) {
    dropIndicator.value = null;
    return;
  }
  const elements = Array.from(projectListRef.value.querySelectorAll<HTMLElement>(":scope > .projectGroup"));
  const entries: { dir: string; splitY: number }[] = [];
  for (const el of elements) {
    const dir = el.dataset.projectDir;
    if (!dir || isProjectPinned(dir) !== pendingDrag.pinned) continue;
    const rect = el.getBoundingClientRect();
    const rowRect = el.querySelector<HTMLElement>(":scope > .projectRow")?.getBoundingClientRect();
    // 折叠态取整项中线；展开态以项目标题行底边上限约束切分点，避免拖过长会话列表时迟钝。
    const splitY = rowRect ? Math.min(rect.top + rect.height / 2, rowRect.bottom) : rect.top + rect.height / 2;
    entries.push({ dir, splitY });
  }
  if (entries.length <= 1) {
    dropIndicator.value = null;
    return;
  }
  const dragIdx = entries.findIndex(item => item.dir === pendingDrag?.directory);
  if (dragIdx < 0) {
    dropIndicator.value = null;
    return;
  }
  let slotIdx = entries.length;
  for (let i = 0; i < entries.length; i += 1) {
    if (clientY < entries[i]!.splitY) {
      slotIdx = i;
      break;
    }
  }
  if (slotIdx === dragIdx || slotIdx === dragIdx + 1) {
    dropIndicator.value = null;
    return;
  }
  if (slotIdx < entries.length) {
    dropIndicator.value = { directory: entries[slotIdx]!.dir, position: "before" };
  } else {
    dropIndicator.value = { directory: entries[entries.length - 1]!.dir, position: "after" };
  }
}

function onProjectPointerMove(event: PointerEvent) {
  if (!pendingDrag || event.pointerId !== pendingDrag.pointerId) return;
  if (!pendingDrag.active) {
    if (Math.hypot(event.clientX - pendingDrag.startX, event.clientY - pendingDrag.startY) < 6) return;
    pendingDrag.active = true;
    draggingDirectory.value = pendingDrag.directory;
    itemMenuRef.value?.handleClose?.();
    prevBodyCursor = document.body.style.cursor;
    document.body.style.cursor = "grabbing";
  }
  event.preventDefault();
  const scrollEl = railScrollRef.value;
  if (scrollEl) {
    const rect = scrollEl.getBoundingClientRect();
    if (event.clientY < rect.top + 28) scrollEl.scrollTop -= 8;
    else if (event.clientY > rect.bottom - 28) scrollEl.scrollTop += 8;
  }
  updateProjectDropIndicator(event.clientY);
}

function onProjectPointerUp(event: PointerEvent) {
  if (!pendingDrag || event.pointerId !== pendingDrag.pointerId) return;
  const activeDrag = pendingDrag.active ? pendingDrag : null;
  const target = dropIndicator.value;
  cleanupProjectDrag();
  if (activeDrag) {
    suppressClickUntil = performance.now() + 250;
    if (target) {
      emit("reorderProject", activeDrag.directory, target.directory, target.position);
    }
  }
}

function onProjectPointerCancel(event: PointerEvent) {
  if (!pendingDrag || event.pointerId !== pendingDrag.pointerId) return;
  cleanupProjectDrag();
}

function onProjectDragKeydown(event: KeyboardEvent) {
  if (event.key !== "Escape") return;
  if (pendingDrag?.active) {
    event.preventDefault();
    event.stopPropagation();
  }
  cleanupProjectDrag();
}

function cleanupProjectDrag() {
  if (pendingDrag?.active) {
    document.body.style.cursor = prevBodyCursor;
    prevBodyCursor = "";
  }
  pendingDrag = null;
  draggingDirectory.value = null;
  dropIndicator.value = null;
  window.removeEventListener("pointermove", onProjectPointerMove);
  window.removeEventListener("pointerup", onProjectPointerUp);
  window.removeEventListener("pointercancel", onProjectPointerCancel);
  window.removeEventListener("keydown", onProjectDragKeydown, true);
}

async function promptRename(item: HarnessAgentHistory, directory: string) {
  const result = await confirmDialog
    .prompt("请输入新的对话名称", "重命名对话", {
      inputValue: item.name,
      confirmButtonText: "保存",
      cancelButtonText: "取消",
      inputValidator: value => Boolean(value?.trim() && value.trim().length <= 80) || "请输入 1–80 个字符的对话名称",
    })
    .catch(() => null);
  if (result) {
    const trimmed = result.value.trim();
    emit("renameProjectSession", directory, item.file, trimmed);
  }
}

function remoteKernelLabel(item: HarnessAgentHistory) {
  return `远程 ${item.kernel === "tui:codex" ? "Codex" : "Antigravity"}（${item.remoteConnected ? "在线已连接" : "未连接"}）`;
}

async function confirmRemoveSession(item: HarnessAgentHistory, directory: string) {
  // 远程 TUI 会话（Claude Code / Antigravity）由 harnessPage.vue 的 closeCcSession 统一弹带终端状态的确认框，避免双确认。
  if (item.kernel === "tui:claudeCode" || item.kernel === "tui:agy" || item.kernel === "tui:codex") {
    emit("removeProjectSession", directory, item.file);
    return;
  }
  const isAcp = isAcpKernel(item.kernel);
  const confirmed = await confirmDialog
    .confirm(
      isAcp ? "是否移除会话？" : `确定要移除历史对话「${item.name || "未命名对话"}」吗？此操作不可撤销。`,
      isAcp ? "移除会话" : "移除历史对话",
      {
        type: "warning",
        confirmButtonText: "移除",
        cancelButtonText: "取消",
      },
    )
    .catch(() => null);
  if (confirmed) {
    emit("removeProjectSession", directory, item.file);
  }
}
</script>

<style scoped lang="scss">
.leftRail {
  display: flex;
  flex-direction: column;
  width: 100%;
  min-width: 0;
  height: 100%;
  min-height: 0;
  background: transparent;
  color: var(--uiTextPrimary);
  -webkit-user-select: none;
  user-select: none;

  // 顶栏 44：顶内边距 4px 使 28px 按钮中线与中栏、右栏内嵌 36px 面板头齐平（y = 10px）。
  .railHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    flex-shrink: 0;
    box-sizing: border-box;
    height: 44px;
    padding: var(--uiSpace4) var(--railPadX, var(--uiSpace8)) 0 var(--railPadX, var(--uiSpace8));

    &.reserveLeft {
      padding-left: calc(var(--workspaceToggleInset, var(--uiSpace10)) + 28px + var(--uiSpace6));
    }

    .railBrand {
      position: relative;
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      flex: 1;
      min-width: 0;
      height: 28px;

      .harnessMarkFallback {
        flex-shrink: 0;
        width: 18px;
        height: 18px;

        .markTile { fill: var(--uiTextPrimary); }
        .markSlash {
          fill: none;
          stroke: var(--uiBgCanvas);
          stroke-width: 2.1;
          stroke-linecap: round;
        }
        .markCursor { fill: var(--uiBrand); }
      }

      .railTitle {
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
        letter-spacing: -0.006em;
        white-space: nowrap;

        &.brandTitle {
          position: absolute;
          top: 50%;
          left: 24px;
          opacity: 1;
          transform: translate(0, -50%) scale(1);
          transform-origin: left center;
          transition:
            opacity var(--uiDurationBase) var(--uiEaseOutExpo),
            filter var(--uiDurationBase) var(--uiEaseOutExpo),
            transform var(--uiDurationBase) var(--uiEaseOutExpo);
        }

        &.iconOnlyHidden {
          opacity: 0;
          filter: blur(6px);
          transform: translate(-6px, -50%) scale(0.96);
          pointer-events: none;
          transition:
            opacity var(--uiDurationFast) var(--uiEaseExit),
            filter var(--uiDurationFast) var(--uiEaseExit),
            transform var(--uiDurationFast) var(--uiEaseExit);
        }
      }
    }

    .headerBtns {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace2);
      flex-shrink: 0;
    }

    .railIconBtn {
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
      &.active { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    }
  }

  // 新建对话行：与工程行同高（30）、同内边距（6）、同图标列，文字左缘对齐工程名；右侧是打开文件夹。
  .railActionRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace4);
    flex-shrink: 0;
    padding: 0 var(--railPadX, var(--uiSpace8)) var(--uiSpace8);

    .newChatRow {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace6);
      min-width: 0;
      height: 30px;
      padding: 0 var(--uiSpace6);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: 18px;
      font-weight: 500;
      text-align: left;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      svg {
        flex-shrink: 0;
        color: var(--uiTextSecondary);
      }

      &:hover:not(:disabled) { background: var(--uiFillSubtle); }
      &:active:not(:disabled) { background: var(--uiFillDefault); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }

    .openFolderIconBtn {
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
    }
  }

  .railScroll {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace16);
    min-height: 0;
    padding: 0 var(--railPadX, var(--uiSpace8)) var(--uiSpace12);
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  // 底部设置：不加分隔线（§5 无分隔细线），与列表之间靠留白区分。
  .railFooter {
    flex-shrink: 0;
    padding: var(--uiSpace4) var(--railPadX, var(--uiSpace8)) var(--railBottomPad, var(--uiSpace8));

    .railFooterBtn {
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      width: 100%;
      height: 32px;
      padding: 0 var(--uiSpace6);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBodySm);
      line-height: 18px;
      font-weight: 500;
      text-align: left;
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
      &:active { background: var(--uiFillDefault); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    }
  }

  .treeGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .groupEmpty {
      margin: 0;
      padding: var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillSubtle);
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
    }
  }

  .projectList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin: 0;
    padding: 0;
    list-style: none;

    .projectGroup {
      position: relative;
      display: flex;
      flex-direction: column;
      contain: layout style;
      transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

      &.pinnedBoundary {
        padding-bottom: var(--uiSpace6);
        border-bottom: 1px solid var(--uiBorderSubtle);
      }

      &.isDragging {
        opacity: 0.42;
      }

      &.dropBefore::before,
      &.dropAfter::after {
        content: "";
        position: absolute;
        left: var(--uiSpace6);
        right: var(--uiSpace6);
        height: 2px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
        pointer-events: none;
        z-index: 3;
      }

      &.dropBefore::before {
        top: -4px;
      }

      &.dropAfter::after {
        bottom: -4px;
      }

      .projectRow {
        display: flex;
        align-items: center;
        gap: var(--uiSpace4);
        border-radius: var(--uiRadiusSm);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover,
        &.menuOpen {
          background: var(--uiFillSubtle);

          .projectTrailing .projectMenuBtn {
            color: var(--uiTextSecondary);
          }
        }

        &.menuOpen .projectTrailing .projectMenuBtn {
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
        }

        &.draftOpen {
          background: var(--uiFillDefault);
        }

        &.current {
          .projectName {
            color: var(--uiTextPrimary);
            font-weight: 600;
          }
        }

        .projectMainBtn {
          display: flex;
          flex: 1;
          align-items: center;
          gap: var(--uiSpace8);
          min-width: 0;
          height: 34px;
          padding: 0 var(--uiSpace4) 0 var(--uiSpace6);
          border: 0;
          border-radius: inherit;
          background: transparent;
          color: var(--uiTextSecondary);
          text-align: left;
          cursor: pointer;

          &:focus-visible {
            outline: none;
            background: var(--uiFocusPlate);
          }

          &:disabled {
            opacity: 0.5;
            cursor: not-allowed;
          }

          .projectIcon {
            flex-shrink: 0;
            color: var(--uiTextTertiary);

            &.current { color: var(--uiTextSecondary); }
          }

          .projectName {
            flex: 1;
            min-width: 0;
            overflow: hidden;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontControl);
            line-height: var(--uiLineControl);
            font-weight: 500;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .projectTrailing {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 0;
          padding-right: var(--uiSpace4);

          .projectUnreadDot {
            flex-shrink: 0;
            width: 6px;
            height: 6px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiBrand);
          }

          .projectPinWrap {
            display: inline-flex;
            align-items: center;
            color: var(--uiTextTertiary);
            pointer-events: none;

            .projectPinMark {
              display: block;
            }
          }

          .projectMenuBtn,
          .projectNewChatBtn {
            display: grid;
            place-items: center;
            flex-shrink: 0;
            width: 24px;
            height: 24px;
            padding: 0;
            border: 0;
            border-radius: var(--uiRadiusFull);
            cursor: pointer;
            transition:
              background-color var(--uiDurationFast) var(--uiEaseStandard),
              color var(--uiDurationFast) var(--uiEaseStandard),
              transform var(--uiDurationInstant) var(--uiEaseStandard);

            &:focus-visible {
              outline: none;
              background: var(--uiFocusPlate);
              color: var(--uiTextPrimary);
            }

            &:active:not(:disabled) {
              transform: scale(0.94);
            }

            &:disabled {
              opacity: 0.4;
              cursor: not-allowed;
            }
          }

          .projectMenuBtn {
            background: transparent;
            color: var(--uiTextTertiary);

            &:hover:not(:disabled) {
              background: var(--uiFillDefault);
              color: var(--uiTextPrimary);
            }
          }

          .projectNewChatBtn {
            background: var(--uiFillStrong);
            color: var(--uiTextPrimary);

            &:hover:not(:disabled) {
              background: color-mix(in srgb, var(--uiFillStrong) 92%, var(--uiTextPrimary));
            }

            &:active:not(:disabled) {
              background: color-mix(in srgb, var(--uiFillStrong) 88%, var(--uiTextPrimary));
            }
          }
        }
      }

      &.worktreeChild > .projectRow,
      &.worktreeChild > .projectSessions {
        margin-left: var(--uiSpace12);
      }

      .projectSessions {
        min-height: 0;

        > .sessionList {
          padding-top: var(--uiSpace4);
        }

        .sessionsFailed {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          min-height: 28px;
          padding: 0 var(--uiSpace6);
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);

          button {
            padding: var(--uiSpace2) var(--uiSpace6);
            border: 0;
            border-radius: var(--uiRadiusSm);
            background: transparent;
            color: var(--uiTextSecondary);
            font: inherit;
            cursor: pointer;

            &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          }
        }

        .sessionEmpty {
          margin: 0;
          padding: var(--uiSpace8) var(--uiSpace6) var(--uiSpace6);
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
        }

        .emptyNewChatBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace6);
          width: 100%;
          height: 28px;
          margin-top: var(--uiSpace4);
          padding: 0 var(--uiSpace6);
          border: 0;
          border-radius: var(--uiRadiusSm);
          background: transparent;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          text-align: left;
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        }
      }
    }
  }

  .sessionList {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;

    .sessionDraftSlot {
      // 选中胶囊从文件夹图标右侧起始，配合 sessionMain 6px 左内边距与项目名精确对齐（6 + 16 + 8 = 30px）
      padding: 0 0 var(--uiSpace2) calc(var(--uiSpace6) + 16px + var(--uiSpace2));
    }

    &.archivedSessionList {
      padding-top: var(--uiSpace2);
    }

    .sessionBlock {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      padding-bottom: var(--uiSpace2);
    }

    .sessionItem {
      position: relative;
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      border-radius: var(--uiRadiusSm);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      &:hover,
      &.menuOpen {
        background: var(--uiFillSubtle);
      }

      &.hasMenu:hover,
      &.hasMenu.menuOpen,
      &.hasMenu:has(:focus-visible) {
        .sessionTrailing {
          .sessionMeta {
            position: absolute;
            right: var(--uiSpace4);
            top: 50%;
            transform: translateY(-50%);
            opacity: 0;
            pointer-events: none;
          }

          .sessionActions {
            position: static;
            transform: none;
            opacity: 1;
            pointer-events: auto;
          }
        }
      }

      &.menuOpen .sessionMenuBtn {
        background: var(--uiFillStrong);
        color: var(--uiTextPrimary);
      }

      &.unread {
        .sessionTitle {
          color: var(--uiTextPrimary);
        }
      }

      &.active {
        background: var(--uiFillDefault);

        .sessionTitle {
          color: var(--uiTextPrimary);
          font-weight: 600;
        }
      }

      &.isArchived:not(.active):not(:hover) {
        .sessionMain .sessionTitle {
          color: var(--uiTextTertiary);
        }
      }

      .sessionMain {
        position: relative;
        display: flex;
        flex: 1;
        align-items: center;
        min-width: 0;
        height: 30px;
        // 与项目名称文字严格左对齐：sessionFoldInner padding-left (24px) + 此处 6px = 30px
        padding: 0 var(--uiSpace2) 0 var(--uiSpace6);
        border: 0;
        border-radius: inherit;
        background: transparent;
        color: var(--uiTextPrimary);
        text-align: left;
        cursor: pointer;

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
        }

        .archivedRowIcon {
          flex-shrink: 0;
          margin-right: var(--uiSpace6);
          color: var(--uiTextTertiary);
        }

        .kernelLogo {
          flex-shrink: 0;
          width: 14px;
          height: 14px;
          margin-right: var(--uiSpace6);

          &.monochrome {
            .dark & {
              filter: invert(1);
            }
          }
        }

        .kernelLogoWrap {
          $remoteCloudMask: url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='26' height='19' viewBox='-1 2 26 19'><path d='M6.657 18c-2.572 0 -4.657 -2.007 -4.657 -4.483c0 -2.475 2.085 -4.482 4.657 -4.482c.393 -1.762 1.794 -3.2 3.675 -3.773c1.88 -.572 3.956 -.193 5.444 1c1.488 1.19 2.162 3.007 1.77 4.769h.99c1.913 0 3.464 1.56 3.464 3.486c0 1.927 -1.551 3.487 -3.465 3.487h-11.878z' fill='black' stroke='black' stroke-width='5.2' stroke-linejoin='round'/></svg>");

          position: relative;
          display: inline-flex;
          flex-shrink: 0;
          width: 14px;
          height: 14px;
          margin-right: var(--uiSpace6);

          > .kernelLogo {
            margin-right: 0;
          }

          &.remote {
            // 透明镂空右下角小云区域，确保浅深底色、悬停选中态与 macGlass 玻璃材质下均无实色补丁
            > .kernelLogo {
              -webkit-mask-image: linear-gradient(#000 0 0), $remoteCloudMask;
              -webkit-mask-position: 0 0, 6px 8px;
              -webkit-mask-size: 100% 100%, 11px 8px;
              -webkit-mask-repeat: no-repeat, no-repeat;
              -webkit-mask-composite: xor;
              mask-image: linear-gradient(#000 0 0), $remoteCloudMask;
              mask-position: 0 0, 6px 8px;
              mask-size: 100% 100%, 11px 8px;
              mask-repeat: no-repeat, no-repeat;
              mask-composite: exclude;
            }

            .remoteCloudBadge {
              position: absolute;
              right: -3px;
              bottom: -2px;
              width: 11px;
              height: 8px;
              overflow: visible;
              pointer-events: none;

              .remoteCloudPath {
                stroke: var(--uiTextTertiary);
                stroke-dasharray: 3.5 4.8;
                transition: stroke var(--uiDurationFast) var(--uiEaseStandard);
              }
            }

            &.connected .remoteCloudBadge .remoteCloudPath {
              stroke: var(--uiBrand);
              stroke-dasharray: none;
            }
          }
        }

        .sessionTitle {
          flex: 1;
          min-width: 0;
          overflow: hidden;
          color: var(--uiTextSecondary);
          font-size: var(--uiFontLabel);
          line-height: 18px;
          font-weight: 500;
          text-overflow: ellipsis;
          white-space: nowrap;
        }
      }

      .sessionTrailing {
        display: inline-flex;
        align-items: center;
        justify-content: flex-end;
        flex-shrink: 0;
        padding-right: var(--uiSpace4);

        .sessionMeta {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          padding-right: var(--uiSpace2);
          color: var(--uiTextTertiary);
          pointer-events: none;
          transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

          .sessionPinMark {
            flex-shrink: 0;
            opacity: 0.85;
          }

          .sessionUnreadDot {
            flex-shrink: 0;
            width: 6px;
            height: 6px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiBrand);
          }

          .sessionTime {
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            line-height: 1;
            white-space: nowrap;
          }

          // 进行中的转圈与挂着后台进程的终端标志，占时间的位置。
          .sessionLive {
            display: inline-flex;
            align-items: center;
            color: var(--uiTextSecondary);
          }
        }

        .sessionActions {
          position: absolute;
          right: var(--uiSpace4);
          top: 50%;
          transform: translateY(-50%);
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace2);
          opacity: 0;
          pointer-events: none;
          transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
        }
      }
    }

    .subAgentList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      margin: 0;
      padding: 0 0 var(--uiSpace2) var(--uiSpace6);
      list-style: none;

      .subAgentBtn {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        width: 100%;
        min-width: 0;
        padding: var(--uiSpace4) var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusSm);
        background: transparent;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        text-align: left;
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &.active { background: var(--uiFillDefault); color: var(--uiTextPrimary); font-weight: 600; }

        .subStatusDot {
          flex-shrink: 0;
          width: 6px;
          height: 6px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiTextTertiary);

          &[data-status="running"] { background: var(--uiBrand); }
          &[data-status="completed"] { background: var(--uiSuccessIcon); }
          &[data-status="error"] { background: var(--uiDangerIcon); }
          &[data-status="limited"],
          &[data-status="inputRequired"],
          &[data-status="pending"] { background: var(--uiWarningIcon); }
        }

        .subAgentName {
          flex: 1;
          min-width: 0;
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
        }

        .subForkTag {
          flex-shrink: 0;
          padding: 0 var(--uiSpace4);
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
    }
  }

  .sessionFold {
    display: grid;
    grid-template-rows: 1fr;
    opacity: 1;
    visibility: visible;
    transition:
      grid-template-rows var(--uiDurationBase) var(--uiEaseOutExpo),
      opacity var(--uiDurationBase) var(--uiEaseOutExpo),
      visibility 0s;

    &.collapsed {
      grid-template-rows: 0fr;
      opacity: 0;
      visibility: hidden;
      pointer-events: none;
      transition:
        grid-template-rows var(--uiDurationBase) var(--uiEaseOutExpo),
        opacity var(--uiDurationFast) var(--uiEaseExit),
        visibility 0s linear var(--uiDurationBase);
    }

    .sessionFoldInner {
      min-height: 0;
      overflow: hidden;
      // 水平左内边距在 padding-box 内，配合 sessionMain 6px 与项目名精确左对齐（24 + 6 = 30px）
      padding-left: calc(var(--uiSpace6) + 16px + var(--uiSpace2));
    }

    &.sessionMoreRow {
      .sessionMoreBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        width: 100%;
        height: 26px;
        margin-bottom: var(--uiSpace2);
        padding: 0 var(--uiSpace6);
        border: 0;
        border-radius: var(--uiRadiusSm);
        background: transparent;
        color: var(--uiTextTertiary);
        font-family: inherit;
        font-size: var(--uiFontCaption);
        line-height: 1;
        text-align: left;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover:not(:disabled) {
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          color: var(--uiTextPrimary);
        }

        &.loading {
          cursor: default;
          opacity: 0.85;
        }

        .archivedCount {
          margin-left: auto;
          padding-right: var(--uiSpace2);
          color: var(--uiTextTertiary);
        }
      }
    }
  }

  &.isDraggingProject {
    .projectList .projectGroup .projectRow {
      &:hover {
        background: transparent;
      }

      .projectTrailing {
        pointer-events: none;
      }

      .projectMainBtn {
        cursor: grabbing;
      }
    }

    .sessionList .sessionItem:hover {
      background: transparent;
    }
  }

  .miniIconBtn {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextTertiary);
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover:not(:disabled) { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
    &:active:not(:disabled) { transform: scale(0.94); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    &:disabled { opacity: 0.35; cursor: not-allowed; }
    &.danger:hover:not(:disabled) { background: var(--uiDangerTint); color: var(--uiDangerText); }
  }

  @media (pointer: coarse) {
    .sessionList .sessionItem.hasMenu .sessionTrailing,
    .sessionList .sessionItem .sessionTrailing {
      gap: var(--uiSpace4);

      .sessionMeta,
      .sessionActions {
        position: static;
        transform: none;
        opacity: 1;
        pointer-events: auto;
      }
    }
  }

  .tabularNums {
    font-variant-numeric: tabular-nums;
  }

  .spin {
    animation: harnessSpin 0.9s linear infinite;
  }
}

@keyframes harnessSpin {
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .leftRail {
    .railHeader .railBrand .railTitle.brandTitle {
      transition: none;
      filter: none;
      transform: translate(0, -50%);
    }

    .sessionFold {
      transition: none;
    }

    .spin {
      animation: none;
    }
  }
}
</style>

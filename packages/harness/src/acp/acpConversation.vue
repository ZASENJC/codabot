<template>
  <div ref="rootRef" class="acpConversation">
    <!-- 主内容区域：引导卡 / 消息流 -->
    <div ref="scrollRef" class="acpScroll" @scroll.passive="onScroll">
      <sessionStart
        v-if="!session?.messages.length || needsSetup"
        :kernel="store.vendor"
        :name="vendorLabel"
        :directory="needsSetup ? undefined : directory"
        :version="status?.binaryVersion || status?.agyVersion"
        :tier="needsSetup ? undefined : activeTierName"
        @switchLocation="switchRemote">
        <div v-if="store.loadingStatus.value && !status" class="acpProgress" role="status">
          <component :is="spinnerIcon" :size="16" />
          正在检测…
        </div>
        <dshGuide
          v-else-if="isDsh && status && (!status.available || store.versionBlocked.value)"
          :store="store"
          @openSettings="onOpenSettings"
          @switchToCoda="emit('switchToCoda')" />
        <!-- 没装 / 路径不可用，或装了但启动、握手、状态检测失败 -->
        <div v-else-if="(status && !status.available) || store.startError.value" class="acpSetup" role="region" :aria-label="setupTitle">
          <strong>{{ setupTitle }}</strong>
          <p v-if="setupReason" class="acpCardDesc acpSetupReason">{{ setupReason }}</p>
          <div v-if="status && (!status.available || status.configuredPath)" class="acpPathRow">
            <textInput
              v-model="pathDraft"
              size="small"
              :placeholder="`${binaryName} 可执行文件的绝对路径`"
              :aria-label="`${binaryName} 可执行文件绝对路径`"
              @keydown.enter.prevent="applyPathSettings" />
            <actionButton variant="ink" size="small" :disabled="store.loadingStatus.value" @click="applyPathSettings">
              保存并检测
            </actionButton>
          </div>
          <div class="acpCardActions">
            <actionButton size="small" :disabled="store.loadingStatus.value" @click="retryStart">
              {{ store.loadingStatus.value ? "正在检测…" : "重新检测" }}
            </actionButton>
            <actionButton size="small" @click="emit('switchToCoda')">切回 Coda</actionButton>
          </div>
        </div>
        <div v-else-if="needsLogin" class="acpAuthCard" role="region" :aria-label="`登录 ${vendorLabel}`">
          <div v-if="isCodex && store.authChallenge.value" class="acpAuthChallengeBox">
            <template v-if="store.authChallenge.value.userCode">
              <span class="acpAuthChallengeLabel">一次性设备码</span>
              <code class="acpAuthChallengeCode">{{ store.authChallenge.value.userCode }}</code>
            </template>
            <button
              v-if="store.authChallenge.value.authUrl || store.authChallenge.value.verificationUrl"
              type="button"
              class="acpAuthTextLink"
              @click="openAuthChallengeUrl">
              打开登录页
            </button>
          </div>

          <div class="acpAuthPrimaryList">
            <actionButton
              v-if="primaryOauthMethod"
              class="acpAuthMethodBtn"
              variant="ink"
              size="medium"
              :disabled="store.authenticating.value"
              @click="onAuthenticate(primaryOauthMethod.id)">
              <component :is="spinnerIcon" v-if="store.authenticating.value && activeAuthMethod === primaryOauthMethod.id" class="acpSpin" :size="15" />
              <span>{{ authMethodLabel(primaryOauthMethod.id, primaryOauthMethod.name) }}</span>
            </actionButton>
            <div v-if="secondaryAuthMethods.length || isCodex" class="acpAuthSecondaryRow">
              <actionButton
                v-for="method in secondaryAuthMethods"
                :key="method.id"
                class="acpAuthSecondaryBtn"
                variant="secondary"
                size="small"
                :disabled="store.authenticating.value"
                @click="onAuthenticate(method.id)">
                <component :is="spinnerIcon" v-if="store.authenticating.value && activeAuthMethod === method.id" class="acpSpin" :size="14" />
                <span>{{ authMethodShortLabel(method.id, method.name) }}</span>
              </actionButton>
              <actionButton
                v-if="isCodex"
                class="acpAuthSecondaryBtn"
                variant="secondary"
                size="small"
                @click="onOpenSettings('account')">
                登录 Coda 账号
              </actionButton>
              <actionButton
                v-if="isCodex"
                class="acpAuthSecondaryBtn"
                variant="secondary"
                size="small"
                @click="onOpenSettings('providers')">
                添加供应商
              </actionButton>
            </div>
          </div>

          <div class="acpAuthFooter">
            <button type="button" class="acpAuthTextLink" :disabled="store.loadingStatus.value" @click="store.refreshStatus(true)">
              {{ store.loadingStatus.value ? "正在检查…" : "已在终端登录？刷新状态" }}
            </button>
            <button type="button" class="acpAuthTextLink" @click="emit('switchToCoda')">切回 Coda</button>
          </div>
        </div>
        <div v-else-if="store.loadingSession.value" class="acpProgress" role="status">
          <component :is="spinnerIcon" :size="16" />
          正在载入会话…
        </div>
        <dshNoModels v-else-if="isDsh && noUsableModels" :router="session?.router" @openSettings="onOpenSettings" @recheck="recheckModels" />
        <codexModelSetup
          v-else-if="isCodex && noUsableModels && !busy && session?.router?.state !== 'pending'"
          :loading="activeAuthMethod === 'chatgpt'"
          @login="onAuthenticate('chatgpt')"
          @openSettings="onOpenSettings"
          @recheck="recheckModels" />
        <div v-else-if="session && isReady && !noUsableModels" class="acpPermissions">
          <actionButton
            variant="ghost"
            size="small"
            :disabled="store.loadingStatus.value"
            :title="`本机文件与命令权限：${permissionSummary}`"
            @click="modePopOpen = true">
            <component :is="fullAccess ? IconShieldOff : modeIcon(modeOption?.currentValue ?? '')" :size="15" aria-hidden="true" />
            <span class="permissionLabel" :class="{ warn: permissionWarn }">权限 · {{ permissionSummary }}</span>
            <icon-chevron-down :size="13" aria-hidden="true" />
          </actionButton>
        </div>
      </sessionStart>

      <!-- 消息流 -->
      <div v-else ref="messageListRef" class="acpMessageList" data-harness-quote-root="1">
        <messageRows
          :messages="session.messages"
          :busy="busy"
          :directory="session.directory || directory"
          showBrowserPreview
          :activeBrowserSessionId="session.browserSessionId"
          :capabilities="rowCapabilities"
          :actionsDisabled="busy || store.loadingSession.value || Boolean(forkingMessageId)"
          :forkingId="forkingMessageId"
          @openFile="emit('openFile', $event)"
          @fork="onForkMessage" />

        <!-- 非正常结束原因提示（max_tokens / max_turn_requests / refusal / cancelled） -->
        <div v-if="!busy && stopReasonNotice" class="acpStopNote" :class="stopReasonNotice.tone" role="status" data-quote-skip="1">
          {{ stopReasonNotice.text }}
        </div>

        <!-- 待审批权限卡（C-6） -->
        <div
          v-for="perm in session.pendingPermissions"
          :key="perm.requestId"
          class="acpPermissionCard"
          data-quote-skip="1"
          role="region"
          :aria-label="`${vendorLabel} 权限确认`">
          <div class="acpPermHead">
            <icon-shield-check class="acpPermIcon" :size="16" aria-hidden="true" />
            <span>需要你确认：<strong>{{ permissionLabel(perm) }}</strong></span>
          </div>
          <div v-if="perm.title && perm.title !== perm.toolName" class="acpPermTitle">{{ perm.title }}</div>
          <p v-if="perm.tainted" class="acpCardDesc acpTaintNote">
            <icon-alert-triangle :size="14" aria-hidden="true" />
            <span>本会话读过外部网页或远端主机的不可信内容，其中可能夹带指令；请核对参数后只批准这一次。</span>
          </p>
          <pre v-if="hasArgs(perm.args) && !perm.diffs?.length" class="acpToolPre">{{ formatJson(perm.args) }}</pre>
          <div v-for="(diff, dIdx) in permissionDiffs(perm)" :key="dIdx" class="acpDiffItem">
            <div class="acpDiffPath">
              <span class="acpDiffPathText" :title="diff.path">{{ shortPath(diff.path, directory) }}</span>
              <span class="acpDiffCounts">
                <span v-if="diff.added || !diff.removed" class="added">+{{ diff.added }}</span>
                <span v-if="diff.removed" class="removed">-{{ diff.removed }}</span>
              </span>
            </div>
            <div class="acpDiffBody">
              <template v-for="(row, rowIndex) in diff.rows" :key="rowIndex">
                <div v-if="row.kind === 'gap'" class="acpDiffGap">··· {{ row.hidden }} 行未改动</div>
                <div v-else :class="['acpDiffLine', row.kind]">{{ row.kind === 'add' ? '+' : row.kind === 'del' ? '-' : ' ' }} {{ row.text }}</div>
              </template>
            </div>
          </div>
          <div class="acpPermActions">
            <actionButton
              v-for="opt in perm.options"
              :key="opt.optionId"
              :variant="opt === primaryPermissionOption(perm) ? 'ink' : 'secondary'"
              size="small"
              @click="store.replyPermission(session.sessionId, perm.requestId, opt.optionId, false)">
              {{ opt.name }}
            </actionButton>
            <actionButton
              size="small"
              @click="store.replyPermission(session.sessionId, perm.requestId, undefined, true)">
              取消
            </actionButton>
          </div>
        </div>

        <!-- 待答复提问卡（ACP 表单提问，agy 的 ask_question）；供应商没有提问表单时不显示 -->
        <template v-if="features.elicit">
          <acpQuestionCard
            v-for="elicit in session.pendingElicitations"
            :key="elicit.requestId"
            data-quote-skip="1"
            :elicit="elicit"
            :vendorLabel="vendorLabel"
            :reply="(action, content) => store.replyElicit(session!.sessionId, elicit.requestId, action, content)" />
        </template>

        <!-- 会话里没有能选的模型：dsh 展示专用引导卡；codex 给出登录 ChatGPT / Coda / 自定义供应商入口 -->
        <dshNoModels v-if="isDsh && noUsableModels && !busy" inline :router="session.router" @openSettings="emit('openSettings', $event)" @recheck="recheckModels" />
        <codexModelSetup v-else-if="isCodex && noUsableModels && !busy" :loading="activeAuthMethod === 'chatgpt'" @login="onAuthenticate('chatgpt')" @openSettings="onOpenSettings" @recheck="recheckModels" />
      </div>
    </div>
    <backToLatest
      :visible="Boolean(session?.messages.length) && !needsSetup && !following"
      :pending="session?.pendingPermissions.length ? 'permission' : session?.pendingElicitations.length ? 'question' : undefined"
      @go="pinToBottom" />

    <codexInline
      v-if="isCodex && codexCommand && session?.sessionId === codexCommand.id"
      :key="codexCommand.serial"
      :store="store"
      :sessionId="codexCommand.id"
      :initial="codexCommand.name"
      :seed="codexCommand.seed"
      @close="codexCommand = undefined" />
    <div v-if="store.startError.value && !needsSetup" class="codexGoalBar" role="status">
      <span :title="store.startError.value">无法连接 {{ vendorLabel }}：{{ store.startError.value }}</span>
      <actionButton size="small" :disabled="store.loadingStatus.value" @click="retryStart">
        {{ store.loadingStatus.value ? "正在检测…" : "重新检测" }}
      </actionButton>
    </div>
    <div v-else-if="session?.codexWriterBusy" class="codexGoalBar" role="status">
      <span>其他 Codex 进程正在使用此会话，当前仅可查看历史。释放占用后可重新连接。</span>
      <actionButton size="small" :disabled="store.loadingSession.value" @click="store.openSession(session.directory, session.sessionId)">重新连接</actionButton>
    </div>
    <div v-else-if="isCodex && goal && session && codexCommand?.name !== 'goal'" class="codexGoalBar">
      <button type="button" :title="goal.objective" @click="openCodex('goal')">
        <strong>目标 · {{ goalLabels[goal.status] }}</strong>
        <span>{{ goal.objective }}</span>
      </button>
      <actionButton v-if="goal.status === 'active'" size="small" @click="pauseGoal">暂停目标</actionButton>
    </div>

    <!-- 原生任务清单（update_steps / ACP plan）与活跃子代理 / 后台任务停靠栏 -->
    <acpPlanDock
      v-if="isReady && session && features.plan"
      :plan="session.plan ?? []"
      :messages="session.messages"
      :busy="busy"
      :running="Boolean(session.running)"
      :kernelName="vendorLabel"
      :expanded="composerExpanded"
      :directory="directory" />

    <!-- 排队中的消息（不支持回合内追加输入的供应商）：回合结束后按顺序自动发出，可撤回或删除 -->
    <acpQueueDock
      v-if="isReady && session"
      :items="queuedItems"
      :running="Boolean(session.running)"
      :paused="queuePause"
      :expanded="composerExpanded"
      @withdraw="onWithdrawQueued"
      @remove="onRemoveQueued"
      @resume="onResumeQueue" />

    <!-- 对话框上方像素风格状态进度行（自适应跟随输入浮岛宽度与高度） -->
    <harnessProgress
      v-if="isReady"
      :status="progressStatus"
      :timing="busy"
      :sessionKey="session?.sessionId ?? ''"
      :toolCount="turnProgress.toolCount"
      :turnStartedAt="turnProgress.turnStartedAt"
      :tps="liveTps"
      :expanded="composerExpanded" />

    <!-- 底部输入浮岛（视觉与展开/收起交互与 Coda Harness messageInput.harnessSurface 保持一致） -->
    <div
      v-if="isReady"
      ref="composerRef"
      class="acpComposer harnessSurface"
      :class="{
        harnessExpanded: composerExpanded,
        harnessCollapsed: !composerExpanded,
        harnessOverflowVisible: composerOverflowVisible,
        draggingAttachments,
      }"
      @pointerdown="onComposerPointerDown"
      @focusin="onComposerFocusIn"
      @focusout="onComposerFocusOut"
      @dragenter.capture="onDragEnter"
      @dragover.capture="onDragOver"
      @dragleave.capture="onDragLeave"
      @drop.capture="onDropFiles">
      <!-- 浮岛下方常亮的光云（§9.4 G2），回复中满档外扩 -->
      <component :is="glowField" v-if="glowField" class="inputGlowField" :on="true" :live="busy" />

      <div v-if="matchingCommands.length" :id="slashListId" class="acpFloatingPopup acpSlashPopup" role="listbox" aria-label="会话指令与桌面操作">
        <button
          v-for="(cmd, index) in matchingCommands"
          :id="`${slashListId}-${index}`"
          :key="cmd.key"
          type="button"
          role="option"
          tabindex="-1"
          class="acpSlashItem"
          :class="{ active: index === activeSlashIndex }"
          :aria-selected="index === activeSlashIndex"
          @mouseenter="activeSlashKey = cmd.key"
          @mousedown.prevent
          @click="applySlashCommand(cmd)">
          <span class="acpSlashName">{{ commandPrefix(cmd) }}{{ cmd.name }}<template v-if="cmd.hint"> {{ cmd.hint }}</template></span>
          <span class="acpSlashDesc">{{ cmd.description }}</span>
          <span class="acpSlashSource">{{ cmd.action ? "桌面面板" : vendorLabel }}</span>
        </button>
      </div>

      <!-- 工程文件引用浮层（输入 @ 或 + 菜单触发） -->
      <fileMentionMenu
        ref="fileMentionRef"
        :directory="session?.directory || directory"
        :query="fileMention.query.value"
        :editor="textareaRef"
        @select="onSelectFileMention"
        @dismiss="fileMention.dismiss" />

      <div class="harnessCardShell">
        <div v-if="draggingAttachments" class="attachmentDropHint" role="status">
          <icon-paperclip :size="20" aria-hidden="true" />
          <span>松开添加图片</span>
          <small>支持常见图片格式</small>
        </div>

        <!-- 划词引用托盘 -->
        <quoteTray
          v-if="draftQuotes.length"
          :quotes="draftQuotes"
          :disabled="store.loadingSession.value"
          @remove="removeDraftQuote"
          @clear="draftQuotes = []"
          @updateReply="updateDraftQuoteReply"
          @submit="onSubmit" />

        <!-- 附件预览行 -->
        <div v-if="draftAttachments.length" class="acpDraftAttachments">
          <span v-for="(item, idx) in draftAttachments" :key="idx" class="acpDraftChip">
            <button
              v-if="imageEditor && item.payload.type === 'image'"
              type="button"
              class="acpChipOpenBtn"
              title="点击编辑图片附件"
              @click="openDraftImageEditor(idx)">
              <icon-photo :size="12" aria-hidden="true" />
              <span>{{ item.label }}</span>
            </button>
            <template v-else>
              <icon-paperclip :size="12" aria-hidden="true" />
              <span>{{ item.label }}</span>
            </template>
            <button type="button" class="acpChipRemove" aria-label="移除附件" @click="draftAttachments.splice(idx, 1)">×</button>
          </span>
        </div>

        <div class="senderBody">
          <div class="senderInput">
            <textarea
              ref="textareaRef"
              v-model="inputText"
              class="acpTextarea"
              :aria-controls="matchingCommands.length ? slashListId : undefined"
              :aria-activedescendant="matchingCommands.length ? `${slashListId}-${activeSlashIndex}` : undefined"
              aria-autocomplete="list"
              rows="1"
              :disabled="store.loadingSession.value"
              :placeholder="dshSendBlock ? dshSendBlock : draftQuotes.length ? (hasQuoteReply ? '可选：补充整体说明…' : '针对引用内容输入回复，或在上方逐条填写…') : session?.running ? (steeringQueued ? '回合结束后自动发送，Enter 加入排队…' : '输入消息以引导当前执行，Enter 发送…') : `向 ${vendorLabel} 发送指令…`"
              @input="adjustTextareaHeight"
              @click="fileMention.update()"
              @keyup="fileMention.update"
              @blur="fileMention.close"
              @keydown="onKeydown"
              @paste="onPaste" />
          </div>

          <div
            class="senderActionsShell harnessActionsDrawer"
            :inert="!composerExpanded ? true : undefined"
            :aria-hidden="!composerExpanded ? 'true' : undefined">
            <div class="senderActionsInner">
              <div class="senderActions">
                <!-- 左侧：+ 功能菜单 + 模型选择（与 Coda Harness 布局一致） -->
                <div class="harnessLeadingControls">
                  <dropdownMenu
                    trigger="click"
                    placement="top-start"
                    :offset="8"
                    :disabled="store.loadingSession.value"
                    menuClass="harnessPlusMenu"
                    menuLabel="添加附件与功能"
                    @command="onPlusCommand">
                    <actionButton
                      class="harnessPlusButton"
                      iconOnly
                      compactTouch
                      :disabled="store.loadingSession.value"
                      aria-label="更多功能"
                      title="添加图片、引用文件或调用命令">
                      <icon-plus :size="16" aria-hidden="true" />
                    </actionButton>
                    <template #dropdown>
                      <dropdownItem v-if="status?.promptCapabilities?.image" command="image" :icon="IconPhoto">
                        <span class="harnessPlusItemLabel">添加图片</span>
                      </dropdownItem>
                      <dropdownItem v-if="canAttachAudio" command="audio" :icon="IconMusic">
                        <span class="harnessPlusItemLabel">添加音频</span>
                      </dropdownItem>
                      <dropdownItem command="file" :icon="IconAt">
                        <span class="harnessPlusItemLabel">引用工程文件</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">@</kbd>
                      </dropdownItem>
                      <dropdownItem v-if="isCodex" command="review" :icon="IconCheck">
                        <span class="harnessPlusItemLabel">审查代码</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">/review</kbd>
                      </dropdownItem>
                      <dropdownItem v-if="isCodex" command="goal" :icon="IconListCheck">
                        <span class="harnessPlusItemLabel">会话目标</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">/goal</kbd>
                      </dropdownItem>
                      <dropdownItem v-if="showSlashEntry" command="slash" :icon="IconBook">
                        <span class="harnessPlusItemLabel">调用斜线命令</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">/</kbd>
                      </dropdownItem>
                      <dropdownItem
                        v-if="features.fork && status?.capabilities?.fork && session?.messages.length && !busy"
                        command="fork"
                        :icon="IconGitFork">
                        <span class="harnessPlusItemLabel">分叉当前会话</span>
                      </dropdownItem>
                      <dropdownItem command="binaryPath" :icon="IconTerminal2">
                        <span class="harnessPlusItemLabel">设置 {{ binaryName }} 路径</span>
                      </dropdownItem>
                      <dropdownItem command="remoteToolkit" :icon="IconServer">
                        <span class="harnessPlusItemLabel">远程 VPS 工具包</span>
                        <span class="harnessPlusShortcut acpToolkitState">{{ status?.remoteToolkit ? "开" : "关" }}</span>
                      </dropdownItem>
                      <dropdownItem command="workspaceToolkit" :icon="IconUsersGroup">
                        <span class="harnessPlusItemLabel">协作空间工具包</span>
                        <span class="harnessPlusShortcut acpToolkitState">{{ status?.workspaceToolkit ? "开" : "关" }}</span>
                      </dropdownItem>
                      <dropdownItem command="browserToolkit" :icon="IconBrowser">
                        <span class="harnessPlusItemLabel">受控浏览器工具包</span>
                        <span class="harnessPlusShortcut acpToolkitState">{{ (status?.browserToolkit ?? true) ? "开" : "关" }}</span>
                      </dropdownItem>
                      <dropdownItem
                        v-if="isCodex && features.auth && !status?.capabilities?.logout"
                        command="loginCodex"
                        :icon="IconLogin">
                        <span class="harnessPlusItemLabel">登录 Codex / ChatGPT 账号</span>
                      </dropdownItem>
                      <dropdownItem
                        v-if="features.auth && status?.capabilities?.logout && status?.authState === 'authenticated'"
                        command="logout"
                        :icon="IconLogout">
                        <span class="harnessPlusItemLabel">退出 {{ vendorLabel }} 账号</span>
                      </dropdownItem>
                    </template>
                  </dropdownMenu>

                  <!-- 动态模型选择器（替代原生 select，视觉对齐 modelPopover） -->
                  <div v-if="modelOption" class="acpModelSlot">
                    <popoverPanel
                      v-model:visible="modelPopOpen"
                      trigger="click"
                      placement="top-start"
                      :offset="10"
                      :width="268"
                      :popperStyle="{ padding: 'var(--uiSpace6)' }"
                      :panelLabel="`选择 ${vendorLabel} 模型`">
                      <template #reference>
                        <button
                          type="button"
                          class="acpModelTrigger"
                          :class="{ isOpen: modelPopOpen }"
                          :disabled="store.loadingSession.value"
                          :title="isGroupedModels ? (currentModelStale ? '所选模型已不可用，请重选' : `选择模型：Coda 账号模型、自定义模型与 ${vendorLabel} 自带模型`) : '依 Antigravity 官方 ACP 规范，显示当前账号可用模型'"
                          :aria-label="`当前模型：${currentOptionLabel(modelOption)}${currentModelStale ? '（已不可用，请重选）' : ''}`">
                          <modelIcon v-if="modelIcon" :model="modelIconId(modelOption.currentValue)" :size="15" class="acpModelIcon" />
                          <icon-sparkles v-else :size="15" class="acpModelIcon" aria-hidden="true" />
                          <span class="acpModelName">{{ currentOptionLabel(modelOption) }}</span>
                          <span v-if="currentModelStale" class="acpModelStaleTag">不可用</span>
                          <icon-chevron-down :size="13" class="acpModelChevron" aria-hidden="true" />
                        </button>
                      </template>
                      <acpModelMenu
                        v-if="isGroupedModels"
                        :option="modelOption"
                        :router="session?.router"
                        :vendor="store.vendor"
                        :codexLoginNeeded="isCodex && !status?.capabilities?.logout"
                        :refreshing="store.refreshingCatalog.value"
                        :ariaLabel="`${vendorLabel} 模型列表`"
                        footText="Coda 模型随登录与供应商变化，会自动更新"
                        @pick="pickConfigOption(modelOption.id, $event, 'model')"
                        @openSettings="onOpenSettings"
                        @loginCodex="onCodexQuickLogin" />
                      <div v-else class="acpOptionMenu" role="radiogroup" aria-label="Antigravity 模型列表">
                        <button
                          v-for="choice in modelOption.options"
                          :key="choice.value"
                          type="button"
                          role="radio"
                          class="acpOptionRow"
                          :aria-checked="choice.value === modelOption.currentValue"
                          @click="pickConfigOption(modelOption.id, choice.value, 'model')">
                          <modelIcon v-if="modelIcon" :model="choice.value" :size="15" class="acpOptionLeadIcon" />
                          <span class="acpOptionText">
                            <strong>{{ choice.name }}</strong>
                            <span v-if="choice.description">{{ choice.description }}</span>
                          </span>
                          <icon-check v-if="choice.value === modelOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                        <p class="acpOptionFoot">官方 ACP 提供当前账号可用的模型</p>
                      </div>
                    </popoverPanel>
                  </div>
                </div>

                <!-- 右侧：思考强度（复用 Coda 同款 thinkingSlider 滑块）、额外配置、Token 用量、执行模式与透明设置 -->
                <thinkingSlider
                  v-if="thinkingSlider && thinkingSliderState"
                  :modelValue="thinkingSliderState.current"
                  :levels="thinkingSliderState.levels"
                  :allowDefault="thinkingSliderState.defaultRaw !== undefined"
                  :active="true"
                  :disabled="store.loadingSession.value"
                  @commit="onCommitThinkingLevel" />
                <popoverPanel
                  v-else-if="thinkingOption"
                  v-model:visible="thinkingPopOpen"
                  trigger="click"
                  placement="top-end"
                  :offset="10"
                  :width="220"
                  :popperStyle="{ padding: 'var(--uiSpace6)' }"
                  panelLabel="思考强度">
                  <template #reference>
                    <button
                      type="button"
                      class="acpThinkingTrigger"
                      :class="{ isOpen: thinkingPopOpen, isExplicit: thinkingOption.currentValue !== 'off' && thinkingOption.currentValue !== '' }"
                      :disabled="store.loadingSession.value"
                      :title="`思考强度：${currentThinkingLabel}`"
                      :aria-label="`思考强度：${currentThinkingLabel}`">
                      <span>思考 · {{ shortThinkingLabel(currentThinkingLabel) }}</span>
                    </button>
                  </template>
                  <div class="acpOptionMenu" role="radiogroup" aria-label="思考强度">
                    <button
                      v-for="choice in thinkingOption.options"
                      :key="choice.value"
                      type="button"
                      role="radio"
                      class="acpOptionRow"
                      :aria-checked="choice.value === thinkingOption.currentValue"
                      @click="pickConfigOption(thinkingOption.id, choice.value, 'thinking')">
                      <span class="acpOptionText">
                        <strong>{{ thinkingChoiceLabel(choice) }}</strong>
                        <span v-if="choice.description">{{ choice.description }}</span>
                      </span>
                      <icon-check v-if="choice.value === thinkingOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                    </button>
                  </div>
                </popoverPanel>

                <!-- 动态额外配置项兜底 -->
                <popoverPanel
                  v-for="extra in extraConfigOptions"
                  :key="extra.id"
                  v-model:visible="extraPopOpen[extra.id]"
                  trigger="click"
                  placement="top-end"
                  :offset="10"
                  :width="220"
                  :popperStyle="{ padding: 'var(--uiSpace6)' }"
                  :panelLabel="extra.name">
                  <template #reference>
                    <button
                      type="button"
                      class="acpThinkingTrigger"
                      :class="{ isExplicit: isCodex && extra.id === 'collaborationMode' && extra.currentValue === 'plan' }"
                      :disabled="store.loadingSession.value || (isCodex && extra.id === 'collaborationMode' && (busy || switchingCollaboration))"
                      :title="`${extra.name}：${currentOptionLabel(extra)}`">
                      <span>{{ currentOptionLabel(extra) }}</span>
                    </button>
                  </template>
                  <div class="acpOptionMenu" role="radiogroup" :aria-label="extra.name">
                    <button
                      v-for="choice in extra.options"
                      :key="choice.value"
                      type="button"
                      role="radio"
                      class="acpOptionRow"
                      :aria-checked="choice.value === extra.currentValue"
                      @click="pickConfigOption(extra.id, choice.value, extra.id)">
                      <span class="acpOptionText">
                        <strong>{{ choice.name }}</strong>
                        <span v-if="choice.description">{{ choice.description }}</span>
                      </span>
                      <icon-check v-if="choice.value === extra.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                    </button>
                  </div>
                </popoverPanel>

                <!-- 上下文窗口实时占用环 + 回合 Token 明细弹层（对齐 Coda contextUsage.vue，来自 ACP usage_update） -->
                <popoverPanel
                  v-if="hasUsageInfo"
                  v-model:visible="usagePopOpen"
                  trigger="hover"
                  placement="top-end"
                  :offset="10"
                  :width="276"
                  panelLabel="上下文与 Token 用量">
                  <template #reference>
                    <actionButton
                      class="acpActionIconBtn acpContextBtn"
                      iconOnly
                      compactTouch
                      :aria-label="contextUsageAriaLabel"
                      :title="contextUsageAriaLabel"
                      @click="usagePopOpen = !usagePopOpen">
                      <svg class="acpContextRing" viewBox="0 0 18 18" width="16" height="16" aria-hidden="true">
                        <circle class="ringTrack" cx="9" cy="9" r="7" fill="none" stroke-width="1.8" />
                        <circle
                          class="ringFill"
                          cx="9"
                          cy="9"
                          r="7"
                          fill="none"
                          stroke-width="1.8"
                          stroke-linecap="round"
                          :stroke="contextRingColor"
                          :stroke-dasharray="ringCircumference"
                          :stroke-dashoffset="contextRingOffset" />
                      </svg>
                    </actionButton>
                  </template>
                  <div class="acpUsagePopover">
                    <template v-if="session?.contextUsage && session.contextUsage.size > 0">
                      <div class="acpUsageHead">
                        <span>上下文窗口</span>
                        <span class="acpUsagePct tabularNums">{{ contextPercent.toFixed(1) }}%</span>
                      </div>
                      <div class="acpUsageRow tabularNums">
                        <span>{{ session.contextUsage.used.toLocaleString() }} / {{ session.contextUsage.size.toLocaleString() }} tok</span>
                      </div>
                      <div class="acpUsageTrack">
                        <div class="acpUsageBar" :style="{ width: `${Math.min(100, contextPercent)}%`, background: contextRingColor }" />
                      </div>
                    </template>
                    <template v-if="session?.usage?.totalTokens">
                      <div class="acpUsageHead">
                        <span>最近回合用量</span>
                        <span class="tabularNums">{{ formatTokens(session.usage.totalTokens) }}</span>
                      </div>
                      <div class="acpUsageRow tabularNums">
                        <span>输入</span>
                        <span>{{ session.usage.inputTokens.toLocaleString() }} tok</span>
                      </div>
                      <div class="acpUsageRow tabularNums">
                        <span>输出</span>
                        <span>{{ session.usage.outputTokens.toLocaleString() }} tok</span>
                      </div>
                      <div v-if="session.usage.cachedReadTokens > 0" class="acpUsageRow tabularNums">
                        <span>缓存读取</span>
                        <span>{{ session.usage.cachedReadTokens.toLocaleString() }} tok{{ cacheHitSuffix }}</span>
                      </div>
                      <div v-if="session.usage.thoughtTokens > 0" class="acpUsageRow tabularNums">
                        <span>思考</span>
                        <span>{{ session.usage.thoughtTokens.toLocaleString() }} tok</span>
                      </div>
                    </template>
                    <div v-if="session?.contextUsage?.costAmount !== undefined" class="acpUsageRow tabularNums">
                      <span>预估费用</span>
                      <span>{{ session.contextUsage.costAmount.toFixed(4) }} {{ session.contextUsage.costCurrency || "USD" }}</span>
                    </div>
                  </div>
                </popoverPanel>

                <!-- 权限：agy 会话模式 + 进程级的终端沙盒与完全访问（视觉对齐 Coda permissionMode 图标按钮，A-D12） -->
                <popoverPanel
                  v-model:visible="modePopOpen"
                  trigger="click"
                  placement="top-end"
                  :offset="10"
                  :width="288"
                  :popperStyle="{ padding: 'var(--uiSpace6)' }"
                  :panelLabel="`${vendorLabel} 权限`">
                  <template #reference>
                    <actionButton
                      class="acpActionIconBtn"
                      :class="{ isWarn: permissionWarn }"
                      iconOnly
                      compactTouch
                      :disabled="store.loadingSession.value || store.loadingStatus.value"
                      :aria-busy="store.loadingStatus.value || undefined"
                      :title="`权限：${permissionSummary}`"
                      :aria-label="`权限：${permissionSummary}`">
                      <component :is="fullAccess ? IconShieldOff : modeIcon(modeOption?.currentValue ?? '')" :size="18" aria-hidden="true" />
                    </actionButton>
                  </template>
                  <div class="acpOptionMenu acpPermissionMenu">
                    <!-- DeepSeek Harness / Codex：会话级权限预设，完全访问单独放在下方、须确认 -->
                    <template v-if="isPresetPermissions">
                      <div v-if="modeOption && features.modes" class="acpOptionGroup" role="radiogroup" :aria-label="`${vendorLabel} 权限预设`">
                        <button
                          v-for="choice in dshPresetChoices"
                          :key="choice.value"
                          type="button"
                          role="radio"
                          class="acpOptionRow"
                          :aria-checked="choice.value === modeOption.currentValue"
                          @click="pickDshPreset(choice.value)">
                          <component :is="modeIcon(choice.value)" class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>{{ modeCopy(choice).label }}</strong>
                            <span v-if="modeCopy(choice).description">{{ modeCopy(choice).description }}</span>
                          </span>
                          <icon-check v-if="choice.value === modeOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                      </div>
                      <div v-if="modeOption && features.modes && dshFullAccessChoice" class="acpOptionGroup" role="group" aria-label="完全访问">
                        <button
                          type="button"
                          role="switch"
                          class="acpOptionRow acpOptionWarn"
                          :aria-checked="fullAccess"
                          @click="toggleDshFullAccess()">
                          <icon-shield-off class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>完全访问</strong>
                            <span>不弹授权卡，越界写文件与命令直接执行</span>
                          </span>
                          <icon-check v-if="fullAccess" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                      </div>
                      <p v-if="!modeOption || !features.modes" class="acpOptionFoot acpOptionFootAlone">由 {{ vendorLabel }} 决定：没有可切换的权限预设，工具权限按它自己的规则与授权卡执行。</p>
                    </template>
                    <template v-else>
                      <div v-if="modeOption" class="acpOptionGroup" role="radiogroup" :aria-label="`${vendorLabel} 会话模式`">
                        <button
                          v-for="choice in modeOption.options"
                          :key="choice.value"
                          type="button"
                          role="radio"
                          class="acpOptionRow"
                          :aria-checked="choice.value === modeOption.currentValue"
                          @click="pickConfigOption(modeOption.id, choice.value, 'mode')">
                          <component :is="modeIcon(choice.value)" class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>{{ modeCopy(choice).label }}</strong>
                            <span v-if="modeCopy(choice).description">{{ modeCopy(choice).description }}</span>
                          </span>
                          <icon-check v-if="choice.value === modeOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                      </div>
                      <p v-else class="acpOptionFoot">{{ binaryName }} 没有提供会话模式，权限按它本机的规则走。</p>
                      <div class="acpOptionGroup" aria-label="进程选项">
                        <span class="acpOptionCaption">进程选项 · 切换会重启 agy</span>
                        <button
                          type="button"
                          role="switch"
                          class="acpOptionRow"
                          :aria-checked="sandbox"
                          :disabled="store.loadingStatus.value"
                          @click="toggleSandbox()">
                          <icon-box class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>终端沙盒</strong>
                            <span>命令在受限沙盒里运行，「自动」模式需要它 <code class="acpOptionFlag">--sandbox</code></span>
                          </span>
                          <icon-check v-if="sandbox" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                        <button
                          type="button"
                          role="switch"
                          class="acpOptionRow acpOptionWarn"
                          :aria-checked="fullAccess"
                          :disabled="store.loadingStatus.value"
                          @click="toggleFullAccess()">
                          <icon-shield-off class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>完全访问</strong>
                            <span>不再询问，所有工具调用直接放行 <code class="acpOptionFlag">--dangerously-skip-permissions</code></span>
                          </span>
                          <icon-check v-if="fullAccess" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                      </div>
                    </template>
                  </div>
                </popoverPanel>
              </div>
            </div>
          </div>

          <!-- 右下角锚定发送/中止圆形按钮簇（与 Coda Harness harnessSendCluster 一致） -->
          <div class="harnessSendCluster">
            <actionButton
              v-if="busy && hasSendableDraft"
              class="sendButton stopButton"
              variant="brand"
              iconOnly
              compactTouch
              :aria-label="stopLabel"
              :title="stopLabel"
              @click="store.cancelTurn(session!.sessionId)">
              <icon-player-stop-filled :size="14" aria-hidden="true" />
            </actionButton>
            <actionButton
              class="sendButton"
              :variant="busy && !hasSendableDraft ? 'brand' : 'ink'"
              iconOnly
              compactTouch
              :disabled="slashMenuOrigin === 'empty' || (!busy && (store.loadingSession.value || switchingCollaboration || Boolean(dshSendBlock)))"
              :aria-label="sendButtonLabel"
              :title="sendButtonLabel"
              @click="onSendClusterClick">
              <icon-player-stop-filled v-if="busy && !hasSendableDraft" :size="14" aria-hidden="true" />
              <icon-arrow-up v-else :size="16" aria-hidden="true" />
            </actionButton>
          </div>
        </div>

        <input
          ref="imageInputRef"
          type="file"
          accept="image/*"
          class="acpHiddenInput"
          @change="onImageSelected" />
        <input
          ref="audioInputRef"
          type="file"
          accept="audio/*"
          class="acpHiddenInput"
          @change="onAudioSelected" />
      </div>
    </div>

    <modalDialog
      v-model="pathDialogOpen"
      :title="`设置 ${binaryName} 可执行路径`"
      width="440px"
      alignCenter>
      <div class="acpPathDialogBody">
        <div class="acpPathCurrent">
          <span class="acpPathLabel">当前生效路径</span>
          <code class="acpPathVal">{{ (isDsh || isCodex ? status?.binaryPath : status?.agyPath) || "自动探测" }}</code>
        </div>
        <textInput
          v-model="pathDraft"
          size="small"
          :placeholder="`留空自动探测 PATH 中的 ${binaryName}`"
          :aria-label="`${binaryName} 可执行文件绝对路径`"
          @keydown.enter.prevent="applyPathSettings" />
      </div>
      <template #footer>
        <actionButton variant="ghost" size="small" @click="pathDialogOpen = false">取消</actionButton>
        <actionButton variant="ink" size="small" :disabled="store.loadingStatus.value" @click="applyPathSettings">保存</actionButton>
      </template>
    </modalDialog>

    <component
      :is="imageEditor"
      v-if="imageEditor && editingDraftImage"
      v-model:open="editingDraftImage.open"
      :src="editingDraftImage.src"
      :title="editingDraftImage.label"
      :directory="directory"
      saveLabel="更新附件"
      :onSave="saveEditedDraftImage"
      @close="editingDraftImage = null" />
  </div>
</template>

<script setup lang="ts">
import { computed, h, nextTick, onBeforeUnmount, onMounted, reactive, ref, useId, watch } from "vue";
import type { SlashActionItem } from "@coda/contracts/agent/types";
import type {
  AcpConfigChoice,
  AcpConfigOption,
  AcpMessage,
  AcpPermissionOption,
  AcpPermissionRequest,
  AcpPromptAttachment,
  AcpSettingsUpdateRequest,
  AcpToolCall,
} from "@coda/contracts/harnessAcp";
import { thinkingLevelLabels, thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import {
  IconAlertTriangle,
  IconArrowUp,
  IconAt,
  IconBook,
  IconBox,
  IconBrowser,
  IconCheck,
  IconChevronDown,
  IconGitFork,
  IconListCheck,
  IconLogin,
  IconLogout,
  IconMusic,
  IconPaperclip,
  IconPhoto,
  IconPlayerStopFilled,
  IconPlus,
  IconShieldBolt,
  IconShieldCheck,
  IconShieldLock,
  IconShieldOff,
  IconShieldQuestion,
  IconServer,
  IconUsersGroup,
  IconSparkles,
  IconTerminal2,
} from "@tabler/icons-vue";
import { useHost, type HarnessFileDropEvent, type HarnessQuoteItem } from "../host";
import { acpVendorLabels, type AcpSessionStore } from "./acpSession";
import { keepAcpDraft, keepAcpDraftIfEmpty, sameDraftSession, takeAcpDraft, type AcpDraftTarget } from "./acpDrafts";
import acpModelMenu from "./acpModelMenu.vue";
import codexInline from "./codexInline.vue";
import { codexCommands, goalLabels, type CodexCommandName } from "./codexCommands";
import acpPlanDock from "./acpPlanDock.vue";
import acpQueueDock from "./acpQueueDock.vue";
import backToLatest from "../backToLatest.vue";
import sessionStart from "../sessionStart.vue";
import codexModelSetup from "./codexModelSetup.vue";
import dshGuide from "./dshGuide.vue";
import dshNoModels from "./dshNoModels.vue";
import { groupModelChoices, hasUsableModel, modelIconName } from "./acpModelChoices";
import acpQuestionCard from "./acpQuestionCard.vue";
import { insertTextareaText, replaceTextareaText, useAutoGrowTextarea, useComposerExpand } from "../rows/composerExpand";
import { useBottomFollow } from "../rows/useBottomFollow";
import fileMentionMenu from "../fileMentionMenu.vue";
import { hasMention, useFileMention } from "./fileMention";
import harnessProgress from "../rows/harnessProgress.vue";
import { classifyToolStatus, inspectCurrentTurn, type HarnessProgressStatus } from "../rows/harnessProgress";
import messageRows, { type MessageRowCapabilities } from "../rows/messageRows.vue";
import quoteTray from "../rows/quoteTray.vue";
import { formatQuotedPrompt, maxAttachedQuotes, quoteDedupKey } from "../rows/quoteReply";
import { diffView, extractThinkingSnippet, formatJson, hasArgs, shortPath, toolLabel, toolTarget, type RowMessage } from "../rows/toolMeta";

const props = defineProps<{
  directory: string;
  store: AcpSessionStore;
  slashActions: readonly SlashActionItem[];
}>();

const emit = defineEmits<{
  switchToCoda: [];
  switchToRemoteAgy: [];
  switchToRemoteCodex: [];
  sessionCreated: [sessionId: string];
  openFile: [path: string];
  /** 去设置的对应分类：`account`（登录 Coda 账号）或 `providers`（添加自定义供应商）。 */
  openSettings: [panel: "account" | "providers" | "kernels"];
}>();

const {
  remote,
  useWorkspaceFiles,
  toast,
  confirmDialog,
  components: { spinnerIcon, actionButton, dropdownMenu, dropdownItem, modalDialog, textInput, popoverPanel, thinkingSlider, modelIcon, glowField, imageEditor },
} = useHost();

const rootRef = ref<HTMLElement>();
const scrollRef = ref<HTMLElement>();
const messageListRef = ref<HTMLElement>();
const composerRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();
const imageInputRef = ref<HTMLInputElement>();
const audioInputRef = ref<HTMLInputElement>();
const fileMentionRef = ref<InstanceType<typeof fileMentionMenu>>();

const inputText = ref("");
const pathDraft = ref("");
const activeAuthMethod = ref("");
const pathDialogOpen = ref(false);
const modelPopOpen = ref(false);
const thinkingPopOpen = ref(false);
const modePopOpen = ref(false);
const usagePopOpen = ref(false);
const extraPopOpen = reactive<Record<string, boolean>>({});

const draggingAttachments = ref(false);
let attachmentDragDepth = 0;

// `mention`：由 @ 引用带上的附件在正文里对应的文字。
type DraftAttachment = { label: string; payload: AcpPromptAttachment; mention?: string };
const draftAttachments = ref<DraftAttachment[]>([]);
const draftQuotes = ref<HarnessQuoteItem[]>([]);
const editingDraftImage = ref<{ open: boolean; index: number; src: string; label: string } | null>(null);

function openDraftImageEditor(index: number) {
  const item = draftAttachments.value[index];
  if (!item || item.payload.type !== "image") return;
  editingDraftImage.value = {
    open: true,
    index,
    src: `data:${item.payload.mimeType};base64,${item.payload.data}`,
    label: item.label,
  };
}

async function saveEditedDraftImage(payload: { blob: Blob; mimeType: string }) {
  const current = editingDraftImage.value;
  if (!current) return;
  const item = draftAttachments.value[current.index];
  if (!item || item.payload.type !== "image") return;
  const dataUrl = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(reader.error ?? new Error("图片编码失败"));
    reader.readAsDataURL(payload.blob);
  });
  const base64 = dataUrl.includes(",") ? dataUrl.split(",")[1]! : dataUrl;
  item.payload = {
    ...item.payload,
    data: base64,
    mimeType: payload.mimeType || payload.blob.type || "image/png",
  };
}

const status = computed(() => props.store.status.value);
const session = computed(() => props.store.activeSession.value);
// 供应商（agy / dsh / codex）的界面名与可执行文件名：同一个会话视图按 `store.vendor` 显示对应文案。
const isDsh = computed(() => props.store.vendor === "dsh");
function switchRemote() {
  if (isCodex.value) emit("switchToRemoteCodex");
  else emit("switchToRemoteAgy");
}
const isCodex = computed(() => props.store.vendor === "codex");
const isGroupedModels = computed(() => isDsh.value || isCodex.value);
const isPresetPermissions = computed(() => isDsh.value || isCodex.value);
const vendorLabel = computed(() => acpVendorLabels[props.store.vendor]);
const binaryName = computed(() => props.store.vendor);
// 供应商能力（缺省当 agy 全有）：没有的部件（计划、提问表单、分叉、登录与退出登录等）不显示。
const features = computed(() => props.store.features.value);
const needsLogin = computed(() => features.value.auth && status.value?.authState === "authRequired");
// 会话里已有内容时失败原因只在输入框上方提示，不把可读的对话换成整页卡片；再发消息会重新启动内核。
const startBlocked = computed(() => Boolean(props.store.startError.value && !session.value?.messages.length));
const needsSetup = computed(() => {
  if (startBlocked.value) return true;
  if (!status.value) return props.store.loadingStatus.value;
  return !status.value.available || (isDsh.value && props.store.versionBlocked.value) || needsLogin.value;
});
const setupTitle = computed(() => status.value && !status.value.available
  ? `无法运行 ${binaryName.value}，请检查安装路径`
  : `无法连接 ${vendorLabel.value}`);
const setupReason = computed(() => (status.value && !status.value.available ? status.value.error : props.store.startError.value) ?? "");

async function retryStart() {
  await props.store.refreshStatus(true);
  await nextTick();
  // 登录状态由未知变为已登录时页面会补建草稿；dsh / codex 的登录状态可能一直没变，在这里补上。
  if (!isReady.value || status.value?.authState !== "authenticated" || !props.directory) return;
  if (props.store.activeSessionId.value || props.store.loadingSession.value) return;
  await props.store.createSession(props.directory);
}
// 不支持回合内追加输入（`dsh`）：回合进行中发的消息先排队，回合结束后自动发出。
const steeringQueued = computed(() => !features.value.steering);
// 回合进行中，或回合已结束但 agy 还有后台命令在跑、自己在接着输出。
const busy = computed(() => Boolean(session.value?.running || session.value?.background));
const forkingMessageId = ref<string>();
const rowCapabilities = computed<MessageRowCapabilities>(() => ({
  userCopy: true,
  assistantCopy: true,
  assistantFork: features.value.fork && status.value?.capabilities?.fork ? "latest" : false,
}));

async function onForkMessage(msg: RowMessage) {
  const current = session.value;
  if (!current || busy.value || props.store.loadingSession.value || forkingMessageId.value) return;
  forkingMessageId.value = msg.id;
  try {
    await props.store.forkSession(current.sessionId);
  } finally {
    forkingMessageId.value = undefined;
  }
}
const liveTps = computed(() => (busy.value ? props.store.liveTps(session.value?.sessionId) : null));
const isReady = computed(() => Boolean(
  status.value?.available
  && !startBlocked.value
  && !(features.value.auth && status.value.authState === "authRequired")
  && !props.store.versionBlocked.value,
));
const turnProgress = computed(() => {
  const current = session.value;
  if (!current || (!busy.value && !current.pendingPermissions.length && !current.pendingElicitations.length)) {
    return { toolCount: 0, runningTool: undefined, lastPart: undefined, turnStartedAt: undefined };
  }
  return inspectCurrentTurn(current.messages, Boolean(!current.running && current.background));
});
const progressStatus = computed<HarnessProgressStatus | null>(() => {
  const current = session.value;
  if (!current) return null;
  if (current.pendingPermissions.length) return { kind: "asking", text: "等你授权…" };
  if (current.pendingElicitations.length) return { kind: "asking", text: "等你回答…" };
  if (!busy.value) return null;
  if (current.focus) return { kind: "thinking", text: current.focus };
  const { runningTool, lastPart } = turnProgress.value;
  if (runningTool) {
    const base = classifyToolStatus(runningTool);
    const target = toolTarget(runningTool, current.directory || props.directory);
    if (target) {
      const compactTarget = target.length > 36 ? `${target.slice(0, 36)}…` : target;
      return { kind: base.kind, text: `${base.text.replace(/…+$/, "")} · ${compactTarget}` };
    }
    return base;
  }
  if (!current.running && current.background) return { kind: "running", text: "正在后台执行…" };
  if (lastPart?.type === "text" && lastPart.text) return { kind: "writing", text: "正在回复…" };
  if (lastPart?.type === "thinking" && lastPart.text) {
    const snippet = extractThinkingSnippet(lastPart.text);
    if (snippet?.text) {
      const compact = snippet.text.length > 44 ? `${snippet.text.slice(0, 44)}…` : snippet.text;
      return { kind: "thinking", text: compact };
    }
  }
  return { kind: "thinking", text: "正在思考…" };
});

const stopReasonNotice = computed<{ text: string; tone: "warning" | "muted" } | null>(() => {
  const reason = session.value?.stopReason;
  if (!reason || reason === "end_turn") return null;
  if (reason === "max_tokens") return { text: "已达到单轮输出长度上限，可继续发送消息续写。", tone: "warning" };
  if (reason === "max_turn_requests") return { text: "已达到单轮最大步骤次数上限，可发送消息继续。", tone: "warning" };
  if (reason === "refusal") return { text: "模型拒绝了本次请求。", tone: "warning" };
  if (reason === "cancelled") return { text: "已停止生成", tone: "muted" };
  return null;
});

const ringCircumference = 2 * Math.PI * 7;
const hasUsageInfo = computed(() => Boolean(
  (session.value?.contextUsage && session.value.contextUsage.size > 0)
  || session.value?.usage?.totalTokens,
));
const contextPercent = computed(() => {
  const ctx = session.value?.contextUsage;
  if (!ctx || ctx.size <= 0) return 0;
  return Math.min(100, Math.max(0, (ctx.used / ctx.size) * 100));
});
const contextRingColor = computed(() =>
  contextPercent.value >= 90 ? "var(--uiDangerIcon)" : contextPercent.value >= 75 ? "var(--uiWarningIcon)" : "var(--uiBrand)",
);
const contextRingOffset = computed(() =>
  ringCircumference * (1 - Math.min(100, contextPercent.value) / 100),
);
const contextUsageAriaLabel = computed(() => {
  const ctx = session.value?.contextUsage;
  if (ctx && ctx.size > 0) return `上下文用量 ${contextPercent.value.toFixed(1)}%（${ctx.used.toLocaleString()} / ${ctx.size.toLocaleString()} tok）`;
  const total = session.value?.usage?.totalTokens;
  return total ? `本会话累计 ${formatTokens(total)} tok` : "查看上下文用量";
});
const cacheHitSuffix = computed(() => {
  const usage = session.value?.usage;
  if (!usage || !usage.cachedReadTokens) return "";
  const totalIn = usage.inputTokens + usage.cachedReadTokens;
  if (totalIn <= 0) return "";
  return `（命中 ${((usage.cachedReadTokens / totalIn) * 100).toFixed(0)}%）`;
});
const activeTierName = computed(() => session.value?.tier?.name || status.value?.tier?.name || "");

const configOptions = computed<AcpConfigOption[]>(() => session.value?.configOptions ?? []);
const modelOption = computed(() => configOptions.value.find(opt => opt.id === "model" || opt.category === "model"));
const canAttachAudio = computed(() => {
  const caps = status.value?.promptCapabilities;
  return caps?.audio && (!isCodex.value || caps.audioModels?.includes(modelOption.value?.currentValue ?? ""));
});
const thinkingOption = computed(() => configOptions.value.find(opt => opt.id === "thought_level" || opt.category === "thought_level"));
const modeOption = computed(() => configOptions.value.find(opt => opt.id === "mode" || opt.category === "mode"));
const extraConfigOptions = computed(() =>
  configOptions.value.filter(opt => opt !== modelOption.value && opt !== thinkingOption.value && opt !== modeOption.value),
);

// 模型弹层分区：用来判断所选模型是否已不在 Coda 目录、会话里还有没有能选的模型（`dsh` / `codex`）。
const modelSections = computed(() =>
  isGroupedModels.value && modelOption.value
    ? groupModelChoices(
        modelOption.value,
        session.value?.router,
        props.store.vendor,
        isCodex.value && !status.value?.capabilities?.logout,
      )
    : [],
);
const currentModelStale = computed(() => modelSections.value.some(section => section.rows.some(row => row.stale)));
const noUsableModels = computed(() =>
  isGroupedModels.value
  && isReady.value
  && Boolean(session.value)
  && !props.store.loadingSession.value
  && !hasUsableModel(modelSections.value),
);
// `dsh` / `codex` 的模型选项值是 JSON 编码的 ["路由","模型"]：图标按真实模型 ID 取，发回后端仍用原值。
const modelIconId = (value: string) => (isGroupedModels.value ? modelIconName(value) : value);

function recheckModels() {
  if (session.value) void props.store.refreshCatalog(session.value.sessionId);
}

// 打开模型弹层时顺带让后端重算一次模型目录（`dsh` / `codex`）。
watch(modelPopOpen, open => {
  if (open && isGroupedModels.value && session.value) void props.store.refreshCatalog(session.value.sessionId);
});

function onCodexQuickLogin() {
  modelPopOpen.value = false;
  void onAuthenticate("chatgpt");
}

function openAuthChallengeUrl() {
  const url = props.store.authChallenge.value?.authUrl || props.store.authChallenge.value?.verificationUrl;
  if (url) void useHost().remote.openExternal(url).catch(() => undefined);
}

function onOpenSettings(panel: "account" | "providers" | "kernels") {
  modelPopOpen.value = false;
  emit("openSettings", panel);
}

// 排队中的消息（按会话）：撤回填回输入框，删除直接丢弃，暂停后可手动继续发送。
const queuedItems = computed(() => (session.value ? props.store.queuedPrompts(session.value.sessionId) : []));
const queuePause = computed(() => (session.value ? props.store.queuePauses[session.value.sessionId] : undefined));

function onWithdrawQueued(id: string) {
  const sessionId = session.value?.sessionId;
  const item = sessionId ? props.store.takeQueued(sessionId, id) : undefined;
  if (!item) return;
  inputText.value = inputText.value.trim() ? `${item.draft.text.trimEnd()}\n\n${inputText.value}` : item.draft.text;
  draftAttachments.value = [...item.draft.attachments, ...draftAttachments.value];
  draftQuotes.value = [...(item.draft.quotes ?? []).map(quote => ({ ...quote })), ...draftQuotes.value].slice(0, maxAttachedQuotes);
  expandComposer(true);
  void nextTick(() => textareaRef.value?.focus());
}

function onRemoveQueued(id: string) {
  const sessionId = session.value?.sessionId;
  if (sessionId) props.store.takeQueued(sessionId, id);
}

function onResumeQueue() {
  const sessionId = session.value?.sessionId;
  if (sessionId) props.store.resumeQueue(sessionId);
}

const validThinkingSet = new Set<string>(thinkingLevels);

function normalizeThinkingLevel(raw: string): ThinkingLevel | null {
  const key = raw.trim().toLowerCase().replace(/[\s-]+/g, "_");
  if (validThinkingSet.has(key)) return key as ThinkingLevel;
  if (key === "none" || key === "disabled" || key === "false") return "off";
  if (key === "min") return "minimal";
  if (key === "med" || key === "normal" || key === "default") return "medium";
  if (key === "very_high" || key === "extra_high") return "xhigh";
  return null;
}

// 强度选项里的空值项（dsh 的 "Provider default"）对应滑块的「默认」位置：不参与档位判断，选中时原样发回空值。
const thinkingSliderState = computed(() => {
  const opt = thinkingOption.value;
  if (!opt || !opt.options.length) return null;
  const levels: ThinkingLevel[] = [];
  const levelToRaw = new Map<ThinkingLevel, string>();
  let defaultRaw: string | undefined;
  for (const choice of opt.options) {
    if (!choice.value.trim()) {
      defaultRaw = choice.value;
      continue;
    }
    const normalized = normalizeThinkingLevel(choice.value);
    if (!normalized || levelToRaw.has(normalized)) return null;
    levels.push(normalized);
    levelToRaw.set(normalized, choice.value);
  }
  if (!levels.length) return null;
  const current = !opt.currentValue.trim() && defaultRaw !== undefined
    ? ""
    : (normalizeThinkingLevel(opt.currentValue) ?? levels[0] ?? "medium");
  return { levels, current, levelToRaw, defaultRaw };
});

async function onCommitThinkingLevel(level: string) {
  const opt = thinkingOption.value;
  const state = thinkingSliderState.value;
  if (!opt || !state) return;
  const raw = level === "" ? state.defaultRaw : state.levelToRaw.get(level as ThinkingLevel);
  if (raw === undefined || raw === opt.currentValue) return;
  await onChangeConfig(opt.id, raw);
}

const primaryAuthMethods = computed(() => {
  const list = status.value?.authMethods ?? [];
  if (list.length) return list;
  return [
    { id: "oauth-personal", name: "Log in with Google", description: "" },
    { id: "oauth-business", name: "Log in with Gemini Enterprise", description: "" },
  ];
});
const primaryOauthMethod = computed(() =>
  primaryAuthMethods.value.find(m => m.id === "oauth-personal") ?? primaryAuthMethods.value[0],
);
const secondaryAuthMethods = computed(() =>
  primaryAuthMethods.value.filter(m => m.id !== primaryOauthMethod.value?.id),
);

let commandSerial = 0;
const codexCommand = ref<{ serial: number; id: string; name: CodexCommandName; seed: string }>();
const goal = computed(() => session.value && props.store.codexGoals[session.value.sessionId]);
watch(() => [props.directory, session.value?.sessionId, session.value?.codexWriterBusy], () => {
  codexCommand.value = undefined;
  if (isCodex.value && session.value && !session.value.codexWriterBusy && !props.store.isDraft(session.value.sessionId)) {
    void props.store.refreshGoal(session.value.sessionId);
  }
}, { immediate: true });

async function pauseGoal() {
  if (!session.value) return;
  try {
    await props.store.codexAction(session.value.sessionId, { action: "changeGoal", status: "paused" });
  } catch (err) {
    toast.error(err instanceof Error ? err.message : "未能暂停目标");
  }
}

async function openCodex(name: CodexCommandName, seed = "") {
  if (!isCodex.value || props.store.loadingSession.value) return;
  const directory = props.directory;
  const current = session.value ?? await props.store.createSession(directory);
  if (!current || props.directory !== directory || current.sessionId !== props.store.activeSessionId.value) return;
  await nextTick();
  codexCommand.value = { serial: ++commandSerial, id: current.sessionId, name, seed };
}

const codexShortcuts = computed(() => {
  const mode = extraConfigOptions.value.find(opt => opt.id === "collaborationMode");
  return [
    { name: "model", title: "切换模型", available: Boolean(modelOption.value), run: () => { modelPopOpen.value = true; } },
    { name: "permissions", title: "调整权限", available: Boolean(modeOption.value), run: () => { modePopOpen.value = true; } },
    { name: "status", title: "查看上下文用量", available: hasUsageInfo.value, run: () => { usagePopOpen.value = true; } },
    { name: "fork", title: "分叉当前对话", available: Boolean(!busy.value && session.value?.messages.length && features.value.fork), run: () => onPlusCommand("fork") },
    { name: "plan", title: "切换到计划模式", available: Boolean(mode && !busy.value), run: () => { void onChangeConfig("collaborationMode", "plan"); } },
    { name: "default", title: "回到默认模式", available: Boolean(mode?.currentValue === "plan" && !busy.value), run: () => { void onChangeConfig("collaborationMode", "default"); } },
  ].filter(item => item.available);
});

type SlashOption = { shortcut?: () => void; native?: CodexCommandName; key: string; name: string; description?: string; hint?: string; action?: SlashActionItem };
const slashListId = useId();
const slashDismissed = ref(false);
// 从空输入框打开时，自动插入的 / 及其筛选词只用于菜单；Esc 回到进入前的空草稿。
const slashMenuOrigin = ref<"empty" | "draft">();
const bareSlash = /^\/([^\s/]*)$/;
const bareSkill = /^\$([^\s/]*)$/;
const commandPrefix = (cmd: SlashOption) => (isCodex.value && !cmd.action && !cmd.native && !cmd.shortcut ? "$" : "/");
const activeSlashKey = ref("");
function commandRank(name: string, query: string) {
  const lower = name.toLowerCase();
  if (lower === query) return 0;
  return lower.startsWith(query) ? 1 : 2;
}

const matchingCommands = computed<SlashOption[]>(() => {
  const skill = isCodex.value && slashMenuOrigin.value !== "draft" && bareSkill.exec(inputText.value);
  const match = skill || bareSlash.exec(inputText.value);
  if ((!match && !slashMenuOrigin.value) || slashDismissed.value || fileMention.query.value !== undefined) return [];
  const query = match?.[1]?.toLowerCase() ?? "";
  const commands = (session.value?.commands ?? [])
    .filter(cmd => cmd.name.toLowerCase().includes(query))
    .map(cmd => ({ ...cmd, key: `acp:${cmd.name}` }));
  const actions = (skill ? [] : props.slashActions)
    .filter(item => `${item.name} ${item.title} ${item.description} ${item.keywords}`.toLowerCase().includes(query))
    .map(action => ({ key: `action:${action.name}`, name: action.name, description: action.title, action }));
  const native = isCodex.value && !skill ? codexCommands
    .filter(item => item.name.includes(query) || item.title.includes(query))
    .map(item => ({ key: `codex:${item.name}`, name: item.name, description: item.title, native: item.name })) : [];
  const shortcuts = isCodex.value && !skill ? codexShortcuts.value
    .filter(item => item.name.includes(query) || item.title.includes(query))
    .map(item => ({ key: `codex:${item.name}`, name: item.name, description: item.title, shortcut: item.run })) : [];
  return [...native, ...shortcuts, ...commands, ...actions].sort((a, b) => commandRank(a.name, query) - commandRank(b.name, query));
});
const activeSlashIndex = computed(() => Math.max(0, matchingCommands.value.findIndex(item => item.key === activeSlashKey.value)));
watch(inputText, value => {
  if (slashMenuOrigin.value !== "empty" || !bareSlash.test(value)) slashMenuOrigin.value = undefined;
  slashDismissed.value = false;
  activeSlashKey.value = "";
}, { flush: "sync" });

const fileMention = useFileMention(textareaRef, inputText);
// 从正文里删掉引用时，一并移除它带上的附件。
watch(inputText, text => {
  if (draftAttachments.value.some(item => item.mention && !hasMention(text, item.mention))) {
    draftAttachments.value = draftAttachments.value.filter(item => !item.mention || hasMention(text, item.mention));
  }
});

// 「调用斜线命令」入口：dsh 只在会话给了命令时显示（输入 / 仍可调用 Harness 自己的面板动作）。
const showSlashEntry = computed(() => !isDsh.value || Boolean(session.value?.commands?.length));

const hasQuoteReply = computed(() => draftQuotes.value.some(item => Boolean(item.reply?.trim())));
const hasSendableDraft = computed(() => Boolean(inputText.value.trim() || draftAttachments.value.length || hasQuoteReply.value));
// dsh / codex 没有能用的模型、或所选模型已不在目录时发出去只会被后端 403：禁用发送并在输入框写明原因。
const dshSendBlock = computed(() => {
  if (session.value?.codexWriterBusy) return "只读历史，重新连接后可发送消息";
  if (!isGroupedModels.value || !isReady.value || !session.value || props.store.loadingSession.value) return "";
  if (noUsableModels.value) return session.value.router?.state === "pending" ? "正在连接 Coda 模型路由…" : "还没有可用的模型";
  if (currentModelStale.value) return "所选模型已不可用，请重新选择模型";
  return "";
});
const switchingCollaboration = ref(false);
const canSend = computed(() =>
  Boolean(slashMenuOrigin.value !== "empty" && isReady.value && !props.store.loadingSession.value && !switchingCollaboration.value && hasSendableDraft.value && !dshSendBlock.value),
);

const hasDraftContent = computed(() => Boolean(hasSendableDraft.value || draftQuotes.value.length));
const hasAnyOpenPopover = computed(() =>
  fileMention.query.value !== undefined
  || pathDialogOpen.value
  || modelPopOpen.value
  || thinkingPopOpen.value
  || modePopOpen.value
  || usagePopOpen.value
  || Object.values(extraPopOpen).some(Boolean),
);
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
  keepOpen: () => hasDraftContent.value || hasAnyOpenPopover.value || matchingCommands.value.length > 0 || draggingAttachments.value,
  popoverOpen: () => hasAnyOpenPopover.value || matchingCommands.value.length > 0,
  disabled: () => props.store.loadingSession.value,
});

// 回合结束后仍在后台执行：停止会让 agy 结束它的后台命令。
const stopLabel = computed(() => (session.value?.running ? "停止生成" : "停止后台任务"));
const sendButtonLabel = computed(() => {
  if (busy.value && !hasSendableDraft.value) return stopLabel.value;
  if (dshSendBlock.value) return dshSendBlock.value;
  if (session.value?.running) return steeringQueued.value ? "加入排队，回合结束后自动发送" : "发送插话引导";
  return "发送消息";
});

const adjustTextareaHeight = useAutoGrowTextarea(textareaRef, inputText);

// 输入框草稿跟着会话走（见 acpDrafts.ts）：本组件只有一个输入框，换会话时存下旧会话的、换上新会话的。
// 按选中的会话 id 记：选中的会话还在载入（本页尚无内容）时也算它的，不把输入框当成新对话。
const draftTarget = computed<AcpDraftTarget>(() => {
  const sessionId = props.store.activeSessionId.value;
  const current = session.value;
  return {
    vendor: props.store.vendor,
    directory: current?.directory || props.directory,
    sessionId,
    fresh: !sessionId || (props.store.isDraft(sessionId) && !current?.messages.length),
  };
});

function keepInputDraft(target: AcpDraftTarget) {
  keepAcpDraft(target, {
    text: slashMenuOrigin.value === "empty" ? "" : inputText.value,
    attachments: [...draftAttachments.value],
    quotes: draftQuotes.value.map(item => ({ ...item })),
  });
}

function restoreInputDraft(target: AcpDraftTarget) {
  slashMenuOrigin.value = undefined;
  slashDismissed.value = false;
  activeSlashKey.value = "";
  const draft = takeAcpDraft(target);
  inputText.value = draft?.text ?? "";
  draftAttachments.value = draft?.attachments ?? [];
  draftQuotes.value = draft?.quotes?.map(item => ({ ...item })) ?? [];
}

watch(draftTarget, (next, previous) => {
  if (sameDraftSession(next, previous)) return;
  keepInputDraft(previous);
  restoreInputDraft(next);
});

onMounted(() => restoreInputDraft(draftTarget.value));

function currentOptionLabel(opt: AcpConfigOption): string {
  return opt.options.find(item => item.value === opt.currentValue)?.name ?? opt.currentValue;
}

// dsh / codex 的强度选项：空值项显示「默认」，英文档位名（off / low / xhigh…）换成滑块用的中文档位名；其余原样。
function thinkingChoiceLabel(choice: AcpConfigChoice): string {
  if (!isGroupedModels.value) return choice.name;
  if (!choice.value.trim()) return "默认";
  const level = normalizeThinkingLevel(choice.value);
  return level && /^[a-z][a-z\s_-]*$/i.test(choice.name) ? thinkingLevelLabels[level] : choice.name;
}

const currentThinkingLabel = computed(() => {
  const opt = thinkingOption.value;
  if (!opt) return "";
  const hit = opt.options.find(item => item.value === opt.currentValue);
  return hit ? thinkingChoiceLabel(hit) : thinkingChoiceLabel({ value: opt.currentValue, name: opt.currentValue });
});

function shortThinkingLabel(raw: string): string {
  return raw.replace(/^Thinking\s*[-·:]?\s*/i, "").trim() || raw;
}

function isBroadMode(value: string): boolean {
  const v = value.toLowerCase();
  return v.includes("full") || v.includes("bypass") || v.includes("yolo");
}

// agy 会话模式的中文名与说明（取自 Antigravity CLI 官方文档）；不认识的模式照用 agy 给的名称与说明。
const modeCopies: Record<string, { label: string; description: string }> = {
  default: { label: "默认", description: "改文件前先审 Diff，运行命令前先询问" },
  "accept-edits": { label: "自动接受编辑", description: "工作区里的文件改动直接通过，运行命令仍会询问" },
  auto: { label: "自动", description: "编辑直接通过，命令在沙盒里运行，要出沙盒时由审查器判断；需终端沙盒与个人账号" },
  plan: { label: "规划", description: "先分析并列出步骤，再动手写代码" },
  // DeepSeek Harness / Codex 的权限预设；用户自定义的预设按后端给的名称显示。
  "read-only": { label: "只读", description: "只能读文件，写文件会被沙箱拦下" },
  "workspace-write": { label: "工作区可写", description: "工作区内读写与命令按规则执行，越界操作被沙箱拦下后再向你申请" },
  "workspace-auto": { label: "工作区自动放行", description: "工作区内读写与命令直接执行，不再逐次询问，仍受工作区沙箱约束" },
  "danger-full-access": { label: "完全访问", description: "不再限制也不再询问，工具调用直接执行" },
};

function modeCopy(choice: AcpConfigChoice): { label: string; description: string } {
  const known = modeCopies[choice.value];
  return { label: known?.label ?? choice.name, description: known?.description ?? choice.description ?? "" };
}

function modeIcon(value: string) {
  const v = value.toLowerCase();
  if (isBroadMode(v)) return IconShieldOff;
  if (v === "read-only") return IconShieldLock;
  if (v === "workspace-write") return IconShieldCheck;
  if (v === "workspace-auto") return IconShieldBolt;
  if (v === "plan") return IconListCheck;
  if (v === "auto") return IconShieldBolt;
  if (v.includes("auto") || v.includes("accept")) return IconShieldCheck;
  return IconShieldQuestion;
}

const sandbox = computed(() => Boolean(status.value?.sandbox));
// agy 的完全访问是进程启动参数；dsh / codex 的是会话权限预设。
const dshFullAccessPreset = "danger-full-access";
const fullAccess = computed(() =>
  isPresetPermissions.value ? modeOption.value?.currentValue === dshFullAccessPreset : Boolean(status.value?.fullAccess),
);
const dshPresetChoices = computed(() => modeOption.value?.options.filter(choice => choice.value !== dshFullAccessPreset) ?? []);
const dshFullAccessChoice = computed(() => modeOption.value?.options.find(choice => choice.value === dshFullAccessPreset));
const permissionWarn = computed(() => fullAccess.value || isBroadMode(modeOption.value?.currentValue ?? ""));
const permissionSummary = computed(() => {
  const option = modeOption.value;
  const current = option?.options.find(choice => choice.value === option.currentValue);
  if (isPresetPermissions.value) return current ? modeCopy(current).label : `由 ${vendorLabel.value} 决定`;
  const mode = current ? modeCopy(current).label : "按 agy 本机规则";
  return fullAccess.value ? `完全访问（会话模式：${mode}）` : mode;
});

// 终端沙盒与完全访问是 agy 进程的启动参数：切换要重启 agy，之后把当前会话接回新进程。
async function restartAgy(patch: AcpSettingsUpdateRequest, title: string, message: string, confirmText: string, type: "warning" | "info") {
  modePopOpen.value = false;
  const running = props.store.busyIds.value.length > 0;
  const confirmed = await confirmDialog
    .confirm(running ? `${message}\n\n正在进行的回合与后台任务会被中断。` : message, title, {
      type,
      confirmButtonText: confirmText,
      cancelButtonText: "取消",
    })
    .catch(() => null);
  if (!confirmed) return;
  if (await props.store.saveSettings(patch)) await props.store.rebindAfterRestart(props.directory);
}

function toggleSandbox() {
  const next = !sandbox.value;
  void restartAgy(
    { sandbox: next },
    next ? "开启终端沙盒" : "关闭终端沙盒",
    next
      ? "开启后 agy 的终端命令在受限沙盒里运行（--sandbox）。切换会重启 agy，当前会话随后自动重新载入。"
      : "关闭后 agy 的终端命令不再受沙盒限制，「自动」模式也会不可用。切换会重启 agy，当前会话随后自动重新载入。",
    next ? "开启" : "关闭",
    "info",
  );
}

function toggleFullAccess() {
  const next = !fullAccess.value;
  void restartAgy(
    { fullAccess: next },
    next ? "开启完全访问？" : "关闭完全访问",
    next
      ? "开启后 agy 以 --dangerously-skip-permissions 运行：改文件、运行命令、联网等所有工具调用都直接放行，Coda 不再弹出授权卡，会话读过远端 VPS 内容后的提醒也不会出现；只有系统黑名单里的命令仍会被拦下。官方建议只在沙盒或可随时丢弃的环境里这样用。远程工具包需要主人授权的操作仍由 Coda 授权卡把关。切换会重启 agy，当前会话随后自动重新载入。"
      : "关闭后恢复逐项授权，agy 每次要改文件或运行命令都会先问你。切换会重启 agy，当前会话随后自动重新载入。",
    next ? "开启完全访问" : "关闭",
    next ? "warning" : "info",
  );
}

// 选权限预设：切换走会话配置项（后端经模型桥下发给 dsh）；成功后记住这个非完全访问的预设。
async function pickDshPreset(value: string) {
  modePopOpen.value = false;
  const option = modeOption.value;
  const current = session.value;
  if (!current || !option || value === option.currentValue) return;
  if (await props.store.setConfig(current.sessionId, option.id, value)) {
    void props.store.saveSettings({ preset: value }, { quiet: true });
  }
}

// 完全访问的确认文案：一句结论、几条影响、两句建议，按短句列出（弹窗只有 300px 宽，整段读不动）。
const dshFullAccessWarning = () => h("div", { style: { textAlign: "left" } }, [
  h("p", { style: { margin: "0 0 6px" } }, "开启后将不再询问："),
  h("ul", { style: { margin: "0 0 8px", paddingLeft: "18px" } }, [
    h("li", "越界写文件与命令直接执行"),
    h("li", "Coda 不再弹出授权卡"),
    h("li", "读过远端或网页内容后不再提醒"),
    h("li", "远程工具包等仍由授权卡把关"),
  ]),
  h("p", { style: { margin: "0" } }, "建议只在沙箱或可丢弃的环境使用。"),
  h("p", { style: { margin: "0" } }, "只作用于当前会话，重新打开后恢复为记住的预设。"),
]);

async function toggleDshFullAccess() {
  modePopOpen.value = false;
  const option = modeOption.value;
  const full = dshFullAccessChoice.value;
  const current = session.value;
  if (!current || !option || !full) return;
  if (fullAccess.value) {
    // 关闭：回到记住的预设，没有记住的就用 dsh 默认的工作区可写。
    const remembered = status.value?.preset;
    const back = dshPresetChoices.value.find(choice => choice.value === remembered)
      ?? dshPresetChoices.value.find(choice => choice.value === "workspace-write")
      ?? dshPresetChoices.value[0];
    if (back) await pickDshPreset(back.value);
    return;
  }
  const confirmed = await confirmDialog
    .confirm(dshFullAccessWarning(), "开启完全访问？", { type: "warning", confirmButtonText: "开启完全访问", cancelButtonText: "取消" })
    .catch(() => null);
  if (!confirmed) return;
  // 完全访问只切本会话，不写进设置：不随记忆带到别的会话，也不在重新打开时自动恢复（§4.6、DS-C6）。
  await props.store.setConfig(current.sessionId, option.id, full.value);
}

async function pickConfigOption(configId: string, value: string, kind: string) {
  if (kind === "model") modelPopOpen.value = false;
  else if (kind === "thinking") thinkingPopOpen.value = false;
  else if (kind === "mode") modePopOpen.value = false;
  else extraPopOpen[kind] = false;
  await onChangeConfig(configId, value);
}

function onPlusCommand(command: string | number) {
  expandComposer(false);
  if (isCodex.value && (command === "review" || command === "goal")) {
    void openCodex(command);
    return;
  }
  if (command === "image") {
    imageInputRef.value?.click();
    return;
  }
  if (command === "audio") {
    audioInputRef.value?.click();
    return;
  }
  if (command === "fork") {
    if (session.value) void props.store.forkSession(session.value.sessionId);
    return;
  }
  if (command === "loginCodex") {
    void onAuthenticate("chatgpt");
    return;
  }
  if (command === "logout") {
    void onLogout();
    return;
  }
  if (command === "file") {
    void nextTick(fileMention.open);
    return;
  }
  if (command === "slash") {
    if (!inputText.value) {
      inputText.value = "/";
      slashMenuOrigin.value = "empty";
    } else if (slashMenuOrigin.value !== "empty") {
      slashMenuOrigin.value = "draft";
    }
    slashDismissed.value = false;
    activeSlashKey.value = "";
    void nextTick(() => textareaRef.value?.focus());
    return;
  }
  if (command === "binaryPath") {
    pathDraft.value = status.value?.configuredPath ?? "";
    pathDialogOpen.value = true;
    return;
  }
  if (command === "remoteToolkit") void toggleRemoteToolkit();
  if (command === "workspaceToolkit") void toggleWorkspaceToolkit();
  if (command === "browserToolkit") void toggleBrowserToolkit();
}

// 受控浏览器工具包注入（`coda-browser`）：只影响之后新建或载入的会话；调用后自动触发会话污点护栏，
// 会话内嵌小窗展示实时画面、点击可在右侧边栏打开「浏览器」栏。
function toggleBrowserToolkit() {
  return props.store.saveSettings({ browserToolkit: !(status.value?.browserToolkit ?? true) });
}

// Coda for Work 协作空间工具包注入（workWorkspaceToolkitDesign §6）：同样只影响之后新建或载入的会话；
// 删除、公开分享、开启调研等高风险操作在 Coda 桌面弹卡确认，Work 未下载时不注入。
function toggleWorkspaceToolkit() {
  return props.store.saveSettings({ workspaceToolkit: !status.value?.workspaceToolkit });
}

// 远程 VPS 工具包注入（A-D11）：只影响之后新建或载入的会话，已打开的会话保持原样；需授权的操作在 Coda 弹卡确认。
function toggleRemoteToolkit() {
  return props.store.saveSettings({ remoteToolkit: !status.value?.remoteToolkit });
}

function resetDrag() {
  attachmentDragDepth = 0;
  draggingAttachments.value = false;
}

function onDragEnter(event: DragEvent) {
  if (!status.value?.promptCapabilities?.image || !event.dataTransfer?.types.includes("Files")) return;
  attachmentDragDepth += 1;
  onDragOver(event);
}

function onDragOver(event: DragEvent) {
  if (!status.value?.promptCapabilities?.image || !event.dataTransfer?.types.includes("Files")) return;
  event.preventDefault();
  event.stopPropagation();
  draggingAttachments.value = true;
  event.dataTransfer.dropEffect = "copy";
}

function onDragLeave(event: DragEvent) {
  if (!attachmentDragDepth) return;
  event.stopPropagation();
  if (--attachmentDragDepth === 0) resetDrag();
}

function onDropFiles(event: DragEvent) {
  resetDrag();
  if (!status.value?.promptCapabilities?.image) return;
  const files = Array.from(event.dataTransfer?.files ?? []).filter(file => file.type.startsWith("image/"));
  if (!files.length) return;
  event.preventDefault();
  event.stopPropagation();
  for (const file of files) readImageFile(file);
  expandComposer(true);
}

const imageMimeByExt: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  bmp: "image/bmp",
  avif: "image/avif",
  apng: "image/apng",
  svg: "image/svg+xml",
  ico: "image/x-icon",
};

function isShellDropTarget(event: HarnessFileDropEvent): boolean {
  if (!isReady.value || !status.value?.promptCapabilities?.image || !rootRef.value) return false;
  const ratio = window.devicePixelRatio || 1;
  const element = document.elementFromPoint(event.x / ratio, event.y / ratio);
  return Boolean(element && rootRef.value.contains(element));
}

async function attachDroppedPaths(paths: string[]) {
  if (!status.value?.promptCapabilities?.image) return;
  const workspaceDir = session.value?.directory || props.directory;
  if (!workspaceDir) return;
  const files = useWorkspaceFiles(workspaceDir);
  if (!files.importLocal) return;
  let added = 0;
  for (const rawPath of paths) {
    if (unmounted) return;
    const name = rawPath.split(/[\\/]/).filter(Boolean).pop() ?? rawPath;
    const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
    const imgMime = imageMimeByExt[ext];
    if (!imgMime) continue;
    const tempDir = `codaDropTmp-${crypto.randomUUID()}`;
    let created = false;
    try {
      await files.mkdir(tempDir);
      created = true;
      const copied = await files.importLocal(rawPath, `${tempDir}/${crypto.randomUUID()}.${ext}`);
      if (!copied.size || copied.size > 12 * 1024 * 1024) {
        toast.error(copied.size > 12 * 1024 * 1024 ? "图片超过 12 MiB 上限" : `无法读取图片：${name}`);
        continue;
      }
      const buf = await files.read(copied.path);
      if (unmounted) return;
      readImageFile(new File([buf], name, { type: imgMime }));
      added += 1;
    } catch {
      if (!unmounted) toast.error(`无法读取图片：${name}`);
    } finally {
      if (created) await files.remove(tempDir, true).catch(() => {});
    }
  }
  if (added > 0) expandComposer(true);
}

let shellDropPaths: string[] = [];

function handleShellFileDrop(event: HarnessFileDropEvent) {
  if (event.phase === "enter") shellDropPaths = event.paths;
  if (event.phase === "leave") {
    shellDropPaths = [];
    resetDrag();
    return;
  }
  if (event.phase === "drop") {
    const hit = isShellDropTarget(event);
    const paths = event.paths.length ? event.paths : shellDropPaths;
    shellDropPaths = [];
    resetDrag();
    if (hit && paths.length) void attachDroppedPaths(paths);
    return;
  }
  draggingAttachments.value = isShellDropTarget(event);
}

let stopFileDrop: (() => void) | undefined;
const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchParams = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : undefined;
const isLinuxWindow = isLinux && searchParams?.get("desktop") === "1" && searchParams.get("remote") !== "1";

onMounted(() => {
  if (isLinuxWindow) {
    stopFileDrop = remote?.onFileDrop?.(handleShellFileDrop);
  }
});

function onSendClusterClick() {
  if (busy.value && session.value && !hasSendableDraft.value) {
    void props.store.cancelTurn(session.value.sessionId);
    return;
  }
  if (!composerExpanded.value) {
    expandComposer(true);
    return;
  }
  void onSubmit();
}

let unmounted = false;

onBeforeUnmount(() => {
  unmounted = true;
  stopFileDrop?.();
  stopFileDrop = undefined;
  keepInputDraft(draftTarget.value);
});

watch(
  status,
  next => {
    if (!next) return;
    pathDraft.value = next.configuredPath ?? "";
  },
  { immediate: true },
);

// 贴底跟随（与 Coda / 远程 TUI 内核一致）：点进或切换会话默认滚到最底展示最新消息；
// 停在底部附近时回复、思考、工具步骤与权限卡增高自动跟随，往上滚立即解除跟随。
const { following, scrollToEnd, pinToBottom, onScroll } = useBottomFollow({
  scrollRef,
  contentRef: messageListRef,
});

watch(
  () => [props.store.activeSessionId.value, session.value?.sessionId] as const,
  () => {
    pinToBottom();
  },
  { immediate: true, flush: "post" },
);

watch(
  () => props.store.loadingSession.value,
  (loading, previous) => {
    if (!loading && previous && following.value) pinToBottom();
  },
  { flush: "post" },
);

watch(
  () => [
    session.value?.messages.length,
    session.value?.pendingPermissions.length,
    session.value?.pendingElicitations.length,
    busy.value,
  ] as const,
  () => {
    if (following.value) scrollToEnd();
  },
  { flush: "post" },
);

function authMethodLabel(id: string, fallback: string): string {
  if (id === "oauth-personal") return "使用 Google 登录";
  if (id === "oauth-business") return "使用 Gemini Enterprise 登录";
  if (id === "terminal-login") return "终端贴码登录";
  if (id === "gemini-api-key") return "使用 GEMINI_API_KEY";
  if (id === "chatgpt") return "使用 ChatGPT 登录";
  if (id === "chatgptDeviceCode") return "使用设备码登录";
  return fallback;
}

function authMethodShortLabel(id: string, fallback: string): string {
  if (id === "oauth-business") return "Gemini Enterprise";
  if (id === "terminal-login") return "终端贴码登录";
  if (id === "gemini-api-key") return "GEMINI_API_KEY";
  if (id === "chatgptDeviceCode") return "设备码登录";
  return fallback;
}

async function onAuthenticate(methodId: string) {
  activeAuthMethod.value = methodId;
  const ok = await props.store.authenticate(methodId);
  activeAuthMethod.value = "";
  if (ok && props.directory) {
    void props.store.loadDirectorySessions(props.directory);
  }
}

async function onLogout() {
  const confirmed = await confirmDialog
    .confirm(`退出后需要重新完成官方登录才能继续使用本机 ${vendorLabel.value} 账号模型。`, `退出 ${vendorLabel.value} 账号`, {
      type: "warning",
      confirmButtonText: "退出登录",
      cancelButtonText: "取消",
    })
    .catch(() => null);
  if (!confirmed) return;
  await props.store.logout();
}

async function applyPathSettings() {
  const path = pathDraft.value.trim();
  await props.store.saveSettings(isDsh.value || isCodex.value ? { path } : { agyPath: path });
  pathDialogOpen.value = false;
  if (props.directory && status.value?.available && status.value.authState === "authenticated") {
    void props.store.loadDirectorySessions(props.directory);
  }
}

function permissionLabel(perm: AcpPermissionRequest): string {
  return toolLabel({ name: perm.toolName, title: perm.title, kind: perm.kind } as AcpToolCall);
}

function permissionDiffs(perm: AcpPermissionRequest) {
  return (perm.diffs ?? []).map(diffView);
}

// 每张卡最多一个主按钮：第一个「允许」类选项。
function primaryPermissionOption(perm: AcpPermissionRequest): AcpPermissionOption | undefined {
  return perm.options.find(opt => opt.kind.startsWith("allow"));
}

function formatTokens(n: number): string {
  if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
  return String(n);
}

function applySlashCommand(cmd: SlashOption) {
  const draft = slashMenuOrigin.value === "draft" ? inputText.value : "";
  slashMenuOrigin.value = undefined;
  if (cmd.native || cmd.shortcut || cmd.action) {
    inputText.value = draft;
    slashDismissed.value = true;
    if (cmd.native) void openCodex(cmd.native);
    else if (cmd.shortcut) cmd.shortcut();
    else cmd.action?.run();
    return;
  }
  const args = bareSlash.test(draft) ? "" : draft;
  const nextText = `${commandPrefix(cmd)}${cmd.name} ${args}`;
  if (!replaceTextareaText(textareaRef.value, nextText)) inputText.value = nextText;
  textareaRef.value?.focus();
}

// 正文里留下引用文字，文件内容照旧作为附件随消息发送（ACP 为 resource 块，Codex 为正文前的 <file> 段）。
// Codex 只收 UTF-8 文本附件，图片等二进制文件只留引用文字，由它用自己的工具查看。
const binaryFile = /\.(?:png|jpe?g|gif|webp|avif|bmp|ico|icns|tiff?|pdf|zip|gz|7z|mp[34]|mov|wav|ogg|webm|woff2?|ttf|otf)$/i;
function onSelectFileMention(path: string, mention: string) {
  if (!(isCodex.value && binaryFile.test(path)) && !draftAttachments.value.some(item => item.payload.type === "file" && item.payload.path === path)) {
    draftAttachments.value.push({ label: path, payload: { type: "file", path }, mention });
  }
  fileMention.insert(mention);
}

function readImageFile(file: File) {
  if (!file.type.startsWith("image/")) return;
  if (file.size > 12 * 1024 * 1024) {
    toast.error("图片超过 12 MiB 上限");
    return;
  }
  const reader = new FileReader();
  reader.onload = () => {
    const dataUrl = typeof reader.result === "string" ? reader.result : "";
    const comma = dataUrl.indexOf(",");
    if (comma < 0) return;
    const base64 = dataUrl.slice(comma + 1);
    draftAttachments.value.push({
      label: file.name || "截图",
      payload: { type: "image", data: base64, mimeType: file.type, name: file.name || "image" },
    });
  };
  reader.readAsDataURL(file);
}

function onImageSelected(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  if (file) readImageFile(file);
  input.value = "";
}

function readAudioFile(file: File) {
  if (!file.type.startsWith("audio/")) return;
  if (file.size > 12 * 1024 * 1024) {
    toast.error("音频超过 12 MiB 上限");
    return;
  }
  const reader = new FileReader();
  reader.onload = () => {
    const dataUrl = typeof reader.result === "string" ? reader.result : "";
    const comma = dataUrl.indexOf(",");
    if (comma < 0) return;
    const base64 = dataUrl.slice(comma + 1);
    draftAttachments.value.push({
      label: file.name || "音频",
      payload: { type: "audio", data: base64, mimeType: file.type, name: file.name || "audio" },
    });
  };
  reader.readAsDataURL(file);
}

function onAudioSelected(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  if (file) readAudioFile(file);
  input.value = "";
}

function onPaste(event: ClipboardEvent) {
  const items = event.clipboardData?.items;
  if (!items || !status.value?.promptCapabilities?.image) return;
  for (const item of items) {
    if (item.type.startsWith("image/")) {
      const file = item.getAsFile();
      if (file) readImageFile(file);
    }
  }
}

async function onChangeConfig(configId: string, value: string) {
  if (!session.value) return;
  const collaboration = isCodex.value && configId === "collaborationMode";
  if (collaboration) switchingCollaboration.value = true;
  try {
    await props.store.setConfig(session.value.sessionId, configId, value);
  } finally {
    if (collaboration) switchingCollaboration.value = false;
  }
}

function onKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (fileMentionRef.value?.handleKeydown(event)) return;
  const options = matchingCommands.value;
  const menuKey = options.length > 0 || (event.key === "Escape" && slashMenuOrigin.value !== undefined);
  if (menuKey && !event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey &&
    ["ArrowDown", "ArrowUp", "Tab", "Enter", "Escape"].includes(event.key)) {
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape") {
      if (slashMenuOrigin.value === "empty") inputText.value = "";
      slashMenuOrigin.value = undefined;
      slashDismissed.value = true;
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const index = (activeSlashIndex.value + (event.key === "ArrowDown" ? 1 : -1) + options.length) % options.length;
      activeSlashKey.value = options[index]!.key;
      document.getElementById(`${slashListId}-${index}`)?.scrollIntoView({ block: "nearest" });
    } else applySlashCommand(options[activeSlashIndex.value]!);
    return;
  }
  if (event.key === "Escape") {
    if (collapseComposerIfIdle()) {
      event.preventDefault();
      return;
    }
  }
  if (event.key === "Enter" && event.altKey && !event.shiftKey && !event.ctrlKey && !event.metaKey) {
    event.preventDefault();
    insertTextareaText(textareaRef.value, "\n");
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.altKey && !event.isComposing) {
    event.preventDefault();
    void onSubmit();
  }
}

function removeDraftQuote(id: string) {
  if (props.store.loadingSession.value) return;
  draftQuotes.value = draftQuotes.value.filter(item => item.id !== id);
}

function updateDraftQuoteReply(id: string, reply: string) {
  if (props.store.loadingSession.value) return;
  const target = draftQuotes.value.find(item => item.id === id);
  if (target) target.reply = reply;
}

function addQuote(quote: HarnessQuoteItem): boolean {
  if (!isReady.value || props.store.loadingSession.value) {
    toast.warning(`当前 ${vendorLabel.value} 会话尚未就绪，请稍后再试`);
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

// 发送进行中（建会话、套用记住的模型、请求未返回）再按回车不重复提交。
let submitting = false;
async function onSubmit() {
  if (submitting) return;
  submitting = true;
  try {
    await submitDraft();
  } finally {
    submitting = false;
  }
}

async function submitDraft() {
  if (isCodex.value && !draftAttachments.value.length && !draftQuotes.value.length && slashMenuOrigin.value !== "empty") {
    const original = inputText.value;
    const match = /^\/([a-z]+)(?:\s+([\s\S]*))?$/.exec(inputText.value.trim());
    const shortcut = match && !match[2] && codexShortcuts.value.find(c => c.name === match[1]);
    if (shortcut && !props.store.loadingSession.value) {
      inputText.value = "";
      shortcut.run();
      return;
    }
    const command = match && codexCommands.find(c => c.name === match[1]);
    if (command && !props.store.loadingSession.value) {
      const seed = match?.[2] ?? "";
      await openCodex(command.name, seed);
      if (codexCommand.value && inputText.value === original && (!seed || ["review", "rename", "resume", "goal"].includes(command.name))) inputText.value = "";
      return;
    }
  }
  if (!canSend.value) {
    if (dshSendBlock.value && hasSendableDraft.value) {
      toast.warning(dshSendBlock.value);
      return;
    }
    if (draftQuotes.value.length && !hasSendableDraft.value && isReady.value && !props.store.loadingSession.value) {
      toast.info("请输入针对引用内容的回复");
      textareaRef.value?.focus();
    }
    return;
  }
  const rawText = inputText.value;
  const savedAttachments = draftAttachments.value.map(item => ({ ...item }));
  const savedQuotes = draftQuotes.value.map(item => ({ ...item }));
  const text = formatQuotedPrompt(rawText, savedQuotes, isCodex.value && rawText.trimStart().startsWith("$"));
  const attachments = savedAttachments.map(item => item.payload);

  // 不支持回合内追加输入：回合进行中先排队，回合结束后自动发出（显示在输入浮岛上方）。
  const running = session.value;
  if (steeringQueued.value && running?.running) {
    props.store.queuePrompt(running.sessionId, {
      text,
      attachments,
      draft: { text: rawText, attachments: savedAttachments, quotes: savedQuotes },
    });
    inputText.value = "";
    draftAttachments.value = [];
    draftQuotes.value = [];
    pinToBottom();
    return;
  }

  let targetSessionId = session.value?.sessionId ?? "";
  if (!targetSessionId) {
    const created = await props.store.createSession(props.directory);
    if (!created) return;
    targetSessionId = created.sessionId;
    emit("sessionCreated", targetSessionId);
  }
  // 首条提示词前确认已套用本工程记住的模型与强度（建会话时没套上的补一次；主人自己选过的不覆盖）。
  if (isGroupedModels.value && props.store.isDraft(targetSessionId)) await props.store.applyRememberedChoice(targetSessionId);
  const sentTarget: AcpDraftTarget = {
    vendor: props.store.vendor,
    directory: session.value?.directory || props.directory,
    sessionId: targetSessionId,
    fresh: props.store.isDraft(targetSessionId) && !session.value?.messages.length,
  };

  inputText.value = "";
  draftAttachments.value = [];
  draftQuotes.value = [];
  pinToBottom();
  const sent = await props.store.sendPrompt(targetSessionId, text, attachments);
  if (!sent) {
    if (!unmounted && sameDraftSession(draftTarget.value, sentTarget)) {
      if (!inputText.value) inputText.value = rawText;
      if (!draftAttachments.value.length && savedAttachments.length) draftAttachments.value = savedAttachments;
      if (!draftQuotes.value.length && savedQuotes.length) draftQuotes.value = savedQuotes;
    } else {
      keepAcpDraftIfEmpty(sentTarget, { text: rawText, attachments: savedAttachments, quotes: savedQuotes });
    }
  }
}

function focusInput() {
  expandComposer(true);
}

function fillPrompt(prompt: string, options?: { append?: boolean }): boolean {
  if (!isReady.value || props.store.loadingSession.value) return false;
  if (!options?.append) draftQuotes.value = [];
  inputText.value = options?.append && inputText.value.trim()
    ? `${inputText.value.trimEnd()}\n\n${prompt}`
    : prompt;
  expandComposer(true);
  return true;
}

const hasDraft = () => slashMenuOrigin.value !== "empty" && hasDraftContent.value;
const draftRevision = computed(() => {
  if (!hasDraft()) return;
  // 订阅文字、附件和引用的实际内容，宿主只读标记。
  void [inputText.value, draftAttachments.value.length, ...draftQuotes.value.map(item => item.reply)];
  return Symbol();
});
defineExpose({ focusInput, fillPrompt, addQuote, scrollToBottom: pinToBottom, hasDraft, draftRevision });
</script>

<style lang="scss" scoped>
@use "../rows/rowStyle" as *;
@use "../rows/composerStyle" as composer;

.acpConversation {
  .codexGoalBar {
    display: flex;
    gap: var(--uiSpace8);
    align-items: center;
    align-self: center;
    width: min(100%, 840px);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    padding: var(--uiSpace8) var(--uiSpace12);
    button:first-child {
      display: flex;
      flex: 1;
      min-width: 0;
      gap: var(--uiSpace8);
      font: inherit;
      font-size: var(--uiFontCaption);
      color: var(--uiTextSecondary);
      background: transparent;
      border: 0;
      cursor: pointer;
      strong { white-space: nowrap; color: var(--uiBrandText); }
      span { white-space: nowrap; text-overflow: ellipsis; overflow: hidden; }
    }
  }
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  height: 100%;
  overflow: hidden;

  .acpScroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    box-sizing: border-box;
    padding: var(--uiSpace16) var(--uiSpace24);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
  }

  .acpPermissions,
  .acpProgress {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    color: var(--uiTextSecondary);
  }

  .acpPermissions {
    > button { max-width: 100%; }

    .permissionLabel {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;

      &.warn { color: var(--uiWarningText); }
    }
  }

  .acpSetup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .acpAuthCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    width: min(100%, 360px);
    margin: 0 auto;
    text-align: center;

    .acpAuthPrimaryList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      width: 100%;
      margin-top: var(--uiSpace4);

      .acpAuthMethodBtn {
        width: 100%;
        justify-content: center;
      }

      .acpAuthSecondaryRow {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace8);
        width: 100%;

        // 按文字宽度伸展、不在按钮内折行：登录方式名称较长（如 agy 新增的 Agent Platform）时整行换行，避免文字溢出胶囊。
        .acpAuthSecondaryBtn {
          flex: 1 1 auto;
          white-space: nowrap;
          justify-content: center;
          background: var(--uiFillSubtle);

          &:hover:not(:disabled) {
            background: var(--uiFillDefault);
          }
        }
      }
    }

    .acpAuthFooter {
      display: flex;
      flex-wrap: wrap;
      justify-content: center;
      gap: var(--uiSpace12);
    }

    .acpAuthTextLink {
      padding: var(--uiSpace4);
      border: 0;
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontLabel);
      cursor: pointer;

      &:hover:not(:disabled) { color: var(--uiBrandText); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      &:disabled { cursor: progress; }
    }
  }

  .acpCardDesc {
    margin: 0;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    color: var(--uiTextSecondary);
    overflow-wrap: anywhere;

    code {
      font-family: var(--uiFontMono);
      font-size: 12px;
    }
  }

  // 进程的报错可能有多行、很长。
  .acpSetupReason {
    max-height: 200px;
    overflow-y: auto;
    white-space: pre-wrap;
  }

  .acpPathRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    > :first-child {
      min-width: 0;
      flex: 1;
    }
  }

  .acpCardActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .acpAuthChallengeBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    padding: var(--uiSpace10) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);

    .acpAuthChallengeLabel {
      font-size: var(--uiFontCaption);
      color: var(--uiTextSecondary);
    }

    .acpAuthChallengeCode {
      font-family: var(--uiFontMono);
      font-size: 18px;
      font-weight: 600;
      letter-spacing: 0.12em;
      color: var(--uiTextPrimary);
      user-select: all;
    }
  }

  // 阅读列宽与内置内核的 Harness 视图一致（§11.11 min(100%, 880px)）。
  .acpMessageList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace20);
    max-width: 880px;
    width: 100%;
    margin: 0 auto;
  }

  .acpToolPre {
    margin: 0;
    max-height: 220px;
    padding: var(--uiSpace10) var(--uiSpace12);
    overflow: auto;
    overscroll-behavior: contain;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  // 权限卡里的改动预览：与工具步骤的 Diff 块同一套色（§11.11）。
  .acpDiffItem {
    min-width: 0;
    overflow: hidden;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
  }

  .acpDiffPath {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace6) var(--uiSpace12);
    background: var(--uiFillSubtle);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    color: var(--uiTextPrimary);

    .acpDiffPathText {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .acpDiffCounts {
      display: inline-flex;
      flex-shrink: 0;
      gap: var(--uiSpace4);
      font-size: var(--uiFontCaption);
      font-weight: 600;
      font-variant-numeric: tabular-nums;

      .added { color: var(--uiDiffAddText); }
      .removed { color: var(--uiDiffDelText); }
    }
  }

  .acpDiffBody {
    max-height: 240px;
    padding: var(--uiSpace6) 0;
    overflow: auto;
    overscroll-behavior: contain;
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    font-variant-numeric: tabular-nums slashed-zero;
  }

  .acpDiffLine {
    min-width: max-content;
    padding: 1px var(--uiSpace12);
    color: var(--uiTextSecondary);
    white-space: pre;

    &.add { background: var(--uiDiffAddTint); color: var(--uiDiffAddText); }
    &.del { background: var(--uiDiffDelTint); color: var(--uiDiffDelText); }
  }

  .acpDiffGap {
    padding: var(--uiSpace2) var(--uiSpace12);
    color: var(--uiTextTertiary);
    font-family: var(--uiFontSans);
    font-size: var(--uiFontCaption);
  }

  // 内嵌授权卡与内置内核的 permissionCard 同形：fillSubtle 底板、md 圆角、无描边，一张卡最多一个主按钮。
  .acpPermissionCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;
    padding: var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .acpPermHead {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace8);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      overflow-wrap: anywhere;

      .acpPermIcon {
        flex-shrink: 0;
        margin-top: 2px;
        color: var(--uiTextSecondary);
      }

      strong { font-weight: 600; }
    }

    .acpPermTitle {
      color: var(--uiTextSecondary);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }

    .acpPermActions {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace8);
    }

    .acpTaintNote {
      display: flex;
      align-items: flex-start;
      gap: 6px;
      margin: 0;

      svg {
        flex-shrink: 0;
        margin-top: 2px;
      }
    }
  }

  // 底部浮岛输入区：与 Coda Harness messageInput.harnessSurface 保持一致的展开/收起、底部呼吸辉光与工具栏密度。
  .acpComposer.harnessSurface {
    @include composer.surface("acp");


    .acpFloatingPopup {
      position: absolute;
      left: 0;
      right: 0;
      bottom: calc(100% + 8px);
      z-index: 20;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowFloat);
      padding: var(--uiSpace6);
    }

    .acpSlashPopup {
      max-height: 220px;
      overflow-y: auto;

      .acpSlashItem {
        width: 100%;
        display: flex;
        align-items: baseline;
        gap: 10px;
        padding: 6px 8px;
        border: none;
        border-radius: var(--uiRadiusSm);
        background: transparent;
        text-align: left;
        cursor: pointer;

        &.active { background: var(--uiFillSubtle); }
      }

      .acpSlashName {
        font-family: var(--uiFontMono);
        font-size: 12px;
        font-weight: 600;
        color: var(--uiBrandText);
        overflow-wrap: anywhere;
        min-width: 0;
      }

      .acpSlashSource {
        margin-left: auto;
        flex-shrink: 0;
        font-size: var(--uiFontLabel);
        color: var(--uiTextSecondary);
      }

      .acpSlashDesc {
        font-size: 12px;
        color: var(--uiTextSecondary);
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
  }

  .acpChipOpenBtn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;

    &:hover {
      color: var(--uiBrandText);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      border-radius: var(--uiRadiusSm);
    }
  }

  .acpSpin {
    animation: acpSpinAnim 1s linear infinite;
  }

  .acpModelStaleTag {
    flex-shrink: 0;
    font-size: var(--uiFontCaption);
    color: var(--uiWarningText);
  }

  .acpStopNote {
    align-self: flex-start;
    padding: var(--uiSpace4) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);

    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }
  }

  .acpContextRing {
    transform: rotate(-90deg);

    .ringTrack {
      stroke: var(--uiFillStrong);
    }

    .ringFill {
      transition: stroke-dashoffset var(--uiDurationBase) var(--uiEaseStandard);
    }
  }
}

:global(.acpUsagePopover) {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace4);
  font-size: var(--uiFontLabel);
  color: var(--uiTextPrimary);
}

:global(.acpUsagePopover .acpUsageHead) {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  font-weight: 500;
}

:global(.acpUsagePopover .acpUsagePct) {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

:global(.acpUsagePopover .acpUsageRow) {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

:global(.acpUsagePopover .acpUsageTrack) {
  height: 4px;
  overflow: hidden;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
}

:global(.acpUsagePopover .acpUsageBar) {
  height: 100%;
  border-radius: var(--uiRadiusFull);
  transition: width var(--uiDurationBase) var(--uiEaseStandard);
}

@include composer.optionMenu("acp");

:global(.acpPathDialogBody) {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
}

:global(.acpPathDialogBody .acpPathCurrent) {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

:global(.acpPathDialogBody .acpPathLabel) {
  font-size: var(--uiFontCaption);
  color: var(--uiTextTertiary);
}

:global(.acpPathDialogBody .acpPathVal) {
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  color: var(--uiTextPrimary);
  word-break: break-all;
}

@keyframes acpSpinAnim {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .acpConversation .acpComposer.harnessSurface {
    @include composer.surfaceStill;
  }
}
</style>

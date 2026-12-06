<template>
  <div class="acpConversation">
    <!-- 远端镜像工作区待审提醒（A-D9） -->
    <div v-if="mirrorPendingCount > 0" class="acpMirrorWarn" role="alert">
      <icon-alert-triangle :size="15" aria-hidden="true" />
      <span>
        当前镜像工作区存在 {{ mirrorPendingCount }} 项待审远端改动；Antigravity（agy）在独立子进程中执行本地命令，不受 Coda 信任门拦截，建议先在同步面板完成审阅。
      </span>
    </div>

    <!-- 主内容区域：引导卡 / 消息流 -->
    <div ref="scrollRef" class="acpScroll">
      <!-- 检测中 -->
      <div v-if="store.loadingStatus.value && !status" class="acpCenterCard">
        <icon-loader-2 class="acpSpin" :size="20" aria-hidden="true" />
        <p class="acpCardTitle">正在检测本机官方 Antigravity CLI（agy）…</p>
      </div>

      <!-- 未安装 / 不可用引导卡 -->
      <div v-else-if="status && !status.available" class="acpCenterCard">
        <div class="acpCardHead">
          <icon-terminal-2 :size="20" aria-hidden="true" />
          <h3>未检测到官方 Antigravity CLI（agy）</h3>
        </div>
        <p class="acpCardDesc">
          {{ status.error || "请先在本机安装官方 Antigravity CLI（确保 agy 在 PATH 中），或在下方指定 agy 可执行文件的绝对路径。" }}
        </p>
        <div class="acpPathRow">
          <textInput
            v-model="pathDraft"
            size="small"
            placeholder="例如 /opt/homebrew/bin/agy 或 C:\...\agy.exe"
            aria-label="agy 可执行文件绝对路径" />
          <actionButton variant="ink" size="small" :disabled="store.loadingStatus.value" @click="applyPathSettings">
            保存并重检
          </actionButton>
        </div>
        <div class="acpCardActions">
          <actionButton size="small" :disabled="store.loadingStatus.value" @click="store.refreshStatus(true)">
            重新检测
          </actionButton>
          <actionButton size="small" @click="emit('switchToCoda')">
            切回 Coda 内核
          </actionButton>
        </div>
      </div>

      <!-- 已安装但未登录官方认证引导卡（C-3：凭据零接触，完全委派 agy） -->
      <div v-else-if="status && status.authState === 'authRequired'" class="acpAuthStage">
        <div class="acpAuthCard" role="region" aria-label="登录官方 Antigravity 账号">
          <div class="acpAuthIconBox" aria-hidden="true">
            <modelIcon v-if="modelIcon" model="gemini" :size="24" />
            <icon-sparkles v-else :size="22" />
            <span class="acpAuthWarnBadge" />
          </div>

          <div class="acpAuthStatusPill">
            <span class="acpAuthStatusDot" aria-hidden="true" />
            <span>{{ status.agyVersion ? `已检测到本机 agy ${status.agyVersion} · 尚未登录` : "已检测到本机 agy · 尚未登录" }}</span>
          </div>

          <h3 class="acpAuthTitle">登录官方 Antigravity 账号</h3>
          <p class="acpAuthDesc">
            登录完成后即可在 Coda Harness 中直接使用官方 Antigravity 内核与工具链。认证全程由本机官方 <code>agy</code> 完成，Coda 不会读取或保存你的账号凭据。
          </p>

          <div class="acpAuthPrimaryList">
            <actionButton
              v-if="primaryOauthMethod"
              class="acpAuthMethodBtn"
              variant="ink"
              size="medium"
              :disabled="store.authenticating.value"
              @click="onAuthenticate(primaryOauthMethod.id)">
              <icon-loader-2 v-if="store.authenticating.value && activeAuthMethod === primaryOauthMethod.id" class="acpSpin" :size="15" aria-hidden="true" />
              <span>{{ authMethodLabel(primaryOauthMethod.id, primaryOauthMethod.name) }}</span>
            </actionButton>
            <div v-if="secondaryAuthMethods.length" class="acpAuthSecondaryRow">
              <actionButton
                v-for="method in secondaryAuthMethods"
                :key="method.id"
                class="acpAuthSecondaryBtn"
                variant="default"
                size="small"
                :disabled="store.authenticating.value"
                @click="onAuthenticate(method.id)">
                <icon-loader-2 v-if="store.authenticating.value && activeAuthMethod === method.id" class="acpSpin" :size="14" aria-hidden="true" />
                <span>{{ authMethodShortLabel(method.id, method.name) }}</span>
              </actionButton>
            </div>
          </div>

          <div class="acpAuthFooter">
            <span class="acpAuthFootHint">
              已在终端执行 <code>agy --login</code>？
              <button
                type="button"
                class="acpAuthTextLink"
                :disabled="store.loadingStatus.value"
                @click="store.refreshStatus(true)">
                {{ store.loadingStatus.value ? "正在检查…" : "刷新状态" }}
              </button>
            </span>
            <button type="button" class="acpAuthTextLink muted" @click="emit('switchToCoda')">
              切回 Coda
            </button>
          </div>
        </div>
      </div>

      <!-- 会话加载中 -->
      <div v-else-if="store.loadingSession.value && (!session || !session.messages.length)" class="acpCenterCard">
        <icon-loader-2 class="acpSpin" :size="20" aria-hidden="true" />
        <p class="acpCardTitle">正在载入 Antigravity 会话…</p>
      </div>

      <!-- 空会话欢迎态 -->
      <div v-else-if="!session || !session.messages.length" class="acpEmptyState">
        <div class="acpBadgeLine">
          <span class="acpEnginePill">Antigravity · ACP v1</span>
          <span v-if="status?.agyVersion" class="acpMetaPill tabularNums">agy {{ status.agyVersion }}</span>
          <span v-if="activeTierName" class="acpMetaPill">{{ activeTierName }}</span>
        </div>
        <h3 class="acpEmptyTitle">使用官方 Antigravity 内核开始编程</h3>
        <p class="acpEmptySub">
          直接调用本机官方 <code>agy acp</code> 与原生工具链，所有文件修改与命令执行均遵循你的 Antigravity 权限规则。
        </p>
      </div>

      <!-- 消息流 -->
      <div v-else class="acpMessageList">
        <article
          v-for="msg in session.messages"
          :key="msg.id"
          class="acpMsg"
          :class="msg.role">
          <template v-if="msg.role === 'user'">
            <div class="acpUserBubble">
              <div v-if="msg.attachments?.length" class="acpAttachTags">
                <span v-for="(att, idx) in msg.attachments" :key="idx" class="acpAttachChip">
                  <icon-paperclip :size="12" aria-hidden="true" />
                  <span>{{ att.path || att.name }}</span>
                </span>
              </div>
              <p v-if="msg.text" class="acpUserText">{{ msg.text }}</p>
            </div>
          </template>
          <template v-else>
            <div class="acpAssistantBody">
              <template v-for="(part, idx) in normalizedParts(msg)" :key="idx">
                <details v-if="part.type === 'thinking'" class="acpThinking">
                  <summary>思考过程</summary>
                  <pre class="acpThinkingText">{{ part.text }}</pre>
                </details>

                <div
                  v-else-if="part.type === 'text'"
                  class="acpProse"
                  v-html="renderAcpMarkdown(part.text)" />

                <div v-else-if="part.type === 'tool'" class="acpToolCard" :data-status="part.tool.status">
                  <div class="acpToolHead" @click="toggleToolExpand(part.tool.toolCallId)">
                    <span class="acpToolDot" :data-status="part.tool.status" aria-hidden="true" />
                    <icon-terminal-2 v-if="isTerminalKind(part.tool)" :size="14" aria-hidden="true" />
                    <icon-file-diff v-else-if="part.tool.diffs?.length || part.tool.kind === 'edit'" :size="14" aria-hidden="true" />
                    <span class="acpToolTitle">{{ part.tool.title || part.tool.name }}</span>
                    <span class="acpToolName">{{ part.tool.name }}</span>
                    <span class="acpToolStatus">{{ toolStatusLabel(part.tool.status) }}</span>
                  </div>

                  <!-- 原生 Diff 预览 -->
                  <div v-if="part.tool.diffs?.length" class="acpDiffWrap">
                    <div v-for="(diff, dIdx) in part.tool.diffs" :key="dIdx" class="acpDiffItem">
                      <div class="acpDiffPath">{{ shortFilePath(diff.path) }}</div>
                      <pre class="acpDiffBody"><template v-for="(line, lIdx) in buildSimpleDiffLines(diff.oldText, diff.newText)" :key="lIdx"><span :class="['acpDiffLine', line.kind]">{{ line.prefix }}{{ line.text }}
</span></template></pre>
                    </div>
                  </div>

                  <!-- 展开详情（参数与输出） -->
                  <div v-if="expandedTools[part.tool.toolCallId]" class="acpToolDetail">
                    <div v-if="hasArgs(part.tool.args)" class="acpToolBlock">
                      <div class="acpToolBlockLabel">参数</div>
                      <pre class="acpToolPre">{{ formatJson(part.tool.args) }}</pre>
                    </div>
                    <div v-if="part.tool.output" class="acpToolBlock">
                      <div class="acpToolBlockLabel">输出</div>
                      <pre class="acpToolPre">{{ part.tool.output }}</pre>
                    </div>
                  </div>
                </div>
              </template>
            </div>
          </template>
        </article>

        <!-- 运行中指示 -->
        <div v-if="session.running && !session.pendingPermissions.length && !session.pendingElicitations.length" class="acpRunningBar">
          <icon-loader-2 class="acpSpin" :size="14" aria-hidden="true" />
          <span>Antigravity 正在执行…（可继续输入进行插话引导）</span>
        </div>

        <!-- 待审批权限卡（C-6） -->
        <div
          v-for="perm in session.pendingPermissions"
          :key="perm.requestId"
          class="acpPermissionCard"
          role="region"
          aria-label="Antigravity 权限确认">
          <div class="acpPermHead">
            <icon-shield-check :size="16" aria-hidden="true" />
            <strong>需要你确认操作</strong>
            <span class="acpPermTool">{{ perm.title || perm.toolName }}</span>
          </div>
          <pre v-if="hasArgs(perm.args)" class="acpToolPre">{{ formatJson(perm.args) }}</pre>
          <div v-if="perm.diffs?.length" class="acpDiffWrap">
            <div v-for="(diff, dIdx) in perm.diffs" :key="dIdx" class="acpDiffItem">
              <div class="acpDiffPath">{{ shortFilePath(diff.path) }}</div>
              <pre class="acpDiffBody"><template v-for="(line, lIdx) in buildSimpleDiffLines(diff.oldText, diff.newText)" :key="lIdx"><span :class="['acpDiffLine', line.kind]">{{ line.prefix }}{{ line.text }}
</span></template></pre>
            </div>
          </div>
          <div class="acpPermActions">
            <actionButton
              v-for="opt in perm.options"
              :key="opt.optionId"
              :variant="opt.kind.startsWith('allow') ? 'ink' : 'default'"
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

        <!-- 待答复提问卡 -->
        <div
          v-for="elicit in session.pendingElicitations"
          :key="elicit.requestId"
          class="acpPermissionCard"
          role="region"
          aria-label="Antigravity 补充信息">
          <div class="acpPermHead">
            <strong>Antigravity 需要补充信息</strong>
          </div>
          <p class="acpCardDesc">{{ elicit.message }}</p>
          <div class="acpPathRow">
            <textInput
              v-model="elicitDrafts[elicit.requestId]"
              size="small"
              placeholder="输入回复内容…"
              @keydown.enter.prevent="submitElicit(elicit.requestId)" />
            <actionButton variant="ink" size="small" @click="submitElicit(elicit.requestId)">提交</actionButton>
            <actionButton size="small" @click="store.replyElicit(session.sessionId, elicit.requestId, 'decline')">拒绝</actionButton>
          </div>
        </div>
      </div>
    </div>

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
      <!-- 底部柔和呼吸辉光场 -->
      <span class="harnessGlowField isResting" aria-hidden="true">
        <span class="harnessGlowRestLayer">
          <span class="glowCloud cloudLeft" />
          <span class="glowCloud cloudMidLeft" />
          <span class="glowCloud cloudMidRight" />
          <span class="glowCloud cloudRight" />
          <span class="glowCloud cloudDrift" />
        </span>
      </span>

      <!-- Slash Command 自动补全浮层 -->
      <div v-if="matchingCommands.length" class="acpFloatingPopup acpSlashPopup" role="listbox" aria-label="Antigravity 斜线命令">
        <button
          v-for="cmd in matchingCommands"
          :key="cmd.name"
          type="button"
          class="acpSlashItem"
          @mousedown.prevent="applySlashCommand(cmd.name)">
          <span class="acpSlashName">/{{ cmd.name }}</span>
          <span v-if="cmd.description" class="acpSlashDesc">{{ cmd.description }}</span>
        </button>
      </div>

      <!-- 工作区文件引用浮层（+ 菜单或 @ 触发） -->
      <div v-if="filePickerOpen" class="acpFloatingPopup acpFilePopup" role="dialog" aria-label="附加工作区文件">
        <div class="acpFilePopHead">
          <textInput
            ref="fileFilterInputRef"
            v-model="fileFilter"
            size="small"
            placeholder="输入相对路径或筛选工作区文件…"
            aria-label="筛选工作区文件"
            @keydown.esc.prevent="filePickerOpen = false"
            @keydown.enter.prevent="confirmFirstFileMatch" />
          <button type="button" class="acpPopupClose" aria-label="关闭文件选择" @click="filePickerOpen = false">×</button>
        </div>
        <ul class="acpFileList">
          <li v-for="entry in filteredFiles" :key="entry.path">
            <button type="button" class="acpFileItem" @click="addFileAttachment(entry.path)">
              <span>{{ entry.path }}</span>
            </button>
          </li>
          <li v-if="fileFilter.trim() && !filteredFiles.some(f => f.path === fileFilter.trim())">
            <button type="button" class="acpFileItem custom" @click="addFileAttachment(fileFilter.trim())">
              附加路径：{{ fileFilter.trim() }}
            </button>
          </li>
        </ul>
      </div>

      <div class="harnessCardShell">
        <div v-if="draggingAttachments" class="attachmentDropHint" role="status">
          <icon-paperclip :size="20" aria-hidden="true" />
          <span>松开添加图片</span>
          <small>支持常见图片格式</small>
        </div>

        <!-- 附件预览行 -->
        <div v-if="draftAttachments.length" class="acpDraftAttachments">
          <span v-for="(item, idx) in draftAttachments" :key="idx" class="acpDraftChip">
            <icon-paperclip :size="12" aria-hidden="true" />
            <span>{{ item.label }}</span>
            <button type="button" class="acpChipRemove" aria-label="移除附件" @click="draftAttachments.splice(idx, 1)">×</button>
          </span>
        </div>

        <div class="senderBody">
          <div class="senderInput">
            <textarea
              ref="textareaRef"
              v-model="inputText"
              class="acpTextarea"
              rows="1"
              :disabled="store.loadingSession.value"
              :placeholder="session?.running ? '输入消息以引导当前执行，Enter 发送…' : '向 Antigravity 发送指令…'"
              @input="adjustTextareaHeight"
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
                      <dropdownItem command="file" :icon="IconAt">
                        <span class="harnessPlusItemLabel">引用工作区文件</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">@</kbd>
                      </dropdownItem>
                      <dropdownItem command="slash" :icon="IconBook">
                        <span class="harnessPlusItemLabel">调用斜线命令</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">/</kbd>
                      </dropdownItem>
                      <dropdownItem command="agyPath" :icon="IconTerminal2">
                        <span class="harnessPlusItemLabel">设置 agy 路径</span>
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
                      panelLabel="选择 Antigravity 模型">
                      <template #reference>
                        <button
                          type="button"
                          class="acpModelTrigger"
                          :class="{ isOpen: modelPopOpen }"
                          :disabled="store.loadingSession.value"
                          title="依 Antigravity 官方 ACP 规范，显示账号可用的 Gemini 系列模型"
                          :aria-label="`当前模型：${currentOptionLabel(modelOption)}`">
                          <modelIcon v-if="modelIcon" model="gemini" :size="15" class="acpModelIcon" />
                          <icon-sparkles v-else :size="15" class="acpModelIcon" aria-hidden="true" />
                          <span class="acpModelName">{{ currentOptionLabel(modelOption) }}</span>
                          <icon-chevron-down :size="13" class="acpModelChevron" aria-hidden="true" />
                        </button>
                      </template>
                      <div class="acpOptionMenu" role="radiogroup" aria-label="Antigravity 模型列表">
                        <button
                          v-for="choice in modelOption.options"
                          :key="choice.value"
                          type="button"
                          role="radio"
                          class="acpOptionRow"
                          :aria-checked="choice.value === modelOption.currentValue"
                          @click="pickConfigOption(modelOption.id, choice.value, 'model')">
                          <modelIcon v-if="modelIcon" model="gemini" :size="15" class="acpOptionLeadIcon" />
                          <span class="acpOptionText">
                            <strong>{{ choice.name }}</strong>
                            <span v-if="choice.description">{{ choice.description }}</span>
                          </span>
                          <icon-check v-if="choice.value === modelOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                        <p class="acpOptionFoot">官方 ACP 提供当前账号可用的 Gemini 系列模型</p>
                      </div>
                    </popoverPanel>
                  </div>
                </div>

                <!-- 右侧：思考强度（复用 Coda 同款 thinkingSlider 滑块）、额外配置、Token 用量、执行模式与透明设置 -->
                <thinkingSlider
                  v-if="thinkingSlider && thinkingSliderState"
                  :modelValue="thinkingSliderState.current"
                  :levels="thinkingSliderState.levels"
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
                      :class="{ isOpen: thinkingPopOpen, isExplicit: thinkingOption.currentValue !== 'off' }"
                      :disabled="store.loadingSession.value"
                      :title="`思考强度：${currentOptionLabel(thinkingOption)}`"
                      :aria-label="`思考强度：${currentOptionLabel(thinkingOption)}`">
                      <span>思考 · {{ shortThinkingLabel(currentOptionLabel(thinkingOption)) }}</span>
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
                        <strong>{{ choice.name }}</strong>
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
                      :disabled="store.loadingSession.value"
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

                <span v-if="session?.usage?.totalTokens" class="acpUsageChip tabularNums" title="本会话累计 Token">
                  {{ formatTokens(session.usage.totalTokens) }}
                </span>

                <!-- 权限 / 执行模式（视觉对齐 Coda permissionMode 图标按钮） -->
                <popoverPanel
                  v-if="modeOption"
                  v-model:visible="modePopOpen"
                  trigger="click"
                  placement="top-end"
                  :offset="10"
                  :width="248"
                  :popperStyle="{ padding: 'var(--uiSpace6)' }"
                  panelLabel="Antigravity 执行模式">
                  <template #reference>
                    <actionButton
                      class="acpActionIconBtn"
                      :class="{ isWarn: isBroadMode(modeOption.currentValue) }"
                      iconOnly
                      compactTouch
                      :disabled="store.loadingSession.value"
                      :title="`执行模式：${currentOptionLabel(modeOption)}`"
                      :aria-label="`执行模式：${currentOptionLabel(modeOption)}`">
                      <component :is="modeIcon(modeOption.currentValue)" :size="18" aria-hidden="true" />
                    </actionButton>
                  </template>
                  <div class="acpOptionMenu" role="radiogroup" aria-label="Antigravity 执行模式">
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
                        <strong>{{ choice.name }}</strong>
                        <span v-if="choice.description">{{ choice.description }}</span>
                      </span>
                      <icon-check v-if="choice.value === modeOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                    </button>
                  </div>
                </popoverPanel>
              </div>
            </div>
          </div>

          <!-- 右下角锚定发送/中止圆形按钮簇（与 Coda Harness harnessSendCluster 一致） -->
          <div class="harnessSendCluster">
            <actionButton
              v-if="session?.running && hasDraftContent"
              class="sendButton stopButton"
              variant="brand"
              iconOnly
              compactTouch
              aria-label="停止生成"
              title="停止生成"
              @click="store.cancelTurn(session.sessionId)">
              <icon-player-stop-filled :size="14" aria-hidden="true" />
            </actionButton>
            <actionButton
              class="sendButton"
              :variant="session?.running && !hasDraftContent ? 'brand' : 'ink'"
              iconOnly
              compactTouch
              :disabled="!session?.running && store.loadingSession.value"
              :aria-label="sendButtonLabel"
              :title="sendButtonLabel"
              @click="onSendClusterClick">
              <icon-player-stop-filled v-if="session?.running && !hasDraftContent" :size="14" aria-hidden="true" />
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
      </div>
    </div>

    <modalDialog
      v-model="pathDialogOpen"
      title="设置 agy 可执行路径"
      width="440px"
      alignCenter>
      <div class="acpPathDialogBody">
        <div class="acpPathCurrent">
          <span class="acpPathLabel">当前生效路径</span>
          <code class="acpPathVal">{{ status?.agyPath || "自动探测" }}</code>
        </div>
        <textInput
          v-model="pathDraft"
          size="small"
          placeholder="留空自动探测 PATH 中的 agy"
          aria-label="agy 可执行文件绝对路径"
          @keydown.enter.prevent="applyPathSettings" />
      </div>
      <template #footer>
        <actionButton variant="ghost" size="small" @click="pathDialogOpen = false">取消</actionButton>
        <actionButton variant="ink" size="small" :disabled="store.loadingStatus.value" @click="applyPathSettings">保存</actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import type { AcpConfigOption, AcpMessage, AcpMessagePart, AcpPromptAttachment, AcpToolCall } from "@coda/contracts/harnessAcp";
import { thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import {
  IconAlertTriangle,
  IconArrowUp,
  IconAt,
  IconBook,
  IconCheck,
  IconChevronDown,
  IconFileDiff,
  IconLoader2,
  IconPaperclip,
  IconPhoto,
  IconPlayerStopFilled,
  IconPlus,
  IconShieldCheck,
  IconShieldOff,
  IconShieldQuestion,
  IconSparkles,
  IconTerminal2,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import type { AcpSessionStore } from "./acpSession";
import { renderAcpMarkdown } from "./acpMarkdown";

const props = defineProps<{
  directory: string;
  store: AcpSessionStore;
  mirrorPendingCount: number;
}>();

const emit = defineEmits<{
  switchToCoda: [];
  sessionCreated: [sessionId: string];
}>();

const {
  useWorkspaceFiles,
  toast,
  components: { actionButton, dropdownMenu, dropdownItem, modalDialog, textInput, popoverPanel, thinkingSlider, modelIcon },
} = useHost();

const scrollRef = ref<HTMLElement>();
const composerRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();
const imageInputRef = ref<HTMLInputElement>();
const fileFilterInputRef = ref<{ focus?: () => void }>();

const inputText = ref("");
const pathDraft = ref("");
const activeAuthMethod = ref("");
const filePickerOpen = ref(false);
const pathDialogOpen = ref(false);
const modelPopOpen = ref(false);
const thinkingPopOpen = ref(false);
const modePopOpen = ref(false);
const extraPopOpen = reactive<Record<string, boolean>>({});
const fileFilter = ref("");
const rootFiles = ref<{ path: string; type: string }[]>([]);
const expandedTools = reactive<Record<string, boolean>>({});
const elicitDrafts = reactive<Record<string, string>>({});

const composerEngaged = ref(false);
const composerOverflowVisible = ref(false);
const draggingAttachments = ref(false);
let attachmentDragDepth = 0;
let composerBlurRaf: number | undefined;
let overflowTimer: ReturnType<typeof setTimeout> | undefined;
const composerOverlaySelector =
  ".popoverSurface, .dropdownMenuSurface, .thinkingSliderPopper, .selectPopper, .modalDialogOverlay, .modalDialogPanel, [data-coda-floating-surface]";

type DraftAttachment = { label: string; payload: AcpPromptAttachment };
const draftAttachments = ref<DraftAttachment[]>([]);

const status = computed(() => props.store.status.value);
const session = computed(() => props.store.activeSession.value);
const isReady = computed(() => Boolean(status.value?.available && status.value.authState !== "authRequired"));
const activeTierName = computed(() => session.value?.tier?.name || status.value?.tier?.name || "");

const configOptions = computed<AcpConfigOption[]>(() => session.value?.configOptions ?? []);
const modelOption = computed(() => configOptions.value.find(opt => opt.id === "model" || opt.category === "model"));
const thinkingOption = computed(() => configOptions.value.find(opt => opt.id === "thought_level" || opt.category === "thought_level"));
const modeOption = computed(() => configOptions.value.find(opt => opt.id === "mode" || opt.category === "mode"));
const extraConfigOptions = computed(() =>
  configOptions.value.filter(opt => opt !== modelOption.value && opt !== thinkingOption.value && opt !== modeOption.value),
);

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

const thinkingSliderState = computed(() => {
  const opt = thinkingOption.value;
  if (!opt || !opt.options.length) return null;
  const levels: ThinkingLevel[] = [];
  const levelToRaw = new Map<ThinkingLevel, string>();
  for (const choice of opt.options) {
    const normalized = normalizeThinkingLevel(choice.value);
    if (!normalized || levelToRaw.has(normalized)) return null;
    levels.push(normalized);
    levelToRaw.set(normalized, choice.value);
  }
  const current = normalizeThinkingLevel(opt.currentValue) ?? levels[0] ?? "medium";
  return { levels, current, levelToRaw };
});

async function onCommitThinkingLevel(level: string) {
  const opt = thinkingOption.value;
  const state = thinkingSliderState.value;
  if (!opt || !state) return;
  const raw = state.levelToRaw.get(level as ThinkingLevel);
  if (!raw || raw === opt.currentValue) return;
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

const matchingCommands = computed(() => {
  const raw = inputText.value;
  if (!raw.startsWith("/") || raw.includes("\n") || raw.includes(" ")) return [];
  const query = raw.slice(1).toLowerCase();
  const list = session.value?.commands ?? [];
  return list.filter(cmd => cmd.name.toLowerCase().includes(query)).slice(0, 8);
});

const filteredFiles = computed(() => {
  const q = fileFilter.value.trim().toLowerCase();
  const files = rootFiles.value.filter(item => item.type === "file");
  if (!q) return files.slice(0, 20);
  return files.filter(item => item.path.toLowerCase().includes(q)).slice(0, 20);
});

const canSend = computed(() =>
  Boolean(isReady.value && !props.store.loadingSession.value && (inputText.value.trim() || draftAttachments.value.length)),
);

const hasDraftContent = computed(() => Boolean(inputText.value.trim() || draftAttachments.value.length));
const hasAnyOpenPopover = computed(() =>
  filePickerOpen.value
  || pathDialogOpen.value
  || modelPopOpen.value
  || thinkingPopOpen.value
  || modePopOpen.value
  || Object.values(extraPopOpen).some(Boolean),
);
const composerExpanded = computed(() =>
  composerEngaged.value
  || hasDraftContent.value
  || hasAnyOpenPopover.value
  || matchingCommands.value.length > 0
  || draggingAttachments.value,
);
const sendButtonLabel = computed(() => {
  if (session.value?.running && !hasDraftContent.value) return "停止生成";
  if (session.value?.running) return "发送插话引导";
  return "发送消息";
});

watch(composerExpanded, expanded => {
  if (overflowTimer !== undefined) {
    clearTimeout(overflowTimer);
    overflowTimer = undefined;
  }
  if (!expanded) {
    composerOverflowVisible.value = false;
    return;
  }
  overflowTimer = setTimeout(() => {
    overflowTimer = undefined;
    if (composerExpanded.value) composerOverflowVisible.value = true;
  }, 240);
});

watch(composerEngaged, engaged => {
  if (typeof window === "undefined") return;
  if (engaged) window.addEventListener("pointerdown", handleOutsidePointerDown, true);
  else window.removeEventListener("pointerdown", handleOutsidePointerDown, true);
});

function hasDomExpandedPopover(): boolean {
  if (hasAnyOpenPopover.value || matchingCommands.value.length > 0) return true;
  return Boolean(composerRef.value?.querySelector('[aria-expanded="true"]'));
}

function expandComposer(focusEditor = false) {
  composerEngaged.value = true;
  if (focusEditor && !props.store.loadingSession.value) {
    void nextTick(() => textareaRef.value?.focus());
  }
}

function onComposerPointerDown(event: PointerEvent) {
  const target = event.target as HTMLElement | null;
  if (target?.closest(".harnessSendCluster")) return;
  if (composerBlurRaf !== undefined) {
    cancelAnimationFrame(composerBlurRaf);
    composerBlurRaf = undefined;
  }
  if (!composerEngaged.value) {
    composerEngaged.value = true;
    if (!props.store.loadingSession.value && !target?.closest("textarea, button, input, [role='button']")) {
      requestAnimationFrame(() => {
        if (composerEngaged.value && !props.store.loadingSession.value) textareaRef.value?.focus();
      });
    }
  }
}

function onComposerFocusIn() {
  if (composerBlurRaf !== undefined) {
    cancelAnimationFrame(composerBlurRaf);
    composerBlurRaf = undefined;
  }
  composerEngaged.value = true;
}

function onComposerFocusOut(event: FocusEvent) {
  if (!composerEngaged.value) return;
  const nextTarget = event.relatedTarget as HTMLElement | null;
  if (nextTarget && (composerRef.value?.contains(nextTarget) || nextTarget.closest(composerOverlaySelector))) return;
  if (composerBlurRaf !== undefined) cancelAnimationFrame(composerBlurRaf);
  composerBlurRaf = requestAnimationFrame(() => {
    composerBlurRaf = undefined;
    const activeEl = document.activeElement as HTMLElement | null;
    if (!activeEl || activeEl === document.body || activeEl === document.documentElement) return;
    if (composerRef.value?.contains(activeEl) || activeEl.closest(composerOverlaySelector)) return;
    if (hasDomExpandedPopover()) return;
    composerEngaged.value = false;
  });
}

function handleOutsidePointerDown(event: PointerEvent) {
  const target = event.target as HTMLElement | null;
  if (!target) return;
  if (composerRef.value?.contains(target) || target.closest(composerOverlaySelector)) return;
  filePickerOpen.value = false;
  composerEngaged.value = false;
  const activeEl = document.activeElement as HTMLElement | null;
  if (activeEl && composerRef.value?.contains(activeEl)) activeEl.blur();
}

function adjustTextareaHeight() {
  const el = textareaRef.value;
  if (!el) return;
  el.style.height = "auto";
  el.style.height = `${Math.min(164, el.scrollHeight)}px`;
}

watch(inputText, () => {
  void nextTick(adjustTextareaHeight);
});

function currentOptionLabel(opt: AcpConfigOption): string {
  return opt.options.find(item => item.value === opt.currentValue)?.name ?? opt.currentValue;
}

function shortThinkingLabel(raw: string): string {
  return raw.replace(/^Thinking\s*[-·:]?\s*/i, "").trim() || raw;
}

function isBroadMode(value: string): boolean {
  const v = value.toLowerCase();
  return v.includes("full") || v.includes("bypass") || v.includes("yolo");
}

function modeIcon(value: string) {
  const v = value.toLowerCase();
  if (isBroadMode(v)) return IconShieldOff;
  if (v.includes("auto") || v.includes("accept")) return IconShieldCheck;
  return IconShieldQuestion;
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
  if (command === "image") {
    imageInputRef.value?.click();
    return;
  }
  if (command === "file") {
    filePickerOpen.value = true;
    void loadRootFiles();
    void nextTick(() => fileFilterInputRef.value?.focus?.());
    return;
  }
  if (command === "slash") {
    if (!inputText.value.startsWith("/")) inputText.value = "/";
    void nextTick(() => textareaRef.value?.focus());
    return;
  }
  if (command === "agyPath") {
    pathDraft.value = status.value?.configuredPath ?? "";
    pathDialogOpen.value = true;
  }
}

function confirmFirstFileMatch() {
  const first = filteredFiles.value[0];
  if (first) {
    addFileAttachment(first.path);
  } else if (fileFilter.value.trim()) {
    addFileAttachment(fileFilter.value.trim());
  }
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

function onSendClusterClick() {
  if (session.value?.running && !hasDraftContent.value) {
    void props.store.cancelTurn(session.value.sessionId);
    return;
  }
  if (!composerExpanded.value) {
    expandComposer(true);
    return;
  }
  void onSubmit();
}

onBeforeUnmount(() => {
  if (typeof window !== "undefined") {
    window.removeEventListener("pointerdown", handleOutsidePointerDown, true);
  }
  if (composerBlurRaf !== undefined) cancelAnimationFrame(composerBlurRaf);
  if (overflowTimer !== undefined) clearTimeout(overflowTimer);
});

watch(
  status,
  next => {
    if (!next) return;
    pathDraft.value = next.configuredPath ?? "";
  },
  { immediate: true },
);

watch(
  () => [session.value?.messages.length, session.value?.messages.at(-1)?.text.length, session.value?.pendingPermissions.length],
  () => {
    void nextTick(() => {
      const el = scrollRef.value;
      if (el) el.scrollTop = el.scrollHeight;
    });
  },
);

function authMethodLabel(id: string, fallback: string): string {
  if (id === "oauth-personal") return "使用 Google 账号登录（浏览器）";
  if (id === "oauth-business") return "使用 Gemini Enterprise 登录";
  if (id === "terminal-login") return "终端贴码登录";
  if (id === "gemini-api-key") return "使用环境变量 GEMINI_API_KEY";
  return fallback;
}

function authMethodShortLabel(id: string, fallback: string): string {
  if (id === "oauth-business") return "Gemini Enterprise";
  if (id === "terminal-login") return "终端贴码登录";
  if (id === "gemini-api-key") return "GEMINI_API_KEY";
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

async function applyPathSettings() {
  await props.store.saveSettings({
    agyPath: pathDraft.value.trim(),
  });
  pathDialogOpen.value = false;
  if (props.directory && status.value?.available && status.value.authState === "authenticated") {
    void props.store.loadDirectorySessions(props.directory);
  }
}

function normalizedParts(msg: AcpMessage): AcpMessagePart[] {
  if (msg.parts?.length) return msg.parts;
  return msg.text ? [{ type: "text", text: msg.text }] : [];
}

function isTerminalKind(tool: AcpToolCall): boolean {
  const n = tool.name.toLowerCase();
  return tool.kind === "execute" || n.includes("command") || n === "bash" || n === "shell";
}

function toolStatusLabel(state: string): string {
  if (state === "completed") return "已完成";
  if (state === "failed") return "失败";
  if (state === "pending") return "待确认";
  return "执行中";
}

function toggleToolExpand(id: string) {
  expandedTools[id] = !expandedTools[id];
}

function hasArgs(args: unknown): boolean {
  if (!args || typeof args !== "object") return false;
  return Object.keys(args as Record<string, unknown>).length > 0;
}

function formatJson(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

function shortFilePath(filePath: string): string {
  if (!filePath) return "";
  if (props.directory && filePath.startsWith(props.directory)) {
    const rest = filePath.slice(props.directory.length).replace(/^[/\\]+/, "");
    if (rest) return rest;
  }
  return filePath;
}

function buildSimpleDiffLines(oldText: string | undefined, newText: string): { kind: "add" | "del" | "ctx"; prefix: string; text: string }[] {
  const out: { kind: "add" | "del" | "ctx"; prefix: string; text: string }[] = [];
  if (oldText) {
    for (const line of oldText.split(/\r?\n/).slice(0, 60)) {
      out.push({ kind: "del", prefix: "- ", text: line });
    }
  }
  for (const line of newText.split(/\r?\n/).slice(0, 80)) {
    out.push({ kind: "add", prefix: "+ ", text: line });
  }
  return out;
}

function formatTokens(n: number): string {
  if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
  return String(n);
}

function applySlashCommand(name: string) {
  inputText.value = `/${name} `;
  textareaRef.value?.focus();
}

async function loadRootFiles() {
  if (!props.directory) return;
  try {
    const res = await useWorkspaceFiles(props.directory).list("");
    rootFiles.value = res.entries.map(e => ({ path: e.path, type: e.type }));
  } catch {
    rootFiles.value = [];
  }
}

function addFileAttachment(path: string) {
  if (!path) return;
  if (!draftAttachments.value.some(item => item.payload.type === "file" && item.payload.path === path)) {
    draftAttachments.value.push({ label: path, payload: { type: "file", path } });
  }
  filePickerOpen.value = false;
  fileFilter.value = "";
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
  await props.store.setConfig(session.value.sessionId, configId, value);
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "@" && !event.ctrlKey && !event.metaKey && !event.altKey) {
    const val = inputText.value;
    const pos = textareaRef.value?.selectionStart ?? val.length;
    if (pos === 0 || /\s/.test(val[pos - 1] ?? "")) {
      event.preventDefault();
      filePickerOpen.value = true;
      void loadRootFiles();
      void nextTick(() => fileFilterInputRef.value?.focus?.());
      return;
    }
  }
  if (event.key === "Escape" && filePickerOpen.value) {
    event.preventDefault();
    filePickerOpen.value = false;
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    void onSubmit();
  }
}

async function onSubmit() {
  if (!canSend.value) return;
  const text = inputText.value;
  const attachments = draftAttachments.value.map(item => item.payload);

  let targetSessionId = session.value?.sessionId ?? "";
  if (!targetSessionId) {
    const created = await props.store.createSession(props.directory);
    if (!created) return;
    targetSessionId = created.sessionId;
    emit("sessionCreated", targetSessionId);
  }

  inputText.value = "";
  draftAttachments.value = [];
  await props.store.sendPrompt(targetSessionId, text, attachments);
}

async function submitElicit(requestId: string) {
  if (!session.value) return;
  const answer = (elicitDrafts[requestId] ?? "").trim();
  await props.store.replyElicit(session.value.sessionId, requestId, "accept", { response: answer });
  delete elicitDrafts[requestId];
}

function focusInput() {
  expandComposer(true);
}

defineExpose({ focusInput });
</script>

<style lang="scss" scoped>
.acpConversation {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  height: 100%;
  overflow: hidden;

  .acpMirrorWarn {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    margin: var(--uiSpace6) var(--uiSpace12) 0;
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    border: 1px solid var(--uiWarningIcon);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: 12px;
    line-height: 1.5;

    svg {
      flex-shrink: 0;
      margin-top: 2px;
      color: var(--uiWarningIcon);
    }

    code {
      font-family: var(--uiFontMono);
      font-size: 11px;
    }
  }

  .acpScroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace16) var(--uiSpace20);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace14);
  }

  .acpCenterCard {
    margin: auto;
    max-width: 480px;
    width: 100%;
    padding: var(--uiSpace20);
    border-radius: var(--uiRadiusMd);
    border: 1px solid var(--uiBorderDefault);
    background: var(--uiBgSurface);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .acpAuthStage {
    margin: auto;
    width: 100%;
    max-width: 432px;
    padding: var(--uiSpace12);
  }

  .acpAuthCard {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding: 28px 24px 20px;
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgSurface);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    gap: var(--uiSpace12);

    .acpAuthIconBox {
      position: relative;
      display: grid;
      place-items: center;
      width: 48px;
      height: 48px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      box-shadow: var(--uiSurfaceRim);
      color: var(--uiTextPrimary);

      .acpAuthWarnBadge {
        position: absolute;
        right: -3px;
        bottom: -3px;
        width: 12px;
        height: 12px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiWarningIcon);
        box-shadow: 0 0 0 2.5px var(--uiBgSurface);
      }
    }

    .acpAuthStatusPill {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      height: 24px;
      padding: 0 10px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      font-variant-numeric: tabular-nums;

      .acpAuthStatusDot {
        width: 6px;
        height: 6px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiWarningIcon);
        flex-shrink: 0;
      }
    }

    .acpAuthTitle {
      margin: 2px 0 0;
      font-size: 16px;
      line-height: 1.35;
      font-weight: 600;
      color: var(--uiTextPrimary);
    }

    .acpAuthDesc {
      margin: 0;
      max-width: 360px;
      font-size: 13px;
      line-height: 1.6;
      color: var(--uiTextSecondary);

      code {
        padding: 1px 5px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillSubtle);
        font-family: var(--uiFontMono);
        font-size: 12px;
        color: var(--uiTextPrimary);
      }
    }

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

        .acpAuthSecondaryBtn {
          flex: 1 1 0;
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
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace10);
      width: 100%;
      margin-top: var(--uiSpace6);
      padding-top: var(--uiSpace12);
      border-top: 1px solid var(--uiBorderSubtle);
      font-size: var(--uiFontCaption);
      color: var(--uiTextTertiary);

      .acpAuthFootHint {
        display: inline-flex;
        align-items: center;
        flex-wrap: wrap;
        gap: 4px;
        text-align: left;

        code {
          font-family: var(--uiFontMono);
          font-size: 11.5px;
          color: var(--uiTextSecondary);
        }
      }

      .acpAuthTextLink {
        padding: 0;
        border: 0;
        background: transparent;
        color: var(--uiBrandText);
        font-family: inherit;
        font-size: var(--uiFontCaption);
        font-weight: 500;
        cursor: pointer;

        &:hover:not(:disabled) {
          text-decoration: underline;
        }

        &:disabled {
          opacity: 0.5;
          cursor: progress;
        }

        &.muted {
          color: var(--uiTextSecondary);
          flex-shrink: 0;

          &:hover:not(:disabled) {
            color: var(--uiTextPrimary);
            text-decoration: none;
          }
        }
      }
    }
  }

  .acpCardHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiTextPrimary);

    h3 {
      margin: 0;
      font-size: 15px;
      font-weight: 600;
    }
  }

  .acpCardTitle {
    margin: 0;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }

  .acpCardDesc {
    margin: 0;
    font-size: 13px;
    line-height: 1.6;
    color: var(--uiTextSecondary);

    code {
      font-family: var(--uiFontMono);
      font-size: 12px;
    }
  }

  .acpPathRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    > :first-child {
      flex: 1;
    }
  }

  .acpAuthBtns,
  .acpCardActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .acpEmptyState {
    margin: auto;
    max-width: 460px;
    text-align: center;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace10);
  }

  .acpBadgeLine {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--uiSpace6);
  }

  .acpEnginePill,
  .acpMetaPill,
  .acpSandboxPill {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 8px;
    border-radius: var(--uiRadiusFull);
    font-size: 11px;
    font-weight: 500;
  }

  .acpEnginePill {
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
  }

  .acpMetaPill {
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
  }

  .acpSandboxPill {
    background: var(--uiDiffAddTint);
    color: var(--uiSuccessText);
  }

  .acpEmptyTitle {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
    color: var(--uiTextPrimary);
  }

  .acpEmptySub {
    margin: 0;
    font-size: 13px;
    line-height: 1.6;
    color: var(--uiTextSecondary);

    code {
      font-family: var(--uiFontMono);
      font-size: 12px;
    }
  }

  .acpMessageList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace14);
    max-width: 820px;
    width: 100%;
    margin: 0 auto;
  }

  .acpMsg.user {
    display: flex;
    justify-content: flex-end;
  }

  .acpUserBubble {
    max-width: 82%;
    padding: var(--uiSpace10) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    border: 1px solid var(--uiBorderDefault);
    color: var(--uiTextPrimary);
  }

  .acpUserText {
    margin: 0;
    white-space: pre-wrap;
    word-break: break-word;
    font-size: 13.5px;
    line-height: 1.6;
  }

  .acpAttachTags {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 6px;
  }

  .acpAttachChip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 8px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiBgSurface);
    border: 1px solid var(--uiBorderDefault);
    font-size: 11px;
    color: var(--uiTextSecondary);
  }

  .acpAssistantBody {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
    min-width: 0;
  }

  .acpThinking {
    border: 1px solid var(--uiBorderDefault);
    border-radius: var(--uiRadiusMd);
    padding: 6px 10px;
    background: var(--uiFillSubtle);
    font-size: 12px;
    color: var(--uiTextSecondary);

    summary {
      cursor: pointer;
      font-weight: 500;
    }

    .acpThinkingText {
      margin: 8px 0 0;
      white-space: pre-wrap;
      word-break: break-word;
      font-family: var(--uiFontMono);
      font-size: 11.5px;
      line-height: 1.5;
    }
  }

  .acpProse {
    font-size: 13.5px;
    line-height: 1.68;
    color: var(--uiTextPrimary);
    word-break: break-word;

    :deep(.acpParagraph) {
      margin: 0 0 8px;
      &:last-child { margin-bottom: 0; }
    }

    :deep(.acpHeading) {
      margin: 12px 0 6px;
      font-weight: 600;
    }

    :deep(.acpList) {
      margin: 4px 0 8px;
      padding-left: 20px;
    }

    :deep(.acpInlineCode) {
      padding: 1px 5px;
      border-radius: 4px;
      background: var(--uiFillSubtle);
      font-family: var(--uiFontMono);
      font-size: 12px;
    }

    :deep(.acpCodeBlock) {
      position: relative;
      margin: 8px 0;
      padding: 10px 12px;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      border: 1px solid var(--uiBorderDefault);
      overflow-x: auto;
      font-family: var(--uiFontMono);
      font-size: 12px;
      line-height: 1.5;

      .acpCodeLang {
        position: absolute;
        top: 4px;
        right: 8px;
        font-size: 10px;
        color: var(--uiTextTertiary);
      }
    }
  }

  .acpToolCard {
    border: 1px solid var(--uiBorderDefault);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgSurface);
    overflow: hidden;

    .acpToolHead {
      display: flex;
      align-items: center;
      gap: 8px;
      padding: 7px 10px;
      cursor: pointer;
      font-size: 12px;
      user-select: none;

      &:hover {
        background: var(--uiFillSubtle);
      }
    }

    .acpToolDot {
      width: 7px;
      height: 7px;
      border-radius: 50%;
      flex-shrink: 0;
      background: var(--uiBrand);

      &[data-status="completed"] { background: var(--uiSuccessIcon); }
      &[data-status="failed"] { background: var(--uiDangerIcon); }
      &[data-status="pending"] { background: var(--uiWarningIcon); }
    }

    .acpToolTitle {
      font-weight: 500;
      color: var(--uiTextPrimary);
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .acpToolName {
      font-family: var(--uiFontMono);
      font-size: 11px;
      color: var(--uiTextTertiary);
    }

    .acpToolStatus {
      margin-left: auto;
      font-size: 11px;
      color: var(--uiTextSecondary);
    }

    .acpToolDetail {
      border-top: 1px solid var(--uiBorderDefault);
      padding: 8px 10px;
      display: flex;
      flex-direction: column;
      gap: 8px;
    }

    .acpToolBlockLabel {
      font-size: 11px;
      font-weight: 500;
      color: var(--uiTextTertiary);
      margin-bottom: 4px;
    }
  }

  .acpToolPre {
    margin: 0;
    padding: 8px 10px;
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    font-family: var(--uiFontMono);
    font-size: 11.5px;
    line-height: 1.45;
    max-height: 220px;
    overflow: auto;
    white-space: pre-wrap;
    word-break: break-all;
  }

  .acpDiffWrap {
    border-top: 1px solid var(--uiBorderDefault);
    display: flex;
    flex-direction: column;
  }

  .acpDiffPath {
    padding: 4px 10px;
    font-family: var(--uiFontMono);
    font-size: 11px;
    color: var(--uiTextSecondary);
    background: var(--uiFillSubtle);
  }

  .acpDiffBody {
    margin: 0;
    padding: 6px 10px;
    max-height: 220px;
    overflow: auto;
    font-family: var(--uiFontMono);
    font-size: 11.5px;
    line-height: 1.45;
  }

  .acpDiffLine {
    display: block;
    &.add { background: var(--uiDiffAddTint); color: var(--uiDiffAddText); }
    &.del { background: var(--uiDiffDelTint); color: var(--uiDiffDelText); }
  }

  .acpRunningBar {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: var(--uiTextSecondary);
  }

  .acpPermissionCard {
    border: 1px solid var(--uiBrand);
    border-radius: var(--uiRadiusMd);
    padding: var(--uiSpace12);
    background: var(--uiBrandTint);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);

    .acpPermHead {
      display: flex;
      align-items: center;
      gap: 8px;
      font-size: 13px;
      color: var(--uiTextPrimary);

      .acpPermTool {
        margin-left: auto;
        font-family: var(--uiFontMono);
        font-size: 11.5px;
        color: var(--uiTextSecondary);
      }
    }

    .acpPermActions {
      display: flex;
      flex-wrap: wrap;
      gap: 8px;
    }
  }

  // 底部浮岛输入区：与 Coda Harness messageInput.harnessSurface 保持一致的展开/收起、底部呼吸辉光与工具栏密度。
  .acpComposer.harnessSurface {
    --harnessRadius: 21px;
    --harnessCloudCore: 32%;
    --harnessCloudMid: 17%;
    --harnessCloudSoft: 6%;
    position: relative;
    z-index: 3;
    isolation: isolate;
    flex-shrink: 0;
    width: calc(100% - 48px);
    max-width: 440px;
    margin: 14px auto 28px;
    border-radius: var(--harnessRadius);
    background: transparent;
    box-shadow: none;
    overflow: visible;
    transition:
      max-width 220ms cubic-bezier(0.22, 1, 0.36, 1),
      border-radius 220ms cubic-bezier(0.22, 1, 0.36, 1);

    .harnessGlowField {
      position: absolute;
      inset: 0;
      z-index: 1;
      overflow: visible;
      pointer-events: none;

      .harnessGlowRestLayer {
        position: absolute;
        inset: 0;
        overflow: visible;
        pointer-events: none;
        opacity: 1;
        animation: acpHarnessBreathe 5s ease-in-out infinite;
      }

      .glowCloud {
        position: absolute;
        border-radius: var(--uiRadiusFull);
        pointer-events: none;
        background: radial-gradient(
          ellipse 50% 50% at 50% 50%,
          color-mix(in oklch, var(--uiBrand) var(--harnessCloudCore), transparent) 0%,
          color-mix(in oklch, var(--uiBrand) var(--harnessCloudMid), transparent) 28%,
          color-mix(in oklch, var(--uiBrand) var(--harnessCloudSoft), transparent) 52%,
          transparent 72%
        );
        will-change: transform, opacity;
      }

      .cloudLeft {
        left: -14px;
        bottom: -14px;
        width: 38%;
        height: 42px;
        animation: acpCloudDriftA 11.3s ease-in-out infinite;
      }

      .cloudMidLeft {
        left: 16%;
        bottom: -16px;
        width: 34%;
        height: 38px;
        animation: acpCloudDriftB 13.7s ease-in-out infinite;
      }

      .cloudMidRight {
        left: 46%;
        bottom: -17px;
        width: 38%;
        height: 40px;
        animation: acpCloudDriftC 16.9s ease-in-out infinite;
      }

      .cloudRight {
        right: -14px;
        bottom: -13px;
        width: 34%;
        height: 40px;
        animation: acpCloudDriftD 9.7s ease-in-out infinite;
      }

      .cloudDrift {
        left: 30%;
        bottom: -15px;
        width: 34%;
        height: 36px;
        animation: acpCloudDriftE 19.3s ease-in-out infinite;
      }
    }

    > .harnessCardShell {
      position: relative;
      z-index: 2;
      border-radius: inherit;
      background: var(--uiBgSurface);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        box-shadow var(--uiDurationFast) var(--uiEaseStandard);
    }

    &.harnessCollapsed {
      cursor: text;

      &:hover {
        --harnessCloudCore: 38%;
        --harnessCloudMid: 21%;
        --harnessCloudSoft: 8%;
      }

      .acpTextarea {
        padding: 10px 44px 10px 14px;
        min-height: 42px;
      }
    }

    &.harnessExpanded {
      --harnessRadius: 14px;
      max-width: 660px;
      border-radius: var(--harnessRadius);
      transition:
        max-width 250ms cubic-bezier(0.22, 1, 0.36, 1),
        border-radius 240ms cubic-bezier(0.22, 1, 0.36, 1);

      .acpTextarea {
        padding: 10px 14px 4px 14px;
        min-height: 36px;
      }

      .harnessActionsDrawer {
        grid-template-rows: 1fr;
        transition: grid-template-rows 240ms cubic-bezier(0.22, 1, 0.36, 1);

        .senderActions {
          opacity: 1;
          transform: translate3d(0, 0, 0);
          pointer-events: auto;
          transition:
            opacity 170ms cubic-bezier(0.22, 1, 0.36, 1) 25ms,
            transform 220ms cubic-bezier(0.22, 1, 0.36, 1) 20ms;
        }
      }
    }

    &.harnessOverflowVisible .harnessActionsDrawer > .senderActionsInner {
      overflow: visible;
    }

    .attachmentDropHint {
      position: absolute;
      inset: 0;
      z-index: 13;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace4);
      border-radius: inherit;
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBody);
      font-weight: 500;
      pointer-events: none;

      > svg { color: var(--uiTextSecondary); }
      small { color: var(--uiTextSecondary); font-size: var(--uiFontLabel); font-weight: 400; }
    }

    .acpDraftAttachments {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace6);
      padding: 10px 12px 0;
    }

    .acpDraftChip {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      padding: 2px 8px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      border: 1px solid var(--uiBorderDefault);
      font-size: 11.5px;
      color: var(--uiTextPrimary);

      .acpChipRemove {
        border: none;
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;
        padding: 0 2px;

        &:hover { color: var(--uiTextPrimary); }
      }
    }

    .senderBody {
      position: relative;
      display: flex;
      flex-direction: column;
    }

    .senderInput {
      position: relative;
      display: flex;
    }

    .acpTextarea {
      display: block;
      width: 100%;
      box-sizing: border-box;
      resize: none;
      border: 0;
      outline: none;
      background: transparent;
      color: var(--uiTextPrimary);
      font-family: inherit;
      font-size: 14px;
      line-height: 22px;
      max-height: 164px;
      overflow-y: auto;

      &::placeholder {
        color: var(--uiTextTertiary);
      }

      &::-webkit-scrollbar { width: 5px; }
      &::-webkit-scrollbar-track { background: transparent; }
      &::-webkit-scrollbar-thumb { border-radius: var(--uiRadiusFull); background: var(--uiFillStrong); }
    }

    .harnessActionsDrawer {
      display: grid;
      grid-template-rows: 0fr;
      transition: grid-template-rows 200ms cubic-bezier(0.22, 1, 0.36, 1);

      > .senderActionsInner {
        min-height: 0;
        overflow: hidden;
      }

      .senderActions {
        display: flex;
        align-items: center;
        justify-content: flex-end;
        flex-wrap: nowrap;
        gap: 4px;
        padding: 4px 44px 7px 10px;
        opacity: 0;
        transform: translate3d(0, -4px, 0);
        pointer-events: none;
        transition:
          opacity 110ms var(--uiEaseExit),
          transform 140ms var(--uiEaseExit);
        will-change: transform, opacity;

        > :not(.harnessLeadingControls) {
          flex-shrink: 0;
        }

        .harnessLeadingControls {
          display: flex;
          flex: 1 1 0;
          flex-wrap: nowrap;
          align-items: center;
          gap: var(--uiSpace4);
          min-width: 0;
          margin-right: auto;

          .harnessPlusButton {
            width: 28px;
            height: 28px;
            flex-shrink: 0;
            margin: 0;
            padding: 0;
            border-radius: var(--uiRadiusFull);
            color: var(--uiTextSecondary);

            &[aria-expanded="true"] {
              background: var(--uiFillDefault);
              color: var(--uiTextPrimary);
            }
          }

          .acpModelSlot {
            flex: 1 1 0;
            min-width: 0;
            max-width: 220px;

            .acpModelTrigger {
              display: inline-flex;
              align-items: center;
              gap: 6px;
              max-width: 100%;
              min-height: 28px;
              padding: 0 8px;
              border: 0;
              border-radius: var(--uiRadiusFull);
              background: transparent;
              color: var(--uiTextPrimary);
              font-family: inherit;
              font-size: var(--uiFontCaption);
              font-weight: 500;
              cursor: pointer;
              transition:
                background-color var(--uiDurationFast) var(--uiEaseStandard),
                box-shadow var(--uiDurationFast) var(--uiEaseStandard);

              &:hover:not(:disabled):not(.isOpen) {
                background: var(--uiFillSubtle);
              }

              &.isOpen:not(:disabled),
              &:focus-visible {
                outline: none;
                background: var(--uiBgElevated);
                box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
              }

              &:disabled {
                opacity: 0.45;
                cursor: not-allowed;
              }

              .acpModelIcon {
                flex-shrink: 0;
                color: var(--uiTextSecondary);
              }

              .acpModelName {
                overflow: hidden;
                text-overflow: ellipsis;
                white-space: nowrap;
              }

              .acpModelChevron {
                flex-shrink: 0;
                color: var(--uiTextTertiary);
              }
            }
          }
        }

        .acpThinkingTrigger {
          position: relative;
          display: inline-flex;
          align-items: center;
          justify-content: center;
          flex-shrink: 0;
          height: 24px;
          padding: 0 var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          font-family: inherit;
          font-size: var(--uiFontCaption);
          line-height: 1;
          font-weight: 500;
          white-space: nowrap;
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover:not(:disabled) {
            background: var(--uiFillStrong);
            color: var(--uiTextPrimary);
          }

          &:focus-visible {
            outline: none;
            background: var(--uiBrandTintStrong);
            color: var(--uiTextPrimary);
          }

          &.isExplicit {
            background: var(--uiBrandTint);
            color: var(--uiBrandText);

            &:hover:not(:disabled),
            &.isOpen:not(:disabled) {
              background: var(--uiBrandTintStrong);
              color: var(--uiBrandText);
            }
          }

          &:disabled {
            opacity: 0.45;
            cursor: not-allowed;
          }
        }

        .acpUsageChip {
          font-size: var(--uiFontCaption);
          color: var(--uiTextTertiary);
          padding: 0 4px;
        }

        .acpActionIconBtn {
          width: 28px;
          height: 28px;
          flex-shrink: 0;
          margin: 0;
          padding: 0;
          border-radius: var(--uiRadiusFull);
          color: var(--uiTextSecondary);

          &.isWarn { color: var(--uiWarningIcon); }
          &.isActive { background: var(--uiBrandTint); color: var(--uiBrandText); }
        }
      }
    }

    .harnessSendCluster {
      position: absolute;
      right: 6px;
      bottom: 6px;
      z-index: 12;
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);

      .sendButton {
        width: 30px;
        height: 30px;
        margin-left: 0;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

        &:active:not(:disabled) {
          transform: scale(0.92);
        }
      }
    }

    .acpHiddenInput {
      display: none;
    }

    .acpFloatingPopup {
      position: absolute;
      left: 0;
      right: 0;
      bottom: calc(100% + 8px);
      z-index: 20;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);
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

        &:hover { background: var(--uiFillSubtle); }
      }

      .acpSlashName {
        font-family: var(--uiFontMono);
        font-size: 12px;
        font-weight: 600;
        color: var(--uiBrandText);
        flex-shrink: 0;
      }

      .acpSlashDesc {
        font-size: 12px;
        color: var(--uiTextSecondary);
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .acpFilePopup {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);

      .acpFilePopHead {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);

        .acpPopupClose {
          width: 24px;
          height: 24px;
          flex-shrink: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextSecondary);
          font-size: 16px;
          line-height: 1;
          cursor: pointer;

          &:hover { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
        }
      }

      .acpFileList {
        list-style: none;
        margin: 0;
        padding: 0;
        max-height: 200px;
        overflow-y: auto;
      }

      .acpFileItem {
        width: 100%;
        text-align: left;
        border: none;
        background: transparent;
        padding: 5px 8px;
        border-radius: var(--uiRadiusSm);
        font-family: var(--uiFontMono);
        font-size: 11.5px;
        color: var(--uiTextPrimary);
        cursor: pointer;

        &:hover { background: var(--uiFillSubtle); }
      }
    }
  }

  .acpSpin {
    animation: acpSpinAnim 1s linear infinite;
  }
}

:global(:root.dark .acpConversation .acpComposer.harnessSurface),
:global(:root[data-theme="dark"] .acpConversation .acpComposer.harnessSurface) {
  --harnessCloudCore: 46%;
  --harnessCloudMid: 25%;
  --harnessCloudSoft: 9%;
}

:global(:root.dark .acpConversation .acpComposer.harnessSurface.harnessCollapsed:hover),
:global(:root[data-theme="dark"] .acpConversation .acpComposer.harnessSurface.harnessCollapsed:hover) {
  --harnessCloudCore: 54%;
  --harnessCloudMid: 30%;
  --harnessCloudSoft: 11%;
}

:global(.acpOptionMenu) {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  max-height: min(50vh, 320px);
  overflow-y: auto;
}

:global(.acpOptionMenu .acpOptionRow) {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  width: 100%;
  padding: var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);
}

:global(.acpOptionMenu .acpOptionRow[aria-checked="true"]) {
  background: var(--uiFillSubtle);
}

:global(.acpOptionMenu .acpOptionRow:hover) {
  background: var(--uiFillDefault);
}

:global(.acpOptionMenu .acpOptionLeadIcon) {
  flex-shrink: 0;
  margin-top: 2px;
  color: var(--uiTextSecondary);
}

:global(.acpOptionMenu .acpOptionText) {
  display: flex;
  flex: 1;
  min-width: 0;
  flex-direction: column;
  gap: 2px;
}

:global(.acpOptionMenu .acpOptionText strong) {
  font-size: var(--uiFontCaption);
  font-weight: 600;
  color: var(--uiTextPrimary);
}

:global(.acpOptionMenu .acpOptionText span) {
  font-size: 11.5px;
  line-height: 1.4;
  color: var(--uiTextSecondary);
}

:global(.acpOptionMenu .acpOptionCheck) {
  flex-shrink: 0;
  margin-top: 2px;
  color: var(--uiBrand);
}

:global(.acpOptionMenu .acpOptionFoot) {
  margin: var(--uiSpace4) 0 0;
  padding: var(--uiSpace6) var(--uiSpace8) var(--uiSpace2);
  border-top: 1px solid var(--uiBorderSubtle);
  font-size: 11px;
  color: var(--uiTextTertiary);
}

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

@keyframes acpHarnessBreathe {
  0% { opacity: 1; }
  44% { opacity: 0.42; }
  58% { opacity: 0.4; }
  94%, 100% { opacity: 1; }
}

@keyframes acpCloudDriftA {
  0%, 100% { transform: translate3d(0, 0, 0) scale(1, 1); opacity: 0.92; }
  38% { transform: translate3d(12px, 1px, 0) scale(1.06, 0.95); opacity: 0.54; }
  72% { transform: translate3d(5px, -1px, 0) scale(0.96, 1.03); opacity: 1; }
}

@keyframes acpCloudDriftB {
  0%, 100% { transform: translate3d(-8px, 0, 0) scale(0.96, 1.02); opacity: 0.62; }
  46% { transform: translate3d(16px, -1px, 0) scale(1.08, 0.93); opacity: 1; }
  78% { transform: translate3d(4px, 1px, 0) scale(0.92, 1.04); opacity: 0.46; }
}

@keyframes acpCloudDriftC {
  0%, 100% { transform: translate3d(10px, 0, 0) scale(1.05, 0.96); opacity: 0.96; }
  34% { transform: translate3d(-12px, 1px, 0) scale(0.94, 1.04); opacity: 0.5; }
  68% { transform: translate3d(2px, -1px, 0) scale(1.03, 0.98); opacity: 0.88; }
}

@keyframes acpCloudDriftD {
  0%, 100% { transform: translate3d(0, 0, 0) scale(0.98, 1.03); opacity: 0.58; }
  42% { transform: translate3d(-10px, -1px, 0) scale(1.05, 0.95); opacity: 0.96; }
  76% { transform: translate3d(-3px, 1px, 0) scale(0.94, 1.02); opacity: 0.72; }
}

@keyframes acpCloudDriftE {
  0%, 100% { transform: translate3d(-18px, 0, 0) scale(0.95, 1); opacity: 0.34; }
  52% { transform: translate3d(22px, 0, 0) scale(1.08, 0.96); opacity: 0.82; }
}

@media (prefers-reduced-motion: reduce) {
  .acpConversation .acpComposer.harnessSurface {
    transition: none;

    .harnessGlowField .harnessGlowRestLayer,
    .harnessGlowField .glowCloud,
    .harnessActionsDrawer,
    .harnessActionsDrawer .senderActions {
      animation: none;
      transition: none;
    }
  }
}
</style>

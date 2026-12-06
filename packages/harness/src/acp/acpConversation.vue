<template>
  <div class="acpConversation">
    <!-- 远端镜像工作区待审提醒（A-D9） -->
    <div v-if="mirrorPendingCount > 0" class="acpMirrorWarn" role="alert">
      <icon-alert-triangle :size="15" aria-hidden="true" />
      <span>
        当前镜像工作区存在 {{ mirrorPendingCount }} 项待审远端改动；Antigravity（agy）在独立子进程中执行本地命令，不受 Coda 信任门拦截，建议先在同步面板完成审阅或开启 <code>--sandbox</code>。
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

      <!-- 未登录官方认证卡（C-3：凭据零接触，完全委派 agy） -->
      <div v-else-if="status && status.authState === 'authRequired'" class="acpCenterCard">
        <div class="acpCardHead">
          <icon-shield-check :size="20" aria-hidden="true" />
          <h3>请登录官方 Antigravity 账号</h3>
        </div>
        <p class="acpCardDesc">
          认证由本机官方 <code>agy acp</code> 直接完成，Coda 不会读取、保存或中转任何凭据。登录完成后即可使用账号下的 Gemini 系列模型。
        </p>
        <div class="acpAuthBtns">
          <actionButton
            v-for="method in primaryAuthMethods"
            :key="method.id"
            :variant="method.id === 'oauth-personal' ? 'ink' : 'default'"
            size="small"
            :disabled="store.authenticating.value"
            @click="onAuthenticate(method.id)">
            <icon-loader-2 v-if="store.authenticating.value && activeAuthMethod === method.id" class="acpSpin" :size="14" aria-hidden="true" />
            <span>{{ authMethodLabel(method.id, method.name) }}</span>
          </actionButton>
        </div>
        <div class="acpCardActions">
          <actionButton size="small" :disabled="store.loadingStatus.value" @click="store.refreshStatus(true)">
            我已在终端登录，刷新状态
          </actionButton>
          <actionButton size="small" @click="emit('switchToCoda')">
            切回 Coda 内核
          </actionButton>
        </div>
      </div>

      <!-- 空会话欢迎态 -->
      <div v-else-if="!session || !session.messages.length" class="acpEmptyState">
        <div class="acpBadgeLine">
          <span class="acpEnginePill">Antigravity · ACP v1</span>
          <span v-if="status?.agyVersion" class="acpMetaPill tabularNums">agy {{ status.agyVersion }}</span>
          <span v-if="activeTierName" class="acpMetaPill">{{ activeTierName }}</span>
          <span v-if="status?.sandbox" class="acpSandboxPill">Sandbox</span>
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

    <!-- 底部输入浮岛 -->
    <div v-if="isReady" class="acpComposerDock">
      <!-- Slash Command 自动补全浮层 -->
      <div v-if="matchingCommands.length" class="acpSlashPopup" role="listbox" aria-label="Antigravity 斜线命令">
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

      <!-- 附件预览行 -->
      <div v-if="draftAttachments.length" class="acpDraftAttachments">
        <span v-for="(item, idx) in draftAttachments" :key="idx" class="acpDraftChip">
          <icon-paperclip :size="12" aria-hidden="true" />
          <span>{{ item.label }}</span>
          <button type="button" class="acpChipRemove" aria-label="移除附件" @click="draftAttachments.splice(idx, 1)">×</button>
        </span>
      </div>

      <div class="acpInputShell">
        <textarea
          ref="textareaRef"
          v-model="inputText"
          class="acpTextarea"
          rows="2"
          :disabled="store.loadingSession.value"
          :placeholder="session?.running ? '输入消息以引导当前执行，Enter 发送…' : '向 Antigravity 发送指令，支持 / 命令、粘贴截图或附加工作区文件…'"
          @keydown="onKeydown"
          @paste="onPaste" />

        <div class="acpToolbar">
          <div class="acpToolLeft">
            <!-- 动态 ACP 配置项（Model / Thinking Level / Mode） -->
            <template v-if="session?.configOptions?.length">
              <label
                v-for="opt in session.configOptions"
                :key="opt.id"
                class="acpSelectWrap"
                :title="opt.id === 'model' ? '依 Antigravity 官方 ACP 规范，显示账号可用的 Gemini 系列模型' : opt.name">
                <select
                  class="acpMiniSelect"
                  :value="opt.currentValue"
                  :aria-label="opt.name"
                  @change="onChangeConfig(opt.id, ($event.target as HTMLSelectElement).value)">
                  <option v-for="choice in opt.options" :key="choice.value" :value="choice.value">
                    {{ choice.name }}
                  </option>
                </select>
              </label>
            </template>

            <!-- 附加工作区文件 -->
            <popoverPanel
              v-model:visible="filePickerOpen"
              trigger="click"
              placement="top-start"
              :width="300"
              panelLabel="附加工作区文件">
              <template #reference>
                <button
                  type="button"
                  class="acpIconBtn"
                  title="附加工作区文件作为上下文"
                  aria-label="附加工作区文件"
                  @click="loadRootFiles">
                  <icon-at :size="15" aria-hidden="true" />
                </button>
              </template>
              <div class="acpFilePop">
                <textInput v-model="fileFilter" size="small" placeholder="输入相对路径或筛选当前目录…" />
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
            </popoverPanel>

            <!-- 附加图片 -->
            <button
              v-if="status?.promptCapabilities?.image"
              type="button"
              class="acpIconBtn"
              title="附加图片"
              aria-label="附加图片"
              @click="imageInputRef?.click()">
              <icon-photo :size="15" aria-hidden="true" />
            </button>
            <input
              ref="imageInputRef"
              type="file"
              accept="image/*"
              class="acpHiddenInput"
              @change="onImageSelected" />

            <!-- 透明运行参数与沙盒开关（C-6） -->
            <popoverPanel
              v-model:visible="settingsPopOpen"
              trigger="click"
              placement="top-start"
              :width="320"
              panelLabel="Antigravity 运行配置">
              <template #reference>
                <button
                  type="button"
                  class="acpIconBtn"
                  :class="{ active: status?.sandbox }"
                  title="Antigravity 启动参数与沙盒设置"
                  aria-label="Antigravity 运行配置">
                  <icon-settings :size="15" aria-hidden="true" />
                </button>
              </template>
              <div class="acpSettingsPop">
                <div class="acpSettingsRow">
                  <span class="acpSettingsLabel">可执行路径</span>
                  <code class="acpSettingsVal">{{ status?.agyPath || "自动探测" }}</code>
                </div>
                <div class="acpSettingsRow">
                  <span class="acpSettingsLabel">生效参数</span>
                  <code class="acpSettingsVal">agy {{ (status?.launchArgs ?? ["acp"]).join(" ") }}</code>
                </div>
                <div class="acpSettingsToggle">
                  <checkBox v-model="sandboxDraft" label="启用终端沙盒（--sandbox）" />
                </div>
                <div class="acpPathRow">
                  <textInput v-model="pathDraft" size="small" placeholder="留空自动探测 PATH 中的 agy" />
                  <actionButton variant="ink" size="small" :disabled="store.loadingStatus.value" @click="applyPathSettings">
                    应用
                  </actionButton>
                </div>
                <p class="acpSettingsHint">
                  如实申报 Coda Harness 客户端身份，依官方 ACP 规范提供账号可用的 Gemini 模型；默认不跳过权限确认。
                </p>
              </div>
            </popoverPanel>
          </div>

          <div class="acpToolRight">
            <span v-if="session?.usage?.totalTokens" class="acpUsageChip tabularNums" title="本会话累计 Token">
              {{ formatTokens(session.usage.totalTokens) }} tok
            </span>
            <button
              v-if="session?.running"
              type="button"
              class="acpStopBtn"
              title="中止当前回合"
              aria-label="中止当前回合"
              @click="store.cancelTurn(session.sessionId)">
              <icon-player-stop :size="14" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="acpSendBtn"
              :disabled="!canSend"
              :title="session?.running ? '发送插话引导' : '发送消息'"
              aria-label="发送消息"
              @click="onSubmit">
              <icon-send :size="14" aria-hidden="true" />
            </button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, reactive, ref, watch } from "vue";
import type { AcpMessage, AcpMessagePart, AcpPromptAttachment, AcpToolCall } from "@coda/contracts/harnessAcp";
import {
  IconAlertTriangle,
  IconAt,
  IconFileDiff,
  IconLoader2,
  IconPaperclip,
  IconPhoto,
  IconPlayerStop,
  IconSend,
  IconSettings,
  IconShieldCheck,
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

const { useWorkspaceFiles, toast, components: { actionButton, textInput, popoverPanel, checkBox } } = useHost();

const scrollRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();
const imageInputRef = ref<HTMLInputElement>();

const inputText = ref("");
const pathDraft = ref("");
const sandboxDraft = ref(false);
const activeAuthMethod = ref("");
const filePickerOpen = ref(false);
const settingsPopOpen = ref(false);
const fileFilter = ref("");
const rootFiles = ref<{ path: string; type: string }[]>([]);
const expandedTools = reactive<Record<string, boolean>>({});
const elicitDrafts = reactive<Record<string, string>>({});

type DraftAttachment = { label: string; payload: AcpPromptAttachment };
const draftAttachments = ref<DraftAttachment[]>([]);

const status = computed(() => props.store.status.value);
const session = computed(() => props.store.activeSession.value);
const isReady = computed(() => Boolean(status.value?.available && status.value.authState !== "authRequired"));
const activeTierName = computed(() => session.value?.tier?.name || status.value?.tier?.name || "");

const primaryAuthMethods = computed(() => {
  const list = status.value?.authMethods ?? [];
  if (list.length) return list;
  return [
    { id: "oauth-personal", name: "Log in with Google", description: "" },
    { id: "oauth-business", name: "Log in with Gemini Enterprise", description: "" },
  ];
});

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

watch(
  status,
  next => {
    if (!next) return;
    pathDraft.value = next.configuredPath ?? "";
    sandboxDraft.value = Boolean(next.sandbox);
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
    sandbox: sandboxDraft.value,
  });
  settingsPopOpen.value = false;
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
  textareaRef.value?.focus();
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

  .acpComposerDock {
    position: relative;
    flex-shrink: 0;
    padding: var(--uiSpace8) var(--uiSpace16) var(--uiSpace12);
    max-width: 852px;
    width: 100%;
    margin: 0 auto;
  }

  .acpSlashPopup {
    position: absolute;
    left: var(--uiSpace16);
    right: var(--uiSpace16);
    bottom: calc(100% - 4px);
    max-height: 220px;
    overflow-y: auto;
    border-radius: var(--uiRadiusMd);
    border: 1px solid var(--uiBorderControl);
    background: var(--uiBgSurface);
    box-shadow: var(--uiShadowDialog);
    padding: 4px;
    z-index: 20;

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

      &:hover {
        background: var(--uiFillSubtle);
      }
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

  .acpDraftAttachments {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 6px;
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
    }
  }

  .acpInputShell {
    border: 1px solid var(--uiBorderControl);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgSurface);
    padding: var(--uiSpace10) var(--uiSpace12) var(--uiSpace8);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    &:focus-within {
      border-color: var(--uiBrand);
    }
  }

  .acpTextarea {
    width: 100%;
    resize: none;
    border: none;
    outline: none;
    background: transparent;
    color: var(--uiTextPrimary);
    font-family: inherit;
    font-size: 13.5px;
    line-height: 1.55;
    min-height: 44px;
    max-height: 180px;
  }

  .acpToolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .acpToolLeft,
  .acpToolRight {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .acpMiniSelect {
    height: 26px;
    max-width: 165px;
    padding: 0 8px;
    border-radius: var(--uiRadiusSm);
    border: 1px solid var(--uiBorderDefault);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font-size: 11.5px;
    cursor: pointer;
  }

  .acpIconBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;

    &:hover,
    &.active {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }
  }

  .acpHiddenInput {
    display: none;
  }

  .acpUsageChip {
    font-size: 11px;
    color: var(--uiTextTertiary);
  }

  .acpStopBtn,
  .acpSendBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border: none;
    border-radius: var(--uiRadiusFull);
    cursor: pointer;
  }

  .acpStopBtn {
    background: var(--uiDiffDelTint);
    color: var(--uiDangerIcon);
  }

  .acpSendBtn {
    background: var(--uiBrand);
    color: var(--uiTextOnBrand);

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }
  }

  .acpFilePop,
  .acpSettingsPop {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 4px;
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

    &:hover {
      background: var(--uiFillSubtle);
    }
  }

  .acpSettingsRow {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .acpSettingsLabel {
    font-size: 11px;
    color: var(--uiTextTertiary);
  }

  .acpSettingsVal {
    font-family: var(--uiFontMono);
    font-size: 11px;
    color: var(--uiTextPrimary);
    word-break: break-all;
  }

  .acpSettingsHint {
    margin: 0;
    font-size: 11px;
    line-height: 1.5;
    color: var(--uiTextTertiary);
  }

  .acpSpin {
    animation: acpSpinAnim 1s linear infinite;
  }
}

@keyframes acpSpinAnim {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}
</style>

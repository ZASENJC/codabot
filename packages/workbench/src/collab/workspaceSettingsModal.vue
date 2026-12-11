<template>
  <collabModal
    :modelValue="modelValue"
    width="840px"
    wide
    bare
    @update:modelValue="emit('update:modelValue', $event)">
    <div class="settingsSplit">
      <aside class="settingsNav" aria-label="空间设置分类">
        <div class="navHeaderRow">
          <div class="navHeader">空间设置</div>
          <button type="button" class="closeBtn mobileOnly" aria-label="关闭设置" @click="emit('update:modelValue', false)">
            <icon-x :size="16" aria-hidden="true" />
          </button>
        </div>
        <nav class="navItems">
          <button
            v-for="item in navItems"
            :key="item.id"
            type="button"
            class="navBtn"
            :aria-pressed="activePane === item.id"
            @click="activePane = item.id">
            <component :is="item.icon" :size="16" aria-hidden="true" />
            <span>{{ item.label }}</span>
          </button>
        </nav>
      </aside>

      <section class="settingsContent">
        <header class="paneHeader">
          <h2 class="paneTitle">{{ currentNavLabel }}</h2>
          <button type="button" class="closeBtn" aria-label="关闭设置" @click="emit('update:modelValue', false)">
            <icon-x :size="16" aria-hidden="true" />
          </button>
        </header>

        <div class="paneScroll">
          <!-- 1. 成员与邀请码 -->
          <div v-if="activePane === 'members'" class="paneStack">
            <div v-if="workspace.mode !== 'online'" class="infoBox">
              <icon-device-desktop :size="16" aria-hidden="true" />
              <span>当前为离线本地协作空间，仅包含本地所有者（localOwner）。部署或连接在线 Cloudflare Worker 后可管理多人角色与生成邀请码。</span>
            </div>

            <section class="blockCard">
              <h3>团队成员（{{ members.length }}）</h3>
              <ul class="memberList">
                <li v-for="m in members" :key="m.id" class="memberRow">
                  <div class="memberInfo">
                    <strong>{{ m.displayName }}</strong>
                    <span class="subMeta">{{ m.id }} · {{ m.status === "active" ? "正常" : "已停用" }}</span>
                  </div>
                  <div class="memberControls">
                    <dropdownMenu
                      placement="bottom-end"
                      menuLabel="调整成员角色"
                      @command="(cmd: unknown) => onMemberRoleCommand(m, cmd)">
                      <button
                        type="button"
                        class="miniSelectTrigger"
                        :disabled="!canAdmin || workspace.mode !== 'online' || readOnly">
                        <span>{{ roleText(m.role) }}</span>
                        <icon-chevron-down :size="13" aria-hidden="true" />
                      </button>
                      <template #dropdown>
                        <dropdownItem v-for="r in roleOptions" :key="r.value" :command="r.value" :selected="m.role === r.value">
                          {{ r.label }}
                        </dropdownItem>
                      </template>
                    </dropdownMenu>
                    <actionButton
                      v-if="canAdmin && workspace.mode === 'online' && !readOnly"
                      variant="secondary"
                      size="small"
                      @click="toggleMemberStatus(m)">
                      {{ m.status === "active" ? "停用" : "恢复" }}
                    </actionButton>
                  </div>
                </li>
              </ul>
            </section>

            <section v-if="workspace.mode === 'online'" class="blockCard">
              <h3>生成团队邀请码</h3>
              <form v-if="canAdmin && !readOnly" class="inlineForm" @submit.prevent="generateInvite">
                <dropdownMenu placement="bottom-start" menuLabel="选择邀请角色" @command="onInviteRoleCommand">
                  <button type="button" class="miniSelectTrigger">
                    <span>{{ roleText(inviteForm.role) }}</span>
                    <icon-chevron-down :size="13" aria-hidden="true" />
                  </button>
                  <template #dropdown>
                    <dropdownItem command="editor" :selected="inviteForm.role === 'editor'">编辑者 (editor)</dropdownItem>
                    <dropdownItem command="viewer" :selected="inviteForm.role === 'viewer'">只读成员 (viewer)</dropdownItem>
                    <dropdownItem command="admin" :selected="inviteForm.role === 'admin'">管理员 (admin)</dropdownItem>
                  </template>
                </dropdownMenu>
                <input v-model.number="inviteForm.maxUses" type="number" min="1" class="textInput short" placeholder="可用次数" title="可用次数" />
                <input v-model.number="inviteForm.expiresHours" type="number" min="1" class="textInput short" placeholder="有效期(小时)" title="有效期(小时)" />
                <actionButton nativeType="submit" variant="ink" size="medium" :loading="inviteBusy">
                  <icon-plus :size="14" aria-hidden="true" />
                  <span>生成邀请码</span>
                </actionButton>
              </form>

              <div v-if="newInviteCode" class="secretHighlight">
                <div class="secretRow">
                  <span>新邀请码（仅展示一次，请立即发给团队成员）：</span>
                  <code>{{ newInviteCode }}</code>
                </div>
                <actionButton variant="secondary" size="small" @click="copyText(newInviteCode, '邀请码已复制')">
                  <icon-copy :size="14" aria-hidden="true" />
                  <span>复制邀请码</span>
                </actionButton>
              </div>

              <ul v-if="invites.length" class="inviteList">
                <li v-for="inv in invites" :key="inv.id" class="inviteRow">
                  <div>
                    <strong>{{ inv.role }}</strong>
                    <span class="subMeta"> · 已用 {{ inv.usedCount }}/{{ inv.maxUses ?? "不限" }}</span>
                    <span v-if="inv.revokedAt" class="revokedTag">已吊销</span>
                  </div>
                  <actionButton
                    v-if="canAdmin && !inv.revokedAt && !readOnly"
                    variant="danger"
                    size="small"
                    @click="handleRevokeInvite(inv)">
                    <icon-trash :size="14" aria-hidden="true" />
                    <span>吊销</span>
                  </actionButton>
                </li>
              </ul>
            </section>
          </div>

          <!-- 2. 远端与本机 MCP 接入配置 -->
          <div v-else-if="activePane === 'mcp'" class="paneStack">
            <!-- 2a. 本机协作空间工具包授权（coda_wst_，设计 workWorkspaceToolkitDesign §5）：只在本机桌面可用。 -->
            <section v-if="toolkit" class="blockCard">
              <h3>外部 Agent 授权（本机 MCP · 协作空间工具包）</h3>
              <p class="subMeta">
                给 Claude Code、Codex 等外部 Agent 签发作用域令牌，经本机 <code>/mcp</code> 或 stdio 桥使用协作空间工具。
                删除、历史覆盖恢复、公开分享、开启调研、CSV 导入与本机文件上传会在 Coda 桌面弹授权卡，外部客户端无法自批。
              </p>
              <form class="tokenForm" @submit.prevent="issueToolkitGrant">
                <input v-model="grantForm.name" type="text" class="textInput" maxlength="60" placeholder="授权名称（如：claude-code-运维助手）" required />
                <div class="scopeGrid" role="group" aria-label="工具子集">
                  <button
                    v-for="item in subsetOptions"
                    :key="item.id"
                    type="button"
                    role="checkbox"
                    class="scopeCheck"
                    :aria-checked="grantForm.subsets.includes(item.id)"
                    :title="item.hint"
                    @click="toggleGrantSubset(item.id)">
                    <icon-check v-if="grantForm.subsets.includes(item.id)" :size="13" aria-hidden="true" />
                    <span>{{ item.label }}</span>
                  </button>
                </div>
                <div class="scopeGrid" role="group" aria-label="空间范围">
                  <button type="button" role="checkbox" class="scopeCheck" :aria-checked="grantForm.onlyThis" @click="grantForm.onlyThis = !grantForm.onlyThis">
                    <icon-check v-if="grantForm.onlyThis" :size="13" aria-hidden="true" />
                    <span>只限当前空间「{{ workspace.name }}」</span>
                  </button>
                </div>
                <div class="directoryRow">
                  <input v-model="grantForm.directory" type="text" class="textInput" placeholder="本机目录（勾选「本机文件上传」时必填，绝对路径）" />
                  <actionButton variant="secondary" size="small" @click="pickGrantDirectory">
                    <icon-folder :size="14" aria-hidden="true" />
                    <span>选择</span>
                  </actionButton>
                </div>
                <button type="button" role="checkbox" class="scopeCheck riskCheck" :aria-checked="grantForm.acceptRisk" @click="grantForm.acceptRisk = !grantForm.acceptRisk">
                  <icon-check v-if="grantForm.acceptRisk" :size="13" aria-hidden="true" />
                  <span>我了解：外部 Agent 自身的本机工具不受 Coda 管控，令牌泄露等同于授权范围内的协作空间访问</span>
                </button>
                <div class="formEnd">
                  <actionButton
                    nativeType="submit"
                    variant="ink"
                    size="medium"
                    :loading="grantBusy"
                    :disabled="!grantForm.name.trim() || !grantForm.subsets.length || !grantForm.acceptRisk">
                    <icon-plus :size="14" aria-hidden="true" />
                    <span>签发授权</span>
                  </actionButton>
                </div>
              </form>

              <div v-if="issuedGrant" class="secretHighlight">
                <div class="secretRow">
                  <strong>新授权令牌（仅此时展示，请立即配置到外部 Agent）：</strong>
                  <code>{{ issuedGrant.token }}</code>
                </div>
                <div class="copyRow">
                  <actionButton variant="secondary" size="small" @click="copyText(issuedGrant.token, '已复制令牌')">
                    <icon-copy :size="14" aria-hidden="true" />
                    <span>复制令牌</span>
                  </actionButton>
                  <actionButton variant="ink" size="small" @click="copyText(toolkitStdioSnippet, '已复制 stdio 接入 JSON')">
                    <icon-copy :size="14" aria-hidden="true" />
                    <span>复制 stdio 接入 JSON</span>
                  </actionButton>
                  <actionButton v-if="toolkitHttpSnippet" variant="secondary" size="small" @click="copyText(toolkitHttpSnippet, '已复制 HTTP 接入 JSON')">
                    <icon-copy :size="14" aria-hidden="true" />
                    <span>复制 HTTP 接入 JSON</span>
                  </actionButton>
                </div>
                <pre class="snippetPre"><code>{{ toolkitStdioSnippet }}</code></pre>
              </div>

              <p v-if="!toolkit.grants.length" class="subMeta">暂无外部 Agent 授权</p>
              <ul v-else class="inviteList">
                <li v-for="grant in toolkit.grants" :key="grant.grantId" class="inviteRow">
                  <div class="tokenMeta">
                    <strong>{{ grant.name }}</strong>
                    <div class="scopeLine">
                      <span v-for="sub in grant.subsets" :key="sub" class="scopePill">{{ subsetLabel(sub) }}</span>
                      <span class="scopePill">{{ grant.workspaces ? `${grant.workspaces.length} 个空间` : "全部空间" }}</span>
                    </div>
                    <span class="subMeta">
                      {{ grant.lastUsedAt ? `最近调用：${formatTime(grant.lastUsedAt)}` : "尚未使用" }}
                      <template v-if="grant.localRoot"> · 本机目录 <code>{{ grant.localRoot }}</code></template>
                    </span>
                  </div>
                  <actionButton variant="danger" size="small" @click="handleRevokeGrant(grant)">
                    <icon-trash :size="14" aria-hidden="true" />
                    <span>吊销</span>
                  </actionButton>
                </li>
              </ul>

              <details class="humanOnlyList">
                <summary>只给真人的操作（{{ toolkit.catalog.humanOnly.length }} 条接口，任何 Agent 都没有对应工具）</summary>
                <ul>
                  <li v-for="item in toolkit.catalog.humanOnly" :key="item.path">
                    <code>{{ item.path }}</code>
                    <span class="subMeta">{{ item.reason }}</span>
                  </li>
                </ul>
              </details>
            </section>

            <div class="infoBox">
              <icon-key :size="16" aria-hidden="true" />
              <span>所有外部 MCP 写入均强制进入运维知识库审稿箱（待审核）或写入 TODO，物理上无法越权直发正式知识库或导出调研原始 IP。</span>
            </div>

            <div v-if="workspace.mode !== 'online'" class="infoBox">
              <icon-terminal-2 :size="16" aria-hidden="true" />
              <span>离线本地空间通过 Coda 本机内置 MCP 通道（<code>/mcp</code> 或 <code>--coda-mcp-stdio</code>）直接接入，内置暴露写作规范资源 <code>coda://workspace/ops-kb-skill</code>，无需额外签发远端 Token。</span>
            </div>

            <template v-else>
              <section v-if="canAdmin && !readOnly" class="blockCard">
                <h3>签发远端受限 Agent Token</h3>
                <form class="tokenForm" @submit.prevent="generateAgentToken">
                  <input
                    v-model="tokenForm.name"
                    type="text"
                    class="textInput"
                    placeholder="Token 用途备注（如：prod-ci-runbook-bot）"
                    required />
                  <div class="scopeGrid" role="group" aria-label="Token 权限范围">
                    <button
                      v-for="scope in allAgentScopes"
                      :key="scope"
                      type="button"
                      role="checkbox"
                      class="scopeCheck"
                      :aria-checked="tokenForm.scopes.includes(scope)"
                      @click="toggleAgentScope(scope)">
                      <icon-check v-if="tokenForm.scopes.includes(scope)" :size="13" aria-hidden="true" />
                      <code>{{ scope }}</code>
                    </button>
                  </div>
                  <div class="formEnd">
                    <actionButton
                      nativeType="submit"
                      variant="ink"
                      size="medium"
                      :loading="tokenBusy"
                      :disabled="!tokenForm.name.trim() || !tokenForm.scopes.length">
                      <icon-plus :size="14" aria-hidden="true" />
                      <span>创建 Agent Token</span>
                    </actionButton>
                  </div>
                </form>

                <div v-if="newPlainToken" class="secretHighlight">
                  <div class="secretRow">
                    <strong>新 Agent Token（仅此时展示完整密钥，请妥善保存）：</strong>
                    <code>{{ newPlainToken }}</code>
                  </div>
                  <div class="copyRow">
                    <actionButton variant="secondary" size="small" @click="copyText(newPlainToken, '已复制 Token')">
                      <icon-copy :size="14" aria-hidden="true" />
                      <span>复制 Token</span>
                    </actionButton>
                    <actionButton variant="ink" size="small" @click="copyText(mcpSnippet, '已复制 Claude Code / Cursor MCP JSON')">
                      <icon-copy :size="14" aria-hidden="true" />
                      <span>复制 mcpServers JSON</span>
                    </actionButton>
                  </div>
                  <pre class="snippetPre"><code>{{ mcpSnippet }}</code></pre>
                </div>
              </section>

              <section class="blockCard">
                <h3>已签发 Agent Tokens（{{ agentTokens.length }}）</h3>
                <p v-if="!agentTokens.length" class="subMeta">暂无远端 Agent Token</p>
                <ul v-else class="inviteList">
                  <li v-for="tk in agentTokens" :key="tk.id" class="inviteRow">
                    <div class="tokenMeta">
                      <strong>{{ tk.name }}</strong>
                      <div class="scopeLine">
                        <span v-for="sc in tk.scopes" :key="sc" class="scopePill">{{ sc }}</span>
                      </div>
                      <span class="subMeta">
                        {{ tk.lastUsedAt ? `最近调用：${formatTime(tk.lastUsedAt)}` : "尚未使用" }}
                        <span v-if="tk.revokedAt" class="revokedTag">已吊销</span>
                      </span>
                    </div>
                    <actionButton
                      v-if="canAdmin && !tk.revokedAt && !readOnly"
                      variant="danger"
                      size="small"
                      @click="handleRevokeToken(tk)">
                      <icon-trash :size="14" aria-hidden="true" />
                      <span>吊销</span>
                    </actionButton>
                  </li>
                </ul>
              </section>
            </template>
          </div>

          <!-- 3. 域名切换与存储状态 -->
          <div v-else-if="activePane === 'domain'" class="paneStack">
            <section class="blockCard">
              <h3>空间连接与存储状态</h3>
              <div class="kvList">
                <div class="kvRow">
                  <span>部署模式</span>
                  <strong>{{ workspace.mode === "online" ? "在线 Cloudflare Worker" : "离线本地目录" }}</strong>
                </div>
                <div class="kvRow">
                  <span>{{ workspace.mode === "online" ? "当前 Worker 域名" : "本地目录路径" }}</span>
                  <code class="monoPath">{{ workspace.mode === "online" ? workspace.workerOrigin : workspace.localDirectory }}</code>
                </div>
                <div class="kvRow">
                  <span>媒体与附件存储</span>
                  <strong>{{ workspace.mode === "local" ? "本地 assets/ 目录" : (workspace.r2Enabled ? "Cloudflare R2 已启用" : "纯文本降级模式（未绑定 R2）") }}</strong>
                </div>
                <div class="kvRow">
                  <span>只读离线缓存</span>
                  <strong>{{ workspace.offlineCacheReady ? "已就绪" : "尚未同步" }}</strong>
                </div>
              </div>
            </section>

            <section v-if="workspace.mode === 'online' && canAdmin" class="blockCard">
              <h3>切换自定义域名 (Custom Domain)</h3>
              <p class="subMeta">国内团队可在 Cloudflare 控制台为 Worker 绑定自有域名后在此无损切换，自动验证 /api/health 并保留钥匙串成员凭据。</p>
              <form class="inlineForm" @submit.prevent="switchOrigin">
                <input
                  v-model="newOriginInput"
                  type="url"
                  class="textInput"
                  placeholder="https://workspace.your-domain.com"
                  required />
                <actionButton
                  nativeType="submit"
                  variant="ink"
                  size="medium"
                  :loading="switchingOrigin"
                  :disabled="!newOriginInput.trim()">
                  切换访问域名
                </actionButton>
              </form>
            </section>

            <section class="blockCard">
              <h3>危险操作</h3>
              <actionButton variant="danger" size="medium" @click="confirmRemoveSpace">
                <icon-trash :size="15" aria-hidden="true" />
                <span>从本机列表移除此协作空间记录</span>
              </actionButton>
            </section>
          </div>

          <!-- 4. 便携归档包、Notion 导入与只读离线缓存 -->
          <div v-else class="paneStack">
            <section v-if="notionImportEnabled" class="blockCard">
              <h3>从 Notion 一键导入（API 直连 / ZIP 归档）</h3>
              <p class="subMeta">支持连接 Notion Integration Token 在线拉取，或直接导入 Notion 导出的 Markdown &amp; CSV (.zip)，自动保留页面树、转存图片附件并将任务数据库映射为 TODO 便签。</p>
              <actionButton
                variant="ink"
                size="medium"
                :disabled="readOnly || workspace.role === 'viewer'"
                @click="openNotionWizard">
                <icon-file-import :size="15" aria-hidden="true" />
                <span>打开 Notion 导入向导</span>
              </actionButton>
            </section>

            <section class="blockCard">
              <h3>导出便携归档包 (.codaWorkspace.zip)</h3>
              <p class="subMeta">打包当前空间全部文档 Markdown、TODO 便签、运维知识库、调研问卷与附件资源，支持本地与在线 Worker 无损迁移。</p>
              <actionButton variant="ink" size="medium" :loading="exportingZip" @click="handleExportArchive">
                <icon-download :size="15" aria-hidden="true" />
                <span>导出 .codaWorkspace.zip</span>
              </actionButton>
            </section>

            <section class="blockCard">
              <h3>导入归档包还原至当前空间</h3>
              <p class="subMeta">选择本地 .codaWorkspace.zip 归档包还原或导入空间快照。</p>
              <div class="inlineForm">
                <input ref="archiveInputRef" type="file" accept=".zip,application/zip" hidden @change="onArchiveFileChange" />
                <actionButton
                  variant="secondary"
                  size="medium"
                  :disabled="importingZip || readOnly"
                  @click="archiveInputRef?.click()">
                  <span>{{ archiveFile ? "重新选择文件" : "选择 .zip 归档包" }}</span>
                </actionButton>
                <span v-if="archiveFile" class="archiveFileName" :title="archiveFile.name">{{ archiveFile.name }}</span>
                <actionButton
                  variant="ink"
                  size="medium"
                  :loading="importingZip"
                  :disabled="!archiveFile || readOnly"
                  @click="handleImportArchive">
                  <icon-file-upload :size="15" aria-hidden="true" />
                  <span>导入归档包</span>
                </actionButton>
              </div>
            </section>

            <section v-if="workspace.mode === 'online'" class="blockCard">
              <h3>本地只读离线缓存</h3>
              <p class="subMeta">拉取当前在线空间的 SQLite 只读镜像（含文档、知识库与 TODO），在断网或 Worker 不可达时仍可随时只读查阅。</p>
              <actionButton variant="ink" size="medium" :loading="syncingCache" :disabled="readOnly" @click="handleSyncCache">
                <icon-refresh :size="15" aria-hidden="true" />
                <span>同步本地只读离线缓存</span>
              </actionButton>
            </section>
          </div>
        </div>
      </section>
    </div>
  </collabModal>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch, type Component } from "vue";
import {
  workspaceAgentScopes,
  type WorkspaceAgentScope,
  type WorkspaceToolSubset,
  type WorkspaceToolkitGrant,
  type WorkspaceToolkitGrantIssued,
  type WorkspaceToolkitGrantsResponse,
} from "@coda/contracts/workspace";
import {
  IconArchive,
  IconCheck,
  IconChevronDown,
  IconCopy,
  IconDeviceDesktop,
  IconDownload,
  IconFileImport,
  IconFileUpload,
  IconFolder,
  IconKey,
  IconPlus,
  IconRefresh,
  IconTerminal2,
  IconTrash,
  IconUsers,
  IconWorld,
  IconX,
} from "@tabler/icons-vue";
import { useHost } from "../host";
import collabModal from "./collabModal.vue";
import {
  base64ToBlob,
  createAgentToken,
  createInvite,
  createToolkitGrant,
  exportArchive,
  fileToBase64,
  formatWorkspaceError,
  importArchive,
  listAgentTokens,
  listInvites,
  listMembers,
  listToolkitGrants,
  removeWorkspace,
  revokeAgentToken,
  revokeToolkitGrant,
  selectToolkitDirectory,
  revokeInvite,
  switchWorkspaceOrigin,
  syncOfflineCache,
  updateMember,
  type WorkspaceAgentToken,
  type WorkspaceInvite,
  type WorkspaceMember,
  type WorkspaceRole,
  type WorkspaceSummary,
} from "./api";

type SettingsPane = "members" | "mcp" | "domain" | "archive";

const props = defineProps<{
  modelValue: boolean;
  workspace: WorkspaceSummary;
  readOnly: boolean;
  notionImportEnabled?: boolean;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
  workspaceUpdated: [workspace: WorkspaceSummary];
  removed: [workspaceId: string];
  imported: [];
  openNotionImport: [];
}>();

const { confirmDialog, saveFile, toast, writeClipboardText, components: { actionButton, dropdownItem, dropdownMenu } } = useHost();

const roleOptions: { value: WorkspaceRole; label: string }[] = [
  { value: "owner", label: "所有者 (owner)" },
  { value: "admin", label: "管理员 (admin)" },
  { value: "editor", label: "编辑者 (editor)" },
  { value: "viewer", label: "只读 (viewer)" },
];

function roleText(role: WorkspaceRole): string {
  return roleOptions.find(r => r.value === role)?.label || role;
}

function onMemberRoleCommand(member: WorkspaceMember, cmd: unknown) {
  if (cmd === "owner" || cmd === "admin" || cmd === "editor" || cmd === "viewer") {
    void changeMemberRole(member, cmd);
  }
}

function onInviteRoleCommand(cmd: unknown) {
  if (cmd === "admin" || cmd === "editor" || cmd === "viewer") {
    inviteForm.role = cmd;
  }
}

const activePane = ref<SettingsPane>("members");
const navItems: { id: SettingsPane; label: string; icon: Component }[] = [
  { id: "members", label: "成员与邀请码", icon: IconUsers },
  { id: "mcp", label: "MCP、Agent 授权与 Token", icon: IconKey },
  { id: "domain", label: "域名与存储状态", icon: IconWorld },
  { id: "archive", label: "归档与离线缓存", icon: IconArchive },
];

const currentNavLabel = computed(() => navItems.find(i => i.id === activePane.value)?.label || "空间设置");
const canAdmin = computed(() => ["owner", "admin"].includes(props.workspace.role));

const members = ref<WorkspaceMember[]>([]);
const invites = ref<WorkspaceInvite[]>([]);
const newInviteCode = ref("");
const inviteBusy = ref(false);
const inviteForm = reactive<{ role: WorkspaceRole; maxUses: number; expiresHours: number }>({
  role: "editor",
  maxUses: 5,
  expiresHours: 72,
});

const allAgentScopes = workspaceAgentScopes;

// ---- 本机协作空间工具包授权（coda_wst_）----
const subsetOptions: { id: WorkspaceToolSubset; label: string; hint: string }[] = [
  { id: "read", label: "只读", hint: "概览、检索、文档/知识库/TODO/调研读取（去 IP）、附件读取、成员列表、离线缓存刷新" },
  { id: "docs", label: "文档", hint: "草稿、保存、软锁、核验、分区；删除、历史恢复与公开分享会弹授权卡" },
  { id: "kb", label: "知识库提案", hint: "提交运维提案，强制进入待审稿箱" },
  { id: "todo", label: "TODO", hint: "新建与更新便签；删除会弹授权卡" },
  { id: "survey", label: "调研", hint: "编辑调研草稿、标记样本有效性；开启收集与 CSV 导入会弹授权卡" },
  { id: "files", label: "本机文件上传", hint: "把授权目录内的文件上传为附件，每次弹授权卡" },
];
const toolkit = ref<WorkspaceToolkitGrantsResponse | null>(null);
const grantBusy = ref(false);
const issuedGrant = ref<WorkspaceToolkitGrantIssued | null>(null);
const grantForm = reactive<{ name: string; subsets: WorkspaceToolSubset[]; onlyThis: boolean; directory: string; acceptRisk: boolean }>({
  name: "",
  subsets: ["read", "kb", "todo"],
  onlyThis: true,
  directory: "",
  acceptRisk: false,
});

function subsetLabel(id: string) {
  return subsetOptions.find(item => item.id === id)?.label ?? id;
}

function toggleGrantSubset(id: WorkspaceToolSubset) {
  const index = grantForm.subsets.indexOf(id);
  if (index >= 0) grantForm.subsets.splice(index, 1);
  else grantForm.subsets.push(id);
}

async function loadToolkitGrants() {
  try {
    toolkit.value = await listToolkitGrants();
  } catch {
    // 非本机桌面或 Work 未就绪：不显示授权面板。
    toolkit.value = null;
  }
}

async function pickGrantDirectory() {
  try {
    const directory = await selectToolkitDirectory();
    if (directory) grantForm.directory = directory;
  } catch (err) {
    toast.error(formatWorkspaceError(err, "无法打开文件夹选择器"));
  }
}

async function issueToolkitGrant() {
  if (grantBusy.value) return;
  grantBusy.value = true;
  try {
    issuedGrant.value = await createToolkitGrant({
      name: grantForm.name.trim(),
      subsets: [...grantForm.subsets],
      workspaces: grantForm.onlyThis ? [props.workspace.workspaceId] : null,
      directory: grantForm.directory.trim() || null,
      acceptRisk: grantForm.acceptRisk,
    });
    grantForm.name = "";
    grantForm.acceptRisk = false;
    await loadToolkitGrants();
    toast.success("已签发外部 Agent 授权");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "签发授权失败"));
  } finally {
    grantBusy.value = false;
  }
}

async function handleRevokeGrant(grant: WorkspaceToolkitGrant) {
  const confirmed = await confirmDialog.confirm(
    `吊销「${grant.name}」后，使用该令牌的会话立即结束，在途调用中止。`,
    "吊销外部 Agent 授权",
    { confirmButtonText: "吊销", cancelButtonText: "取消", type: "warning" },
  ).then(() => true, () => false);
  if (!confirmed) return;
  try {
    await revokeToolkitGrant(grant.grantId);
    await loadToolkitGrants();
    toast.success("已吊销授权");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "吊销授权失败"));
  }
}

const toolkitStdioSnippet = computed(() => {
  const connection = issuedGrant.value?.connection ?? toolkit.value?.connection;
  const tokenEnv = connection?.tokenEnv ?? "CODA_WORKSPACE_TOKEN";
  return JSON.stringify(
    {
      mcpServers: {
        codaWorkspace: {
          command: connection?.command ?? "<Coda 可执行文件>",
          args: connection?.args ?? [],
          env: { [tokenEnv]: issuedGrant.value?.token ?? "coda_wst_..." },
        },
      },
    },
    null,
    2,
  );
});

const toolkitHttpSnippet = computed(() => {
  const url = issuedGrant.value?.connection.url;
  if (!url) return "";
  return JSON.stringify(
    { mcpServers: { codaWorkspace: { url, headers: { Authorization: `Bearer ${issuedGrant.value?.token ?? ""}` } } } },
    null,
    2,
  );
});
const agentTokens = ref<WorkspaceAgentToken[]>([]);
const newPlainToken = ref("");
const tokenBusy = ref(false);
const tokenForm = reactive<{ name: string; scopes: WorkspaceAgentScope[] }>({
  name: "",
  scopes: ["kb:read", "kb:propose"],
});

const newOriginInput = ref(props.workspace.workerOrigin || "");
const switchingOrigin = ref(false);
const exportingZip = ref(false);
const importingZip = ref(false);
const syncingCache = ref(false);
const archiveFile = ref<File | null>(null);
const archiveInputRef = ref<HTMLInputElement | null>(null);

function toggleAgentScope(scope: WorkspaceAgentScope) {
  const index = tokenForm.scopes.indexOf(scope);
  if (index >= 0) tokenForm.scopes.splice(index, 1);
  else tokenForm.scopes.push(scope);
}

const mcpSnippet = computed(() => {
  const origin = (props.workspace.workerOrigin || "https://your-workspace.workers.dev").replace(/\/+$/, "");
  return JSON.stringify(
    {
      mcpServers: {
        codaWorkspace: {
          url: `${origin}/mcp`,
          headers: {
            Authorization: `Bearer ${newPlainToken.value || "coda_ws_agent_..."}`,
          },
        },
      },
    },
    null,
    2,
  );
});

async function loadSettingsData() {
  const wid = props.workspace.workspaceId;
  newOriginInput.value = props.workspace.workerOrigin || "";
  try {
    const mRes = await listMembers({ workspaceId: wid });
    members.value = mRes.members;
  } catch {
    members.value = [];
  }
  if (props.workspace.mode === "online") {
    try {
      const iRes = await listInvites({ workspaceId: wid });
      invites.value = iRes.invites;
    } catch {
      invites.value = [];
    }
    try {
      const tRes = await listAgentTokens({ workspaceId: wid });
      agentTokens.value = tRes.tokens;
    } catch {
      agentTokens.value = [];
    }
  }
}

watch(() => props.modelValue, open => {
  if (open) {
    newInviteCode.value = "";
    newPlainToken.value = "";
    issuedGrant.value = null;
    void loadSettingsData();
    void loadToolkitGrants();
  }
});

async function changeMemberRole(member: WorkspaceMember, role: WorkspaceRole) {
  try {
    const res = await updateMember({
      workspaceId: props.workspace.workspaceId,
      memberId: member.id,
      role,
    });
    const idx = members.value.findIndex(m => m.id === member.id);
    if (idx >= 0) members.value.splice(idx, 1, res.member);
    toast.success("已更新成员角色");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "更新角色失败"));
  }
}

async function toggleMemberStatus(member: WorkspaceMember) {
  const nextStatus = member.status === "active" ? "revoked" : "active";
  try {
    const res = await updateMember({
      workspaceId: props.workspace.workspaceId,
      memberId: member.id,
      status: nextStatus,
    });
    const idx = members.value.findIndex(m => m.id === member.id);
    if (idx >= 0) members.value.splice(idx, 1, res.member);
    toast.success(nextStatus === "active" ? "已恢复成员访问" : "已停用成员");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "更新成员状态失败"));
  }
}

async function generateInvite() {
  if (inviteBusy.value) return;
  inviteBusy.value = true;
  try {
    const res = await createInvite({
      workspaceId: props.workspace.workspaceId,
      role: inviteForm.role,
      maxUses: inviteForm.maxUses || 1,
      expiresHours: inviteForm.expiresHours || 72,
    });
    newInviteCode.value = res.inviteCode || res.code || "";
    const listRes = await listInvites({ workspaceId: props.workspace.workspaceId });
    invites.value = listRes.invites;
    toast.success("邀请码已生成");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "生成邀请码失败"));
  } finally {
    inviteBusy.value = false;
  }
}

async function handleRevokeInvite(inv: WorkspaceInvite) {
  try {
    await revokeInvite({ workspaceId: props.workspace.workspaceId, inviteId: inv.id });
    inv.revokedAt = Date.now();
    toast.success("已吊销邀请码");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "吊销邀请码失败"));
  }
}

async function generateAgentToken() {
  if (tokenBusy.value || !tokenForm.name.trim() || !tokenForm.scopes.length) return;
  tokenBusy.value = true;
  try {
    const res = await createAgentToken({
      workspaceId: props.workspace.workspaceId,
      name: tokenForm.name.trim(),
      scopes: [...tokenForm.scopes],
    });
    newPlainToken.value = res.token || res.plainToken || "";
    tokenForm.name = "";
    const listRes = await listAgentTokens({ workspaceId: props.workspace.workspaceId });
    agentTokens.value = listRes.tokens;
    toast.success("Agent Token 已签发");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "签发 Agent Token 失败"));
  } finally {
    tokenBusy.value = false;
  }
}

async function handleRevokeToken(tk: WorkspaceAgentToken) {
  try {
    await revokeAgentToken({ workspaceId: props.workspace.workspaceId, tokenId: tk.id });
    tk.revokedAt = Date.now();
    toast.success("已吊销 Agent Token");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "吊销 Token 失败"));
  }
}

async function switchOrigin() {
  if (switchingOrigin.value || !newOriginInput.value.trim()) return;
  switchingOrigin.value = true;
  try {
    const { workspace } = await switchWorkspaceOrigin({
      workspaceId: props.workspace.workspaceId,
      newWorkerOrigin: newOriginInput.value.trim().replace(/\/+$/, ""),
    });
    emit("workspaceUpdated", workspace);
    toast.success("已切换 Worker 自定义域名");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "切换域名失败，请确认目标 HTTPS 与 /api/health 可用"));
  } finally {
    switchingOrigin.value = false;
  }
}

async function confirmRemoveSpace() {
  const ok = await confirmDialog.confirm(
    `确定将「${props.workspace.name}」从本机列表移除吗？实际空间数据不会被删除。`,
    "移除协作空间记录",
    { confirmButtonText: "确认移除", cancelButtonText: "取消", type: "warning" },
  ).then(() => true, () => false);
  if (!ok) return;
  try {
    await removeWorkspace({ workspaceId: props.workspace.workspaceId });
    emit("update:modelValue", false);
    emit("removed", props.workspace.workspaceId);
  } catch (err) {
    toast.error(formatWorkspaceError(err, "移除空间失败"));
  }
}

async function handleExportArchive() {
  if (exportingZip.value) return;
  exportingZip.value = true;
  try {
    const { zipBase64, fileName } = await exportArchive({ workspaceId: props.workspace.workspaceId });
    const blob = base64ToBlob(zipBase64, "application/zip");
    await saveFile(blob, fileName || `${props.workspace.name}.codaWorkspace.zip`);
    toast.success("便携归档包导出完成");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导出归档包失败"));
  } finally {
    exportingZip.value = false;
  }
}

function onArchiveFileChange(event: Event) {
  archiveFile.value = (event.target as HTMLInputElement).files?.[0] ?? null;
}

async function handleImportArchive() {
  if (!archiveFile.value || importingZip.value) return;
  importingZip.value = true;
  try {
    const zipBase64 = await fileToBase64(archiveFile.value);
    await importArchive({
      workspaceId: props.workspace.workspaceId,
      zipBase64,
    });
    archiveFile.value = null;
    if (archiveInputRef.value) archiveInputRef.value.value = "";
    toast.success("归档包已导入并刷新空间数据");
    emit("imported");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "导入归档包失败"));
  } finally {
    importingZip.value = false;
  }
}

async function handleSyncCache() {
  if (syncingCache.value) return;
  syncingCache.value = true;
  try {
    const { workspace } = await syncOfflineCache({ workspaceId: props.workspace.workspaceId });
    emit("workspaceUpdated", workspace);
    toast.success("只读离线缓存已同步至本地");
  } catch (err) {
    toast.error(formatWorkspaceError(err, "同步离线缓存失败"));
  } finally {
    syncingCache.value = false;
  }
}

async function copyText(text: string, msg: string) {
  await writeClipboardText(text);
  toast.success(msg);
}

function formatTime(ts: number): string {
  return new Date(ts).toLocaleString("zh-CN", { hour12: false });
}

function openNotionWizard() {
  emit("update:modelValue", false);
  emit("openNotionImport");
}
</script>

<style scoped lang="scss">
.settingsSplit {
  display: grid;
  grid-template-columns: 188px minmax(0, 1fr);
  height: min(640px, 85vh);
}

.settingsNav {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace16) var(--uiSpace8);
  border-right: 1px solid var(--uiBorderSubtle);
  background: var(--uiFillSubtle);
}

.navHeaderRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--uiSpace12) var(--uiSpace8);
}

.navHeader {
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitle);
  font-weight: 600;
  line-height: var(--uiLineTitle);
  letter-spacing: -0.012em;
}

.mobileOnly {
  display: none;
}

.navItems {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);

  &:has(.navBtn:hover) .navBtn:focus-visible:not(:hover):not([aria-pressed="true"]) {
    background: transparent;
    color: var(--uiTextSecondary);
  }
}

.navBtn {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  height: 34px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  text-align: left;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not([aria-pressed="true"]) {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
  }

  &[aria-pressed="true"] {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font-weight: 600;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }
}

.settingsContent {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  background: var(--uiBgElevated);
}

.paneHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: var(--uiSpace16) var(--uiSpace24);
}

.paneTitle {
  margin: 0;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontTitle);
  font-weight: 600;
  line-height: var(--uiLineTitle);
  letter-spacing: -0.012em;
}

.closeBtn {
  position: relative;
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
  touch-action: manipulation;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  @media (max-width: 640px), (hover: none) and (pointer: coarse) {
    &::before {
      content: "";
      position: absolute;
      top: 50%;
      left: 50%;
      width: 44px;
      height: 44px;
      transform: translate(-50%, -50%);
    }
  }
}

.paneScroll {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  padding: 0 var(--uiSpace24) var(--uiSpace24);
}

.paneStack {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
}

.infoBox {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  svg {
    flex-shrink: 0;
    margin-top: 1px;
    color: var(--uiInfoIcon);
  }
}

.blockCard {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace12);
  padding: var(--uiSpace16);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  box-shadow: none;

  h3 {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
    line-height: var(--uiLineTitleSm);
  }
}

.memberList,
.inviteList {
  display: flex;
  flex-direction: column;
  width: 100%;
  margin: 0;
  padding: 0;
  list-style: none;
}

.memberRow,
.inviteRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: var(--uiSpace10) 0;

  & + li {
    border-top: 1px solid var(--uiBorderSubtle);
  }

  &:first-child { padding-top: 0; }
  &:last-child { padding-bottom: 0; }
}

.memberInfo {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.memberControls {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
}

.subMeta {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.revokedTag {
  margin-left: var(--uiSpace6);
  padding: 1px var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiDangerTint);
  color: var(--uiDangerText);
}

.inlineForm {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
}

.textInput {
  box-sizing: border-box;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  caret-color: var(--uiBrand);
  font: inherit;
  font-size: var(--uiFontLabel);
  flex: 1 1 160px;

  &.short { flex: 0 1 100px; }

  &:hover:not(:focus) { background: var(--uiFillStrong); }
  &:focus {
    outline: none;
    background: var(--uiBgElevated);
    box-shadow: none;
  }
}

.miniSelectTrigger {
  display: inline-flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace6);
  height: 32px;
  padding: 0 var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontLabel);
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) { background: var(--uiFillStrong); }
  &:focus-visible { outline: none; background: var(--uiFillStrong); }
  &:disabled { opacity: 0.4; cursor: not-allowed; }
}

.archiveFileName {
  min-width: 0;
  max-width: 240px;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tokenForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
  width: 100%;
}

.scopeGrid {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
}

.scopeCheck {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  min-height: 28px;
  padding: var(--uiSpace4) var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &[aria-checked="true"] {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
    font-weight: 500;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &[aria-checked="true"]:focus-visible {
    background: var(--uiFocusPlate);
  }
}

.formEnd {
  display: flex;
  justify-content: flex-end;
}

.directoryRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);

  .textInput {
    flex: 1;
    min-width: 0;
  }
}

.riskCheck {
  align-self: flex-start;
  border-radius: var(--uiRadiusMd);
  text-align: left;
}

.humanOnlyList {
  font-size: var(--uiFontCaption);
  color: var(--uiTextSecondary);

  summary {
    cursor: pointer;

    &:hover {
      color: var(--uiTextPrimary);
    }
  }

  ul {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    margin: var(--uiSpace8) 0 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
  }
}

.secretHighlight {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  width: 100%;
  box-sizing: border-box;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiSuccessTint);
  color: var(--uiSuccessText);
  font-size: var(--uiFontLabel);
}

.secretRow,
.copyRow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
}

.snippetPre {
  margin: 0;
  padding: var(--uiSpace10);
  overflow-x: auto;
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgElevated);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
}

.tokenMeta {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
}

.scopeLine {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace4);
}

.scopePill {
  padding: 1px var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBgElevated);
  color: var(--uiTextSecondary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
}

.kvList {
  display: flex;
  flex-direction: column;
  width: 100%;
}

.kvRow {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace12);
  padding: var(--uiSpace8) 0;
  font-size: var(--uiFontBodySm);

  & + .kvRow {
    border-top: 1px solid var(--uiBorderSubtle);
  }

  &:first-child { padding-top: 0; }
  &:last-child { padding-bottom: 0; }

  span { color: var(--uiTextSecondary); }
  .monoPath { font-family: var(--uiFontMono); font-size: var(--uiFontCaption); overflow-wrap: anywhere; text-align: right; }
}

@media (max-width: 640px) {
  .settingsSplit {
    display: flex;
    flex-direction: column;
    height: min(86dvh, 720px);
  }

  .settingsNav {
    flex-shrink: 0;
    gap: 0;
    padding: 0;
    border-right: 0;
    background: transparent;
  }

  .navHeaderRow {
    padding: var(--uiSpace4) var(--uiSpace16) var(--uiSpace4);
  }

  .mobileOnly {
    display: grid;
  }

  .navItems {
    flex-direction: row;
    flex-wrap: nowrap;
    gap: var(--uiSpace4);
    padding: var(--uiSpace8) var(--uiSpace16);
    overflow-x: auto;
    -webkit-overflow-scrolling: touch;

    .navBtn {
      flex: 0 0 auto;
      height: 40px;
      white-space: nowrap;
    }
  }

  .paneHeader {
    display: none;
  }

  .paneScroll {
    padding: var(--uiSpace8) var(--uiSpace16) var(--uiSpace24);
  }
}
</style>

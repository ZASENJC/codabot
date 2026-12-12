<template>
  <div class="codexInline" @keydown.esc.stop="!working && emit('close')">
    <section :aria-busy="working">
      <header>
        <strong>{{ codexCommands.find(c => c.name === page)?.title }}</strong>
        <code>/{{ page }}</code>
        <actionButton v-if="canRefresh" size="small" variant="ghost" :disabled="working" @click="load()">刷新</actionButton>
        <actionButton size="small" variant="ghost" :disabled="working" @click="emit('close')">收起</actionButton>
      </header>
      <p v-if="needsThread && draft">发送第一条消息建立 Codex 线程后即可使用此功能。</p>
      <template v-else-if="page === 'review'">
        <div class="codexButtons" role="group" aria-label="审查范围">
          <button v-for="target in reviewOptions" :key="target.id" type="button" :aria-pressed="reviewType === target.id"
            @click="reviewType = target.id; reviewValue = ''">{{ target.name }}</button>
        </div>
        <textInput v-if="reviewType !== 'uncommittedChanges'" v-model="reviewValue" :placeholder="reviewHint" :aria-label="reviewHint" />
        <p>在当前对话运行 Codex 原生审查，可能消耗模型额度。</p>
        <actionButton variant="ink" :disabled="working || busy || (reviewType !== 'uncommittedChanges' && !reviewValue.trim())" @click="review">开始审查</actionButton>
      </template>
      <template v-else-if="page === 'compact'">
        <p>让 Codex 将较早的上下文压缩为摘要，保留当前对话。压缩可能消耗模型额度。</p>
        <actionButton variant="ink" :disabled="working || busy" @click="runTurn({ action: 'compact' })">开始压缩</actionButton>
      </template>
      <template v-else-if="page === 'goal'">
        <div v-if="result.goal" class="codexGoal">
          <strong>{{ goalLabels[result.goal.status] }}</strong>
          <span>{{ result.goal.objective }}</span>
          <small>已用 {{ result.goal.tokensUsed }} / {{ result.goal.tokenBudget ?? "不限" }} tokens · {{ result.goal.timeUsedSeconds }} 秒</small>
          <div class="codexButtons">
            <actionButton v-if="result.goal.status === 'active'" size="small" :disabled="working" @click="goalChange('paused')">暂停目标</actionButton>
            <actionButton v-else size="small" :disabled="working || busy" @click="goalChange('active')">继续目标</actionButton>
            <actionButton size="small" :disabled="working" @click="goalChange('complete')">标为完成</actionButton>
            <actionButton size="small" :disabled="working" @click="clearGoal">清除目标</actionButton>
          </div>
        </div>
        <label>目标内容<textarea v-model="objective" rows="4" maxlength="4000" /></label>
        <label>Token 预算<input v-model="budget" type="number" min="1" step="1" placeholder="留空不设置预算" /></label>
        <p>启动后 Codex 可连续执行多个回合并消耗额度。暂停目标会阻止后续自动执行，当前回合可用停止按钮中断。</p>
        <actionButton variant="ink" :disabled="working || busy || !objective.trim() || Boolean(error && !goalLoaded)" @click="startGoal">
          {{ result.goal ? "更新并启动目标" : "启动目标" }}
        </actionButton>
      </template>
      <template v-else-if="page === 'rename'">
        <textInput v-model="title" aria-label="会话名称" @keydown.enter.prevent="rename" />
        <actionButton variant="ink" :disabled="working || busy || !title.trim()" @click="rename">保存名称</actionButton>
      </template>
      <template v-else>
        <template v-if="page === 'archive'">
          <actionButton v-if="!draft" :disabled="working || busy" @click="archive">归档当前对话</actionButton>
          <p>这里的归档会同步到 Codex 本机历史。下方可恢复当前工程的归档对话。</p>
        </template>
        <template v-if="page === 'resume' || page === 'archive'">
          <form class="codexButtons" @submit.prevent="load()">
            <textInput v-model="filter" aria-label="按标题搜索" placeholder="按标题搜索当前工程" />
            <actionButton size="small" :disabled="working" @click="load()">搜索</actionButton>
          </form>
        </template>
        <p v-if="page === 'rollback'">选择要撤回的第一个回合。它和之后的对话将从 Codex 历史移除，磁盘文件保持原样。</p>
        <actionButton v-if="page === 'mcp'" size="small" :disabled="working" @click="reloadMcp">重新加载 MCP</actionButton>
        <div v-for="(item, i) in result.items" :key="item.id ?? i" class="codexRow">
          <div>
            <strong>{{ item.name }}</strong>
            <small>{{ [item.detail, item.model].filter(Boolean).join(' · ') }}</small>
          </div>
          <span v-if="item.installed === false">未安装</span>
          <span v-else-if="item.enabled !== undefined">{{ item.enabled ? "已启用" : "未启用" }}</span>
          <span v-else-if="item.count !== undefined">{{ item.count }} 个工具</span>
          <actionButton v-else-if="item.id" size="small"
            :disabled="working || (page === 'rollback' && busy) || (page !== 'archive' && Boolean(item.active))"
            @click="selectRow(item)">{{ rowLabel }}</actionButton>
        </div>
        <actionButton v-if="result.nextCursor" size="small" :disabled="working" @click="load(result.nextCursor)">载入更多</actionButton>
        <p v-if="!error && !working && result.items?.length === 0">未找到匹配的记录。</p>
      </template>
      <p v-if="error" role="alert">{{ error }}</p>
      <p v-else-if="working" role="status">正在请求 Codex…</p>
    </section>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { CodexAction, CodexActionResult, CodexItem, CodexReviewTarget } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import type { AcpSessionStore } from "./acpSession";
import { codexCommands, goalLabels, type CodexCommandName } from "./codexCommands";

const props = defineProps<{ store: AcpSessionStore; sessionId: string; initial: CodexCommandName; seed: string }>();
const emit = defineEmits<{ close: [] }>();
const { components: { textInput, actionButton }, confirmDialog, toast } = useHost();
const { store, sessionId } = props;
const directory = store.openSessions[sessionId]?.directory ?? "";
const page = props.initial;
const busy = computed(() => Boolean(store.openSessions[sessionId]?.running));
const draft = computed(() => store.isDraft(sessionId));
const working = ref(false);
const error = ref("");
const result = ref<CodexActionResult>({});
const filter = ref(props.initial === "resume" ? props.seed : "");
const objective = ref("");
const budget = ref<number | string>("");
const goalLoaded = ref(false);
const title = ref((props.initial === "rename" && props.seed) || store.openSessions[sessionId]?.title || "");
const reviewOptions = [
  { id: "uncommittedChanges", name: "未提交变更" },
  { id: "baseBranch", name: "对比分支" },
  { id: "commit", name: "指定提交" },
  { id: "custom", name: "自定义" },
] as const;
const reviewValue = ref(props.initial === "review" ? props.seed : "");
const reviewType = ref<CodexReviewTarget["type"]>(reviewValue.value ? "custom" : "uncommittedChanges");
const reviewHint = computed(() => reviewType.value === "commit" ? "提交 SHA" : reviewType.value === "baseBranch" ? "基准分支" : "审查要求");
const rowLabel = computed(() => ({ archive: "恢复", rollback: "从此回退", ps: "终止" } as Record<string, string>)[page] ?? "打开");
const needsThread = computed(() => ["goal", "rename", "rollback", "agents", "ps", "compact"].includes(page));
const canRefresh = computed(() => !["review", "compact", "rename"].includes(page) && !(draft.value && needsThread.value));
let alive = true;
let query = "";
const ask = (message: string, label: string) => confirmDialog.confirm(message, label, {
  type: "warning", confirmButtonText: label, cancelButtonText: "取消",
}).then(Boolean).catch(() => false);

async function perform(body: CodexAction, then: (response: CodexActionResult) => void | Promise<void>) {
  if (working.value || !alive) return;
  working.value = true;
  error.value = "";
  try {
    const response = await store.codexAction(sessionId, body);
    if (alive) await then(response);
  } catch (err) {
    error.value = err instanceof Error ? err.message : "Codex 操作失败";
  } finally {
    working.value = false;
  }
}

function readAction(cursor?: string): CodexAction | undefined {
  switch (page) {
    case "resume":
    case "archive":
    case "agents":
      if (!cursor) query = page === "agents" ? "" : filter.value.trim();
      return { action: "threads", list: page === "resume" ? "history" : page === "archive" ? "archived" : "agents", query: query || undefined, cursor };
    case "goal": return { action: "goal" };
    case "rollback": return { action: "turns" };
    case "ps": return { action: "processes", cursor };
    case "mcp": return { action: "mcp", cursor };
    case "plugins":
    case "hooks": return { action: page };
  }
}

async function load(cursor?: string) {
  if (!canRefresh.value) return;
  const action = readAction(cursor);
  if (!action) return;
  await perform(action, data => {
    result.value = cursor ? { ...data, items: [...(result.value.items ?? []), ...(data.items ?? [])] } : data;
    if (page === "goal") {
      goalLoaded.value = true;
      objective.value = data.goal?.objective ?? "";
      budget.value = data.goal?.tokenBudget ?? "";
    }
  });
}

function refreshList() {
  void store.loadDirectorySessions(directory, { force: true });
}

function runTurn(body: CodexAction) {
  return perform(body, () => { emit("close"); refreshList(); });
}

function review() {
  const value = reviewValue.value.trim();
  let target: CodexReviewTarget;
  switch (reviewType.value) {
    case "baseBranch": target = { type: "baseBranch", branch: value }; break;
    case "commit": target = { type: "commit", sha: value }; break;
    case "custom": target = { type: "custom", instructions: value }; break;
    default: target = { type: "uncommittedChanges" };
  }
  void runTurn({ action: "review", target });
}

function rename() {
  if (!title.value.trim() || busy.value) return;
  void perform({ action: "rename", name: title.value.trim() }, () => { refreshList(); emit("close"); });
}

async function archive() {
  if (!await ask("会话将移到 Codex 的归档列表，之后可以恢复。", "归档对话")) return;
  await perform({ action: "archive" }, async () => {
    const active = store.activeSessionId.value === sessionId;
    store.forgetSession(sessionId);
    emit("close");
    refreshList();
    if (active) await store.createSession(directory);
  });
}

async function selectRow(item: CodexItem) {
  if (!item.id) return;
  const id = item.id;
  if (page === "resume" || page === "agents") {
    emit("close");
    await store.openSession(directory, item.sessionId ?? id, { force: true });
    return;
  }
  if (page === "rollback") {
    if (!result.value.latest || !await ask(`将移除${item.name}及之后的对话记录，无法撤销。已修改的文件不会还原。`, "确认回退")) return;
    await perform({ action: "revert", before: id, latest: result.value.latest }, async () => {
      await store.openSession(directory, sessionId, { force: true });
      refreshList();
      emit("close");
    });
  } else if (page === "archive") {
    await perform({ action: "restore", threadId: id }, () => {
      result.value.items = result.value.items?.filter(row => row.id !== id);
      refreshList();
      toast.success("已恢复到当前工程");
    });
  } else if (page === "ps" && await ask(item.name, "终止进程")) {
    await perform({ action: "terminate", process: id }, () => { result.value.items = result.value.items?.filter(row => row.id !== id); });
  }
}

async function reloadMcp() {
  await perform({ action: "reloadMcp" }, () => { toast.success("已请求重新加载 MCP"); });
  if (!error.value) await load();
}

async function goalChange(status: "paused" | "active" | "complete") {
  if (status === "active" && !await ask("Codex 将继续执行目标，可能连续消耗模型额度。", "继续目标")) return;
  await perform({ action: "changeGoal", status }, data => { result.value = data; });
}

async function startGoal() {
  const n = budget.value === "" ? undefined : Number(budget.value);
  if (n !== undefined && (!Number.isSafeInteger(n) || n <= 0)) { error.value = "预算须为正整数"; return; }
  if (!await ask(`Codex 将持续执行目标，${n ? "预算为 " + n + " tokens" : "未设置 Token 预算"}，可能消耗模型额度。`, "启动目标")) return;
  await perform({ action: "setGoal", objective: objective.value.trim(), budget: n }, data => { result.value = data; });
}

async function clearGoal() {
  if (await ask("清除后无法恢复此目标。", "清除目标")) {
    await perform({ action: "clearGoal" }, () => { result.value = {}; objective.value = ""; budget.value = ""; });
  }
}

watch(() => store.codexGoals[sessionId], current => {
  if (page === "goal" && goalLoaded.value) result.value.goal = current;
});

onMounted(async () => {
  await load();
  if (props.initial === "goal" && props.seed) objective.value = props.seed;
});
onBeforeUnmount(() => { alive = false; });
</script>

<style scoped lang="scss">
.codexInline {
  align-self: center;
  width: min(100%, 840px);
  max-height: min(45vh, 360px);
  min-height: 0;
  overflow: auto;
  box-sizing: border-box;
  border-radius: var(--uiRadiusMd);
  padding: var(--uiSpace12);
  margin-bottom: var(--uiSpace8);
  background: var(--uiBgNode);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  .codexButtons > button[aria-pressed] {
    border: 0;
    border-radius: var(--uiRadiusSm);
    padding: 4px 12px;
    font: inherit;
    font-size: var(--uiFontControl);
    color: var(--uiTextSecondary);
    background: transparent;
    cursor: pointer;
    &:hover, &:focus-visible { background: var(--uiFillDefault); }
    &[aria-pressed="true"] { background: var(--uiBrandTint); color: var(--uiBrandText); }
  }
  section {
    padding: 4px;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: var(--uiSpace12);
    > * { flex-shrink: 0; }
    > button { align-self: flex-start; }
    header, .codexButtons, .codexRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      flex-wrap: wrap;
    }
    header { min-height: 32px; code { color: var(--uiTextTertiary); } }
    header code { margin-right: auto; }
    p, small { margin: 0; color: var(--uiTextSecondary); line-height: 1.6; }
    p[role="alert"] { color: var(--uiDangerText); overflow-wrap: anywhere; }
    label, .codexGoal { display: grid; gap: var(--uiSpace8); }
    .codexGoal, .codexRow, textarea, input {
      background: var(--uiFillSubtle);
      border-radius: var(--uiRadiusSm);
      padding: var(--uiSpace12);
      overflow-wrap: anywhere;
    }
    textarea, input {
      font: inherit;
      border: 0;
      color: inherit;
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    }
    .codexRow {
      > div { flex: 1; min-width: 0; display: grid; gap: 4px; }
      > span { font-size: var(--uiFontCaption); color: var(--uiTextSecondary); }
    }
  }
}
</style>

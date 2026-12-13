<template>
  <div class="memoryExplorer">
    <div class="explorerToolbar">
      <segmentedRadio v-model="activeView" :options="viewOptions" aria-label="记忆分层视图" />
      <div class="toolbarRight">
        <textInput
          v-model="searchQuery"
          class="searchBox"
          placeholder="搜索记忆内容…"
          clearable
          aria-label="搜索记忆内容"
          @keydown.enter="loadEntries" />
        <actionButton
          variant="secondary"
          size="medium"
          compactTouch
          :loading="loading"
          aria-label="刷新记忆列表"
          @click="loadEntries">
          <icon-refresh v-if="!loading" :size="16" aria-hidden="true" />
          <span>刷新</span>
        </actionButton>
        <actionButton
          variant="danger"
          size="medium"
          compactTouch
          :loading="clearingAll"
          aria-label="清空全部本地记忆"
          @click="clearAllMemories">
          <icon-trash v-if="!clearingAll" :size="16" aria-hidden="true" />
          <span>清空全部</span>
        </actionButton>
      </div>
    </div>

    <inlineAlert v-if="loadError" :title="loadError" type="error" showIcon />

    <div v-if="activeView === 'sessions'" class="entryList">
      <template v-if="sessionItems.length">
        <div v-for="sess in sessionItems" :key="sess.botFile" class="entryCard">
          <div class="cardTop">
            <div class="cardBadges">
              <statusTag tone="primary" size="small">{{ sess.botName || sess.botFile }}</statusTag>
              <statusTag tone="neutral" size="small">{{ sess.entryCount }} 条高熵记忆</statusTag>
              <statusTag v-if="sess.dirtySince" tone="warning" size="small">待周期合并</statusTag>
            </div>
            <span class="cardTime">
              {{ sess.consolidatedAt ? `整理于 ${formatTime(sess.consolidatedAt)}` : "尚未执行周期整理" }}
            </span>
          </div>
          <p class="cardBody">{{ sess.l0Abstract || "（暂无 L0 摘要，可在配置页点击立即整理生成）" }}</p>
        </div>
      </template>
      <div v-else-if="!loading" class="emptyBox" role="status">
        <icon-brain :size="36" stroke="1.25" class="emptyIcon" aria-hidden="true" />
        <p class="emptyText">还没有会话记忆档案摘要</p>
      </div>
    </div>

    <div v-else-if="activeView === 'ephemeral'" class="entryList">
      <template v-if="ephemeralItems.length">
        <div v-for="item in ephemeralItems" :key="item.id" class="entryCard">
          <div class="cardTop">
            <div class="cardBadges">
              <statusTag tone="warning" size="small">B 级 · 临时</statusTag>
              <statusTag tone="neutral" size="small">{{ scopeLabel(item.scope, item.writer) }}</statusTag>
              <span class="retentionMeta">留存度 {{ retentionPercent(item.retention) }}% · 命中 {{ item.hitCount }} 次</span>
            </div>
            <div class="cardActions">
              <actionButton
                variant="secondary"
                size="small"
                compactTouch
                :loading="actingId === item.id"
                aria-label="提拔为最高熵核心记忆"
                @click="promoteEntry(item.id, 'S')">
                <icon-star :size="14" aria-hidden="true" />
                <span>锁定保留</span>
              </actionButton>
              <actionButton
                variant="ghost"
                size="small"
                compactTouch
                :disabled="actingId === item.id"
                aria-label="删除此条临时记忆"
                @click="removeEntry(item.id)">
                <icon-trash :size="14" aria-hidden="true" />
              </actionButton>
            </div>
          </div>
          <p class="cardBody">{{ item.content }}</p>
        </div>
      </template>
      <div v-else-if="!loading" class="emptyBox" role="status">
        <icon-brain :size="36" stroke="1.25" class="emptyIcon" aria-hidden="true" />
        <p class="emptyText">临时记忆池为空</p>
      </div>
    </div>

    <div v-else class="entryList">
      <template v-if="highItems.length">
        <div v-for="item in highItems" :key="item.id" class="entryCard">
          <div class="cardTop">
            <div class="cardBadges">
              <statusTag :tone="item.tier === 'S' ? 'success' : 'info'" size="small">
                {{ item.tier === "S" ? "S 级 · 锁定" : "A 级 · 长期" }}
              </statusTag>
              <statusTag tone="neutral" size="small">{{ kindLabel(item.kind) }}</statusTag>
              <statusTag tone="neutral" size="small">{{ scopeLabel(item.scope, item.writer) }}</statusTag>
              <span v-if="item.hitCount > 0" class="retentionMeta">命中 {{ item.hitCount }} 次</span>
            </div>
            <div class="cardActions">
              <actionButton
                variant="ghost"
                size="small"
                compactTouch
                :loading="actingId === item.id"
                :aria-label="item.tier === 'S' ? '取消星标锁定（转为 A 级）' : '设为 S 级锁定（删会话保留）'"
                @click="promoteEntry(item.id, item.tier === 'S' ? 'A' : 'S')">
                <icon-star-filled v-if="item.tier === 'S'" :size="15" class="starActive" aria-hidden="true" />
                <icon-star v-else :size="15" aria-hidden="true" />
              </actionButton>
              <actionButton
                variant="ghost"
                size="small"
                compactTouch
                :disabled="actingId === item.id"
                aria-label="编辑记忆内容"
                @click="openEdit(item)">
                <icon-edit :size="15" aria-hidden="true" />
              </actionButton>
              <actionButton
                variant="ghost"
                size="small"
                compactTouch
                :disabled="actingId === item.id"
                aria-label="删除此条记忆"
                @click="removeEntry(item.id)">
                <icon-trash :size="15" aria-hidden="true" />
              </actionButton>
            </div>
          </div>
          <p class="cardBody">{{ item.content }}</p>
          <div v-if="item.why" class="cardWhy">依据：{{ item.why }}</div>
        </div>
      </template>
      <div v-else-if="!loading" class="emptyBox" role="status">
        <icon-brain :size="36" stroke="1.25" class="emptyIcon" aria-hidden="true" />
        <p class="emptyText">暂无符合条件的高熵记忆条目</p>
      </div>
    </div>

    <modalDialog v-model="editDialog.visible" class="workDialog" width="520px" alignCenter>
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-edit aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">编辑记忆条目</span>
      </template>
      <div class="editForm">
        <textInput
          v-model="editDialog.content"
          type="textarea"
          :autosize="{ minRows: 4, maxRows: 8 }"
          :maxlength="500"
          resize="none"
          aria-label="记忆内容" />
        <textInput
          v-model="editDialog.why"
          placeholder="可选：依据说明（如用户明确要求的原因）"
          :maxlength="200"
          aria-label="依据说明" />
      </div>
      <template #footer>
        <actionButton variant="secondary" size="medium" compactTouch :disabled="editDialog.saving" @click="editDialog.visible = false">
          取消
        </actionButton>
        <actionButton
          variant="ink"
          size="medium"
          compactTouch
          :loading="editDialog.saving"
          :disabled="!editDialog.content.trim()"
          @click="submitEdit">
          保存
        </actionButton>
      </template>
    </modalDialog>
  </div>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import axios from "axios";
import { onActivated, reactive, ref, watch } from "vue";
import { IconBrain, IconEdit, IconRefresh, IconStar, IconStarFilled, IconTrash } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import segmentedRadio, { type SegmentedRadioOption } from "@/components/ui/segmentedRadio.vue";
import statusTag from "@/components/ui/statusTag.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import { clientId } from "@/lib/projectLease";

type ViewMode = "high" | "sessions" | "ephemeral";
type HighMemoryRow = {
  id: string;
  scope: string;
  content: string;
  tier: string;
  kind: string;
  why?: string | null;
  hitCount: number;
  writer: string;
  updatedAt: string;
};
type EphemeralMemoryRow = {
  id: string;
  scope: string;
  content: string;
  kind: string;
  hitCount: number;
  retention: number;
  writer: string;
  updatedAt: string;
};
type SessionDigestRow = {
  botFile: string;
  botName: string;
  l0Abstract: string;
  dirtySince: string | null;
  consolidatedAt: string | null;
  entryCount: number;
};

const props = defineProps<{ visible?: boolean }>();
function requestHeaders() {
  return { "x-coda-workspace": "1", "x-coda-lease": clientId() };
}
const viewOptions: SegmentedRadioOption<ViewMode>[] = [
  { value: "high", label: "高熵长期记忆" },
  { value: "sessions", label: "会话与工作区档案" },
  { value: "ephemeral", label: "临时低熵池" },
];

const activeView = ref<ViewMode>("high");
const searchQuery = ref("");
const loading = ref(false);
const loadError = ref("");
const actingId = ref("");
const clearingAll = ref(false);

const highItems = ref<HighMemoryRow[]>([]);
const ephemeralItems = ref<EphemeralMemoryRow[]>([]);
const sessionItems = ref<SessionDigestRow[]>([]);

const editDialog = reactive({
  visible: false,
  id: "",
  tier: "A",
  content: "",
  why: "",
  saving: false,
});

function extractError(err: unknown) {
  return axios.isAxiosError<{ message?: string }>(err)
    ? err.response?.data?.message || err.message
    : err instanceof Error
      ? err.message
      : "请求失败";
}

function kindLabel(kind: string) {
  const map: Record<string, string> = {
    rule: "规则",
    preference: "偏好",
    fact: "事实",
    procedure: "流程",
    episode: "情境",
  };
  return map[kind] ?? kind;
}

function scopeLabel(scope: string, writer: string) {
  if (scope === "owner") return "全局共享";
  const clean = writer.split("（")[0]?.trim();
  if (scope.startsWith("agent:")) {
    return clean ? `会话「${clean}」` : "单会话";
  }
  if (scope.startsWith("workspace:")) {
    return clean ? `工程「${clean}」` : "工程工作区";
  }
  return scope;
}

function retentionPercent(retention: number) {
  return Math.round(Math.min(1, Math.max(0, retention / 0.4)) * 100);
}

function formatTime(iso: string) {
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return iso;
  return dt.toLocaleString(undefined, { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" });
}

async function loadEntries() {
  if (loading.value) return;
  loading.value = true;
  loadError.value = "";
  try {
    const { data } = await axios.get<{
      code: number;
      data: { view: ViewMode; items: unknown[] };
    }>("/api/settings/memory/entries", {
      params: {
        view: activeView.value,
        ...(searchQuery.value.trim() ? { query: searchQuery.value.trim() } : {}),
        limit: 100,
      },
      headers: requestHeaders(),
    });
    if (activeView.value === "sessions") {
      sessionItems.value = data.data.items as SessionDigestRow[];
    } else if (activeView.value === "ephemeral") {
      ephemeralItems.value = data.data.items as EphemeralMemoryRow[];
    } else {
      highItems.value = data.data.items as HighMemoryRow[];
    }
  } catch (err) {
    loadError.value = extractError(err);
  } finally {
    loading.value = false;
  }
}

async function promoteEntry(id: string, targetTier: "S" | "A") {
  if (actingId.value) return;
  actingId.value = id;
  try {
    await axios.post(
      "/api/settings/memory/promote",
      { action: "promote", id, tier: targetTier },
      { headers: requestHeaders() },
    );
    toast.success(targetTier === "S" ? "已设为 S 级核心锁定记忆" : "已转为普通 A 级长期记忆");
    await loadEntries();
  } catch (err) {
    toast.error(extractError(err));
  } finally {
    actingId.value = "";
  }
}

function openEdit(item: HighMemoryRow) {
  editDialog.id = item.id;
  editDialog.tier = item.tier;
  editDialog.content = item.content;
  editDialog.why = item.why ?? "";
  editDialog.visible = true;
}

async function submitEdit() {
  if (!editDialog.content.trim() || editDialog.saving) return;
  editDialog.saving = true;
  try {
    await axios.post(
      "/api/settings/memory/promote",
      {
        action: "edit",
        id: editDialog.id,
        tier: editDialog.tier,
        content: editDialog.content.trim(),
        ...(editDialog.why.trim() ? { why: editDialog.why.trim() } : {}),
      },
      { headers: requestHeaders() },
    );
    editDialog.visible = false;
    toast.success("记忆条目已更新");
    await loadEntries();
  } catch (err) {
    toast.error(extractError(err));
  } finally {
    editDialog.saving = false;
  }
}

async function removeEntry(id: string) {
  if (actingId.value) return;
  actingId.value = id;
  try {
    await axios.post("/api/settings/memory/promote", { action: "delete", id }, { headers: requestHeaders() });
    await loadEntries();
  } catch (err) {
    toast.error(extractError(err));
  } finally {
    actingId.value = "";
  }
}

async function clearAllMemories() {
  if (clearingAll.value) return;
  clearingAll.value = true;
  try {
    const { data: docRes } = await axios.get<{
      code: number;
      data: { content: string; revision: string; entries?: number };
    }>(clientApi.settingsPersonalizationGet.path, { params: { document: "memory" }, headers: requestHeaders() });
    if (!docRes.data.content.trim() && !(docRes.data.entries ?? 0)) {
      toast.info("当前没有本地记忆需要清空");
      return;
    }
    try {
      await confirmDialog.confirm(
        "确定清空全部全局置顶记忆、高熵记忆档案索引及临时低熵记忆池？此操作无法撤销。",
        "清空全部记忆",
        { type: "warning", confirmButtonText: "清空", cancelButtonText: "取消" },
      );
    } catch {
      return;
    }
    await axios.post(
      "/api/settings/personalization/clearMemories",
      { revision: docRes.data.revision },
      { headers: requestHeaders() },
    );
    toast.success("全部本地记忆已清空");
    await loadEntries();
  } catch (err) {
    toast.error(extractError(err));
  } finally {
    clearingAll.value = false;
  }
}

watch(activeView, () => {
  void loadEntries();
});

watch(
  () => props.visible,
  visible => {
    if (visible !== false) void loadEntries();
  },
  { immediate: true },
);

onActivated(() => {
  if (props.visible !== false) void loadEntries();
});
</script>

<style scoped lang="scss">
.memoryExplorer {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);
  min-width: 0;

  .explorerToolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);

    .toolbarRight {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--uiSpace8);

      .searchBox {
        width: 200px;
      }
    }
  }

  .entryList {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);

    .entryCard {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);
      padding: var(--uiSpace10) var(--uiSpace12);
      border: 1px solid var(--uiBorderSubtle);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .cardTop {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);

        .cardBadges {
          display: flex;
          flex-wrap: wrap;
          align-items: center;
          gap: var(--uiSpace6);

          .retentionMeta {
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            font-variant-numeric: tabular-nums;
          }
        }

        .cardTime {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
        }

        .cardActions {
          display: flex;
          align-items: center;
          gap: var(--uiSpace4);

          .starActive {
            color: var(--uiWarningIcon);
          }
        }
      }

      .cardBody {
        margin: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        word-break: break-word;
      }

      .cardWhy {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }
    }

    .emptyBox {
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace8);
      padding: var(--uiSpace32) var(--uiSpace16);
      text-align: center;

      .emptyIcon {
        color: var(--uiTextTertiary);
      }

      .emptyText {
        margin: 0;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
      }
    }
  }
}

.editForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
}
</style>

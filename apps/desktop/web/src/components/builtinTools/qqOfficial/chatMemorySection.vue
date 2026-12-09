<template>
  <section class="chatMemorySection" aria-labelledby="qqChatMemoryTitle">
    <div class="sectionHead">
      <span id="qqChatMemoryTitle" class="sectionTitle">QQ 会话记忆</span>
      <actionButton iconOnly size="small" variant="secondary" :disabled="loading" aria-label="刷新会话列表" title="刷新会话列表" @click="load">
        <icon-refresh :size="14" aria-hidden="true" />
      </actionButton>
    </div>
    <p class="sectionHint">每个群聊、私聊一份独立记忆，放在主 Coda 文件夹的「QQ记忆」里。只有加入记忆白名单的会话才有记忆；群聊记忆群里所有人可见。</p>
    <inlineAlert v-if="loaded && !memoryEnabled" type="warning" showIcon title="「设置 → 记忆」里的长期记忆已关闭，QQ 会话记忆暂不生效。" />
    <inlineAlert v-if="error" type="error" showIcon :title="error" />

    <div class="addRow">
      <selectBox
        class="recentSelect"
        :modelValue="''"
        fitInputWidth
        :disabled="disabled || !recent.length"
        :placeholder="recent.length ? '从最近的会话里加入白名单' : '没有可加入的最近会话'"
        ariaLabel="从最近的会话里加入记忆白名单"
        @update:modelValue="addRecent($event)">
        <selectOption
          v-for="item in recent"
          :key="`${item.chatType}:${item.targetId}`"
          :label="`${typeLabel(item.chatType)} · ${item.name}`"
          :value="`${item.chatType}:${item.targetId}`" />
      </selectBox>
    </div>
    <div class="addRow">
      <segmentedRadio :modelValue="manualType" :options="typeOptions" :disabled="disabled" aria-label="会话类型" @update:modelValue="manualType = $event" />
      <textInput v-model="manualId" class="idInput" dir="ltr" :disabled="disabled" placeholder="群 group_openid 或用户 user_openid" aria-label="会话 ID" @keydown.enter.prevent="addManual" />
      <textInput v-model="manualNote" class="noteInput" :disabled="disabled" :maxlength="40" placeholder="备注名（可选）" aria-label="备注名" @keydown.enter.prevent="addManual" />
      <actionButton size="medium" variant="secondary" compactTouch :disabled="disabled || !validId(manualId)" @click="addManual">加入</actionButton>
    </div>

    <ul v-if="rows.length" class="chatList" aria-label="QQ 会话记忆">
      <li v-for="row in rows" :key="`${row.chatType}:${row.targetId}`" class="chatRow">
        <div class="chatText">
          <span class="chatName">
            <span class="chatType">{{ typeLabel(row.chatType) }}</span>
            <template v-if="editingKey === keyOf(row)">
              <textInput
                v-model="editingNote"
                class="noteEdit"
                :maxlength="40"
                placeholder="备注名"
                aria-label="备注名"
                @keydown.enter.prevent="saveNote(row)"
                @keydown.esc.prevent="editingKey = ''"
                @blur="saveNote(row)" />
            </template>
            <span v-else class="chatLabel">{{ row.name }}</span>
          </span>
          <span class="chatMeta">
            <span dir="ltr" :title="row.targetId">{{ shortId(row.targetId) }}</span>
            · {{ row.whitelisted ? "已启用" : "已移出白名单（记忆保留）" }}
            <template v-if="row.dir"> · {{ row.count ?? 0 }} 条 · {{ row.updatedAt ? formatTime(row.updatedAt) : "还没有内容" }}</template>
          </span>
        </div>
        <actionButton
          v-if="row.dir"
          iconOnly
          size="small"
          variant="secondary"
          :disabled="disabled"
          :aria-label="`查看「${row.name}」的记忆`"
          title="查看与编辑记忆"
          @click="openPanel(row)">
          <icon-brain :size="14" aria-hidden="true" />
        </actionButton>
        <dropdownMenu trigger="click" placement="bottom-end" :disabled="disabled" :menuLabel="row.name" @command="runCommand(row, $event)">
          <actionButton iconOnly size="small" variant="secondary" :disabled="disabled" :aria-label="`「${row.name}」的更多操作`" title="更多">
            <icon-dots :size="14" aria-hidden="true" />
          </actionButton>
          <template #dropdown>
            <dropdownItem v-if="row.whitelisted" command="note" :icon="IconPencil">改备注名</dropdownItem>
            <dropdownItem v-if="row.whitelisted" command="remove" :icon="IconPlayerPause">移出白名单</dropdownItem>
            <dropdownItem v-else command="add" :icon="IconPlayerPlay">重新加入白名单</dropdownItem>
            <dropdownItem v-if="row.dir" command="delete" :icon="IconTrash" danger divided>删除全部记忆</dropdownItem>
          </template>
        </dropdownMenu>
      </li>
    </ul>
    <p v-else-if="loaded" class="emptyHint">白名单里还没有会话。</p>

    <div class="featureList" role="group" aria-label="QQ 会话记忆功能开关">
      <div v-for="item in featureItems" :key="item.key" class="settingRow">
        <div class="settingRowText">
          <span class="settingRowTitle">{{ item.title }}</span>
          <span class="settingRowDesc">{{ item.desc }}</span>
        </div>
        <div class="settingRowControl">
          <toggleSwitch :modelValue="config.features[item.key]" :disabled="disabled" :aria-label="item.title" @update:modelValue="setFeature(item.key, $event === true)" />
        </div>
      </div>
    </div>

    <modalDialog v-model="panelOpen" :title="panelTitle" width="760px" destroyOnClose>
      <memoryPanel v-if="panelTarget" :target="panelTarget" />
    </modalDialog>
  </section>
</template>

<script setup lang="ts">
import axios from "axios";
import { computed, onMounted, ref } from "vue";
import { IconBrain, IconDots, IconPencil, IconPlayerPause, IconPlayerPlay, IconRefresh, IconTrash } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import confirmDialog from "@/components/ui/confirmDialog";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import segmentedRadio, { type SegmentedRadioOption } from "@/components/ui/segmentedRadio.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import memoryPanel, { type MemoryPanelTarget } from "@/components/memory/memoryPanel.vue";
import {
  type ChatMemoryConfig,
  type ChatMemoryFeatures,
  type ChatMemoryRow,
  type ChatMemoryType,
  type RecentChat,
  normalizeChatMemory,
} from "./officialTypes";

const props = defineProps<{
  modelValue: unknown;
  disabled: boolean;
  callAction: (action: string, input?: Record<string, unknown>) => Promise<unknown>;
}>();
const emit = defineEmits<{ "update:modelValue": [value: ChatMemoryConfig] }>();

const typeOptions: readonly SegmentedRadioOption<ChatMemoryType>[] = [
  { value: "group", label: "群聊" },
  { value: "c2c", label: "私聊" },
];

const featureItems: { key: keyof ChatMemoryFeatures; title: string; desc: string }[] = [
  { key: "tool", title: "记忆工具", desc: "主人在 QQ 里可以让 Coda 记住、修改、检索本会话记忆" },
  { key: "extraction", title: "自动提取", desc: "群聊从群里公开的发言提炼，私聊在会话压缩时提炼" },
  { key: "rules", title: "群约定", desc: "记下群里对 Coda 说话方式的长期要求，只管在本群怎么说话" },
  { key: "ephemeral", title: "临时记忆", desc: "低熵临时记忆与遗忘" },
  { key: "vector", title: "向量检索", desc: "用「设置 → 记忆」里的向量模型，没配时只按关键词" },
  { key: "consolidation", title: "定期整理", desc: "按「设置 → 记忆」的周期合并整理" },
  { key: "skills", title: "技能沉淀", desc: "成熟的流程类记忆整理成本会话技能" },
  { key: "pinned", title: "置顶记忆", desc: "每个会话的常驻置顶内容带进回合" },
  { key: "crossQuery", title: "跨会话查询", desc: "主人在 App 或 QQ 私聊里问到某个会话时读取它的记忆" },
];

const config = computed(() => normalizeChatMemory(props.modelValue));
const listed = ref<ChatMemoryRow[]>([]);
const recentRaw = ref<RecentChat[]>([]);
const memoryEnabled = ref(true);
const loaded = ref(false);
const loading = ref(false);
const error = ref("");
const manualType = ref<ChatMemoryType>("group");
const manualId = ref("");
const manualNote = ref("");
const editingKey = ref("");
const editingNote = ref("");
const panelOpen = ref(false);
const panelTarget = ref<MemoryPanelTarget>();
const panelTitle = ref("");

function keyOf(item: { chatType: ChatMemoryType; targetId: string }) {
  return `${item.chatType}:${item.targetId}`;
}
function typeLabel(type: ChatMemoryType) {
  return type === "group" ? "群聊" : "私聊";
}
function shortId(id: string) {
  return id.length > 12 ? `${id.slice(0, 10)}…` : id;
}
function validId(id: string) {
  return /^[A-Za-z0-9_-]{1,128}$/.test(id.trim());
}
function formatTime(value: string | number) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleString();
}
function message(cause: unknown, fallback: string) {
  if (axios.isAxiosError<{ message?: string }>(cause)) return cause.response?.data?.message || fallback;
  return cause instanceof Error && cause.message ? cause.message : fallback;
}

// 列表以设置里的白名单为准（未保存的改动也立刻显示），再并上已有记忆的会话。
const rows = computed<ChatMemoryRow[]>(() => {
  const byKey = new Map(listed.value.map(row => [keyOf(row), row]));
  const out: ChatMemoryRow[] = config.value.whitelist.map(entry => {
    const known = byKey.get(keyOf(entry));
    byKey.delete(keyOf(entry));
    return {
      dir: known?.dir ?? null,
      chatType: entry.chatType,
      targetId: entry.targetId,
      name: entry.note || known?.name || `${typeLabel(entry.chatType)} ${entry.targetId.slice(0, 8)}`,
      whitelisted: true,
      count: known?.count ?? 0,
      updatedAt: known?.updatedAt ?? null,
    };
  });
  for (const row of byKey.values()) {
    if (row.dir) out.push({ ...row, whitelisted: false });
  }
  return out;
});
const recent = computed(() => recentRaw.value.filter(item => !config.value.whitelist.some(entry => keyOf(entry) === keyOf(item))));

function update(next: ChatMemoryConfig) {
  emit("update:modelValue", next);
}
function addEntry(chatType: ChatMemoryType, targetId: string, note: string) {
  const id = targetId.trim();
  if (!validId(id) || config.value.whitelist.length >= 200) return;
  if (config.value.whitelist.some(entry => entry.chatType === chatType && entry.targetId === id)) return;
  update({ ...config.value, whitelist: [...config.value.whitelist, { chatType, targetId: id, note: note.trim().slice(0, 40) }] });
}
function addRecent(value: unknown) {
  const item = recent.value.find(chat => keyOf(chat) === value);
  if (item) addEntry(item.chatType, item.targetId, item.chatType === "c2c" ? item.name : "");
}
function addManual() {
  if (!validId(manualId.value)) return;
  addEntry(manualType.value, manualId.value, manualNote.value);
  manualId.value = "";
  manualNote.value = "";
}
function setFeature(key: keyof ChatMemoryFeatures, value: boolean) {
  update({ ...config.value, features: { ...config.value.features, [key]: value } });
}
function saveNote(row: ChatMemoryRow) {
  if (editingKey.value !== keyOf(row)) return;
  const note = editingNote.value.trim().slice(0, 40);
  editingKey.value = "";
  update({
    ...config.value,
    whitelist: config.value.whitelist.map(entry => keyOf(entry) === keyOf(row) ? { ...entry, note } : entry),
  });
}

async function runCommand(row: ChatMemoryRow, command: unknown) {
  if (command === "note") {
    editingKey.value = keyOf(row);
    editingNote.value = config.value.whitelist.find(entry => keyOf(entry) === keyOf(row))?.note ?? "";
  } else if (command === "remove") {
    update({ ...config.value, whitelist: config.value.whitelist.filter(entry => keyOf(entry) !== keyOf(row)) });
  } else if (command === "add") {
    addEntry(row.chatType, row.targetId, row.name);
  } else if (command === "delete" && row.dir) {
    try {
      await confirmDialog.confirm(`删除「${row.name}」的全部记忆？删除后不能恢复，白名单设置不变。`, "删除 QQ 会话记忆", { confirmButtonText: "删除", type: "warning" });
    } catch {
      return;
    }
    try {
      await props.callAction("chatMemoryDelete", { dir: row.dir });
      await load();
    } catch (cause) {
      error.value = message(cause, "删除 QQ 会话记忆失败");
    }
  }
}

function openPanel(row: ChatMemoryRow) {
  if (!row.dir) return;
  panelTitle.value = `${typeLabel(row.chatType)}「${row.name}」的记忆`;
  panelTarget.value = { kind: "qqChat", directory: row.dir, refreshKey: String(row.updatedAt ?? "") };
  panelOpen.value = true;
}

async function load() {
  loading.value = true;
  try {
    const data = await props.callAction("chatMemoryList") as { memoryEnabled: boolean; chats: ChatMemoryRow[]; recent: RecentChat[] };
    memoryEnabled.value = data.memoryEnabled !== false;
    listed.value = Array.isArray(data.chats) ? data.chats : [];
    recentRaw.value = Array.isArray(data.recent) ? data.recent : [];
    error.value = "";
  } catch (cause) {
    error.value = message(cause, "读取 QQ 会话记忆失败");
  } finally {
    loading.value = false;
    loaded.value = true;
  }
}

onMounted(() => {
  void load();
});
</script>

<style scoped lang="scss">
.chatMemorySection {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  padding-top: var(--uiSpace12);
  border-top: 1px solid var(--uiBorderSubtle);

  .sectionHead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
  }

  .sectionTitle {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;
    line-height: var(--uiLineBodySm);
  }

  .sectionHint,
  .emptyHint {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  .addRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);

    .recentSelect {
      width: 100%;
    }

    .idInput {
      flex: 2 1 200px;
      min-width: 0;
    }

    .noteInput {
      flex: 1 1 120px;
      min-width: 0;
    }
  }

  .chatList {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .chatRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    padding: var(--uiSpace6) 0;

    & + .chatRow {
      border-top: 1px solid var(--uiBorderSubtle);
    }
  }

  .chatText {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: var(--uiSpace2);
    min-width: 0;
  }

  .chatName {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .chatType {
    flex: none;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .chatLabel {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .noteEdit {
    flex: 1 1 auto;
    min-width: 0;
  }

  .chatMeta {
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .featureList {
    display: flex;
    flex-direction: column;
  }
}
</style>

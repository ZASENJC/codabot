<template>
  <modalDialog v-model="state.visible" class="workDialog" width="480px" alignCenter @update:modelValue="onVisibleChange">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge" data-tone="warning"><icon-alert-triangle aria-hidden="true" /></span>
      <span :id="titleId" :class="titleClass">{{ dialogTitle }}</span>
    </template>

    <div class="removeDialogBody">
      <p class="warningLead">{{ warningLead }}</p>

      <div v-if="state.loading" class="previewLoading" role="status">正在检查可保留的核心记忆…</div>

      <div v-else-if="state.memories.length || state.skills.length" class="retainBox">
        <div v-if="state.memories.length" class="retainGroup">
          <div class="groupHeader">
            <checkBox :modelValue="allMemoriesChecked" @change="toggleAllMemories">
              <span class="groupTitle">保留核心高熵记忆并入全局共享（{{ selectedMemoryIds.size }} / {{ state.memories.length }}）</span>
            </checkBox>
          </div>
          <div class="retainList">
            <checkBox
              v-for="mem in state.memories"
              :key="mem.id"
              class="retainItem"
              :modelValue="selectedMemoryIds.has(mem.id)"
              @change="val => setMemoryChecked(mem.id, val)">
              <span class="retainContent">
                <span v-if="state.targets.length > 1 && mem.botName" class="retainBotTag">「{{ mem.botName }}」</span>
                <span>{{ mem.content }}</span>
              </span>
            </checkBox>
          </div>
        </div>

        <div v-if="state.skills.length" class="retainGroup">
          <div class="groupHeader">
            <checkBox :modelValue="allSkillsChecked" @change="toggleAllSkills">
              <span class="groupTitle">保留会话沉淀技能至全局技能库（{{ selectedSkillKeys.size }} / {{ state.skills.length }}）</span>
            </checkBox>
          </div>
          <div class="retainList">
            <checkBox
              v-for="skill in state.skills"
              :key="skill.key"
              class="retainItem"
              :modelValue="selectedSkillKeys.has(skill.key)"
              @change="val => setSkillChecked(skill.key, val)">
              <span class="retainContent">
                <strong>{{ skill.name }}</strong>
                <span v-if="skill.description" class="retainSub"> · {{ skill.description }}</span>
              </span>
            </checkBox>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="cancel">取消</actionButton>
      <actionButton variant="danger" size="medium" compactTouch :disabled="state.loading" @click="confirm">删除</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import { IconAlertTriangle } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import checkBox from "@/components/ui/checkBox.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import { botRequest, type BotSummary } from "./botState";

type RetainableMemory = {
  id: string;
  botFile: string;
  botName: string;
  content: string;
  why?: string | null;
};
type RetainableSkill = {
  key: string;
  botFile: string;
  botName: string;
  slug: string;
  name: string;
  description: string;
};
export type BotRemoveSelection = {
  retainMemoryIdsByBot: Record<string, string[]>;
  retainSkillsByBot: Record<string, string[]>;
};

const state = reactive<{
  visible: boolean;
  loading: boolean;
  targets: BotSummary[];
  memories: RetainableMemory[];
  skills: RetainableSkill[];
}>({
  visible: false,
  loading: false,
  targets: [],
  memories: [],
  skills: [],
});

const selectedMemoryIds = ref<Set<string>>(new Set());
const selectedSkillKeys = ref<Set<string>>(new Set());
let resolver: ((result: BotRemoveSelection | null) => void) | null = null;

const dialogTitle = computed(() => {
  if (state.targets.length > 1) return `删除 ${state.targets.length} 项`;
  const single = state.targets[0];
  return single?.members ? "删除群聊" : "删除 Coda";
});

const warningLead = computed(() => {
  if (state.targets.length > 1) {
    return `删除后这 ${state.targets.length} 项的对话记录、例行任务与临时记忆都会删除，无法恢复。`;
  }
  const single = state.targets[0];
  if (!single) return "";
  return `删除后「${single.name}」的对话记录、例行任务与未勾选的私有记忆都会删除，无法恢复。`;
});

const allMemoriesChecked = computed(
  () => state.memories.length > 0 && selectedMemoryIds.value.size === state.memories.length,
);
const allSkillsChecked = computed(
  () => state.skills.length > 0 && selectedSkillKeys.value.size === state.skills.length,
);

function setMemoryChecked(id: string, checked: boolean) {
  const next = new Set(selectedMemoryIds.value);
  if (checked) next.add(id);
  else next.delete(id);
  selectedMemoryIds.value = next;
}

function toggleAllMemories(checked: boolean) {
  selectedMemoryIds.value = checked ? new Set(state.memories.map(m => m.id)) : new Set();
}

function setSkillChecked(key: string, checked: boolean) {
  const next = new Set(selectedSkillKeys.value);
  if (checked) next.add(key);
  else next.delete(key);
  selectedSkillKeys.value = next;
}

function toggleAllSkills(checked: boolean) {
  selectedSkillKeys.value = checked ? new Set(state.skills.map(s => s.key)) : new Set();
}

function settle(value: BotRemoveSelection | null) {
  const fn = resolver;
  resolver = null;
  state.visible = false;
  if (fn) fn(value);
}

function cancel() {
  settle(null);
}

function onVisibleChange(open: boolean) {
  if (!open && resolver) settle(null);
}

function confirm() {
  const retainMemoryIdsByBot: Record<string, string[]> = {};
  for (const mem of state.memories) {
    if (selectedMemoryIds.value.has(mem.id)) {
      (retainMemoryIdsByBot[mem.botFile] ??= []).push(mem.id);
    }
  }
  const retainSkillsByBot: Record<string, string[]> = {};
  for (const skill of state.skills) {
    if (selectedSkillKeys.value.has(skill.key)) {
      (retainSkillsByBot[skill.botFile] ??= []).push(skill.slug);
    }
  }
  settle({ retainMemoryIdsByBot, retainSkillsByBot });
}

async function open(targets: BotSummary[]): Promise<BotRemoveSelection | null> {
  if (!targets.length) return null;
  if (resolver) settle(null);

  state.targets = targets;
  state.memories = [];
  state.skills = [];
  selectedMemoryIds.value = new Set();
  selectedSkillKeys.value = new Set();
  state.visible = true;

  const singleBotFiles = targets.filter(b => !b.members).map(b => b.file);
  if (singleBotFiles.length) {
    state.loading = true;
    try {
      const preview = await botRequest<{
        memories: RetainableMemory[];
        skills: RetainableSkill[];
      }>("get", "/api/bot/removePreview", { files: singleBotFiles.join(",") });
      state.memories = preview.memories ?? [];
      state.skills = preview.skills ?? [];
      selectedMemoryIds.value = new Set(state.memories.map(m => m.id));
      selectedSkillKeys.value = new Set(state.skills.map(s => s.key));
    } catch {
      // 预览失败不阻断正常删除流程
    } finally {
      state.loading = false;
    }
  }

  return new Promise(resolve => {
    resolver = resolve;
  });
}

defineExpose({ open });
</script>

<style scoped lang="scss">
.removeDialogBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace12);

  .warningLead {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .previewLoading {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
  }

  .retainBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace10);
    padding: var(--uiSpace10) var(--uiSpace12);
    border: 1px solid var(--uiBorderSubtle);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);

    .retainGroup {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);

      & + .retainGroup {
        padding-top: var(--uiSpace8);
        border-top: 1px solid var(--uiBorderSubtle);
      }

      .groupHeader {
        .groupTitle {
          font-weight: 600;
          color: var(--uiTextPrimary);
        }
      }

      .retainList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        max-height: 180px;
        padding-left: var(--uiSpace8);
        overflow-y: auto;

        .retainItem {
          align-items: flex-start;

          .retainContent {
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            line-height: 1.45;
            word-break: break-word;

            .retainBotTag {
              color: var(--uiTextPrimary);
              font-weight: 500;
            }

            .retainSub {
              color: var(--uiTextTertiary);
            }
          }
        }
      }
    }
  }
}
</style>

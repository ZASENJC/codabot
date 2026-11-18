<template>
  <div
    v-if="open && models.length"
    class="dialogScrim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="modelReminderHeading"
    @keydown="handleKeydown"
  >
    <div ref="dialogRef" class="dialogSurface editorDialogSurface" tabindex="-1">
      <header class="dialogHeader">
        <span class="dialogBadge" data-tone="warning" aria-hidden="true">
          <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
            <path d="M12 9v4" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            <path d="M10.363 3.591l-8.106 13.534a1.914 1.914 0 0 0 1.636 2.871h16.214a1.914 1.914 0 0 0 1.636 -2.87l-8.106 -13.536a1.914 1.914 0 0 0 -3.274 0z" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
            <path d="M12 16h.01" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </span>
        <h3 id="modelReminderHeading">{{ models.length }} 个模型待登记或核对</h3>
        <button type="button" class="iconCloseButton" aria-label="关闭，下次打开后台再提醒" @click="emit('close')">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
        </button>
      </header>

      <p class="dialogMessage">
        这些模型来自 Coda 渠道的定价同步或站点（AITREEZ、🍑Code）的分组观察，能力声明还没有显式登记。视频和音乐必须先登记，才能按正确参数调用；其余模型在用通用声明，请逐个核对。
      </p>
      <p class="mutedText specPathText">
        视频与音乐登记规范：<code>{{ manualSpecPath }}</code>；全部类型的判定规则：<code>{{ generalSpecPath }}</code>。「复制给 Agent」会把规范路径和需登记清单一起复制，可直接发给 Agent 执行。
      </p>

      <div class="reminderGroups">
        <section v-for="group in groups" :key="group.gap" class="reminderGroup" :aria-labelledby="`modelReminderGroup-${group.gap}`">
          <h4 :id="`modelReminderGroup-${group.gap}`">{{ group.title }}（{{ group.items.length }}）</h4>
          <p class="mutedText">{{ group.hint }}</p>
          <ul class="reminderList">
            <li v-for="model in group.items" :key="model.key" class="reminderItem">
              <div class="reminderItemHead">
                <span class="reminderModelId">{{ model.modelId }}</span>
                <span class="reminderType">{{ tenantName(model) }}</span>
                <span class="reminderType">{{ mediaTypeLabels[model.mediaType] ?? model.mediaType }}</span>
                <span :class="['reminderState', model.callable ? 'reminderStateLive' : 'reminderStateIdle']">{{ stateLabel(model) }}</span>
              </div>
              <span class="mutedText">{{ model.note }}</span>
              <span class="mutedText">{{ priceText(model) }}</span>
            </li>
          </ul>
        </section>
      </div>

      <p v-if="hiddenCount" class="mutedText">另有 {{ hiddenCount }} 个使用通用声明的模型已确认，这里不再列出。</p>
      <p class="mutedText" aria-live="polite">{{ copyMessage || "选「知道了」后列出的模型不再弹窗；必须登记的模型仍会显示在模型价格页，直到登记完成。" }}</p>

      <!-- 弹层按钮竖排且自下而上排列（designSystem D30），主操作写在最后以显示在最上方。 -->
      <div class="buttonRow">
        <button type="button" class="ghostButton" @click="emit('close')">稍后提醒</button>
        <button type="button" class="ghostButton" @click="copyChecklist">复制登记清单</button>
        <button v-if="requiredCount" type="button" class="ghostButton" @click="copyAgentTask">复制给 Agent</button>
        <button type="button" class="primaryButton" @click="emit('acknowledge')">知道了</button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { tenantLabels } from "@coda/identity/types";
import type { SsoAdminModelRegistrationGap, SsoAdminPendingModel } from "./adminApi";
import { focusFirstAction, trapDialogKeydown } from "./dialogFocus";
import { formatUsageRates, mediaTypeLabels } from "./usageFormat";

const props = defineProps<{
  // 本次要列出的模型：必须登记的全部列出，使用通用声明的只列还没确认过的。
  models: SsoAdminPendingModel[];
  // 已确认、不再列出的使用通用声明模型数量。
  hiddenCount: number;
  open: boolean;
}>();

const emit = defineEmits<{
  close: [];
  acknowledge: [];
}>();

const dialogRef = ref<HTMLElement | null>(null);
const copyMessage = ref("");
// 仓库内相对路径，Agent 在仓库根目录打开即可。
const manualSpecPath = "docs/manualModelRegistration.md";
const generalSpecPath = "docs/modelRegistration.md";

const groupMeta: { gap: SsoAdminModelRegistrationGap; title: string; hint: string }[] = [
  { gap: "videoAdapter", title: "视频：需登记渠道适配器", hint: `按 ${manualSpecPath} 第 4 节在代码里逐个登记，登记前建议先停用。` },
  { gap: "musicCapability", title: "音乐：需登记音乐能力", hint: `按 ${manualSpecPath} 第 5 节在音乐档案或后台「能力规格（JSON）」里登记 music。` },
  { gap: "genericSpecs", title: "使用通用声明：需核对", hint: "在「模型价格」里编辑该模型，在「能力规格（JSON）」填写能力；确认通用声明可用时选「知道了」。" },
];

const groups = computed(() => groupMeta
  .map(meta => ({ ...meta, items: props.models.filter(model => model.gap === meta.gap) }))
  .filter(group => group.items.length > 0));

watch(
  () => props.open && props.models.length > 0,
  async visible => {
    copyMessage.value = "";
    if (!visible) return;
    await nextTick();
    focusFirstAction(dialogRef.value);
  },
);

const requiredCount = computed(() => props.models.filter(model => model.gap !== "genericSpecs").length);

function tenantName(model: SsoAdminPendingModel): string {
  return model.tenant === "coda" ? "Coda 渠道" : tenantLabels[model.tenant];
}

function stateLabel(model: SsoAdminPendingModel): string {
  if (model.callable) return "当前可调用";
  if (model.tenant !== "coda") return "未向用户列出";
  return model.enabled ? "暂无可用分组" : "已停用";
}

function priceText(model: SsoAdminPendingModel): string {
  if (model.tenant !== "coda") return "价格与账单由站点负责";
  if (model.usageRates?.length) return `上游按用量计价：${formatUsageRates(model.usageRates, "美元")}`;
  if (model.perCallText) return `按次：${model.perCallText} 积分/次`;
  if (model.inputPer1mText && model.outputPer1mText) return `输入 ${model.inputPer1mText} · 输出 ${model.outputPer1mText} 积分/1M Token`;
  return "上游价格待同步";
}

async function copyChecklist() {
  const sections = groups.value.map(group => [
    `${group.title}（${group.items.length}）：${group.hint}`,
    ...group.items.map(checklistLine),
  ].join("\n"));
  await writeClipboard(
    [`待登记或核对的模型（共 ${props.models.length} 个），视频与音乐按 ${manualSpecPath}，其余按 ${generalSpecPath}：`, ...sections].join("\n\n"),
    "登记清单已复制。",
  );
}

// 只带必须登记的视频与音乐；通用声明的核对需要管理员判断，不交给 Agent。
async function copyAgentTask() {
  const required = props.models.filter(model => model.gap !== "genericSpecs");
  await writeClipboard([
    `请在 Coda 仓库中按 ${manualSpecPath} 登记以下 ${required.length} 个视频与音乐模型。先读 AGENTS.md 与该规范，按规范第 6 节验证、提交并汇报；不要自行发布生产，后台写入只给出 JSON。`,
    "清单（模型 ID｜租户｜类型｜状态｜缺口｜价格）：",
    ...required.map(checklistLine),
  ].join("\n"), "Agent 任务已复制，可直接发给 Agent。");
}

function checklistLine(model: SsoAdminPendingModel): string {
  return `- ${model.modelId}｜${tenantName(model)}｜${mediaTypeLabels[model.mediaType] ?? model.mediaType}｜${stateLabel(model)}｜${model.note}｜${priceText(model)}`;
}

async function writeClipboard(text: string, done: string) {
  try {
    await navigator.clipboard.writeText(text);
    copyMessage.value = done;
  } catch {
    copyMessage.value = "浏览器不允许写入剪贴板，请手动选中上方列表复制。";
  }
}

function handleKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, dialogRef.value, () => emit("close"));
}
</script>

<style lang="scss" scoped>
.specPathText {
  margin: 0;

  code {
    overflow-wrap: anywhere;
  }
}

.reminderGroups {
  max-height: min(50vh, 420px);
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.reminderGroup {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);

  h4 {
    margin: 0;
    font-size: var(--uiFontBody);
    font-weight: 600;
    line-height: var(--uiLineBody);
    color: var(--uiTextPrimary);
  }

  p {
    margin: 0;
  }
}

.reminderList {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.reminderItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);

  .reminderItemHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .reminderModelId {
    flex: 1 1 auto;
    font-family: var(--uiFontMono);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;
  }

  .reminderType {
    flex: 0 0 auto;
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineBodySm);
    color: var(--uiTextSecondary);
  }
}

.reminderState {
  flex: 0 0 auto;
  padding: var(--uiSpace2) var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  font-size: var(--uiFontLabel);
  font-weight: 600;
  line-height: var(--uiLineBodySm);
  white-space: nowrap;
}

.reminderStateLive {
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
}

.reminderStateIdle {
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
}
</style>

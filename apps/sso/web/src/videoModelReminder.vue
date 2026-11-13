<template>
  <div
    v-if="open && models.length"
    class="dialogScrim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="videoReminderHeading"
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
        <h3 id="videoReminderHeading">{{ models.length }} 个视频模型待登记</h3>
        <button type="button" class="iconCloseButton" aria-label="关闭，下次打开后台再提醒" @click="emit('close')">
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M4 4L12 12M12 4L4 12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
        </button>
      </header>

      <p class="dialogMessage">
        定价同步收录了这些视频模型，但视频渠道适配器里还没登记它们的时长、分辨率和请求格式。未登记的模型按通用视频参数提交，可能扣错价格档或被上游拒绝。请按 <code>docs/videoChannelRegistration.md</code> 逐个登记；登记并部署前，可以先在模型列表里停用。
      </p>

      <ul class="reminderList">
        <li v-for="model in models" :key="model.modelId" class="reminderItem">
          <div class="reminderItemHead">
            <span class="reminderModelId">{{ model.modelId }}</span>
            <span :class="['reminderState', model.callable ? 'reminderStateLive' : 'reminderStateIdle']">{{ stateLabel(model) }}</span>
          </div>
          <span class="mutedText">{{ priceText(model) }}</span>
        </li>
      </ul>

      <p class="mutedText" aria-live="polite">{{ copyMessage || "选「知道了」后这些模型不再弹窗，模型价格页仍会显示待登记数量，直到登记完成。" }}</p>

      <!-- 弹层按钮竖排且自下而上排列（designSystem D30），主操作写在最后以显示在最上方。 -->
      <div class="buttonRow">
        <button type="button" class="ghostButton" @click="emit('close')">稍后提醒</button>
        <button type="button" class="ghostButton" @click="copyChecklist">复制登记清单</button>
        <button type="button" class="primaryButton" @click="emit('acknowledge')">知道了</button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import type { SsoAdminPendingVideoModel } from "./adminApi";
import { focusFirstAction, trapDialogKeydown } from "./dialogFocus";
import { formatUsageRates } from "./usageFormat";

const props = defineProps<{
  models: SsoAdminPendingVideoModel[];
  open: boolean;
}>();

const emit = defineEmits<{
  close: [];
  acknowledge: [];
}>();

const dialogRef = ref<HTMLElement | null>(null);
const copyMessage = ref("");

watch(
  () => props.open && props.models.length > 0,
  async visible => {
    copyMessage.value = "";
    if (!visible) return;
    await nextTick();
    focusFirstAction(dialogRef.value);
  },
);

function stateLabel(model: SsoAdminPendingVideoModel): string {
  if (model.callable) return "当前可调用";
  return model.enabled ? "暂无可用分组" : "已停用";
}

function priceText(model: SsoAdminPendingVideoModel): string {
  if (model.usageRates?.length) return `上游按用量计价：${formatUsageRates(model.usageRates, "美元")}`;
  return model.perCallText ? `按次：${model.perCallText} 积分/次` : "上游价格待同步";
}

async function copyChecklist() {
  const lines = props.models.map(model => `- ${model.modelId}｜${stateLabel(model)}｜${priceText(model)}`);
  const text = [`待登记视频模型（共 ${props.models.length} 个），请按 docs/videoChannelRegistration.md 逐个登记：`, ...lines].join("\n");
  try {
    await navigator.clipboard.writeText(text);
    copyMessage.value = "登记清单已复制。";
  } catch {
    copyMessage.value = "浏览器不允许写入剪贴板，请手动选中上方列表复制。";
  }
}

function handleKeydown(event: KeyboardEvent) {
  trapDialogKeydown(event, dialogRef.value, () => emit("close"));
}
</script>

<style lang="scss" scoped>
.reminderList {
  list-style: none;
  margin: 0;
  padding: 0;
  max-height: min(40vh, 320px);
  overflow-y: auto;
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
    justify-content: space-between;
    gap: var(--uiSpace8);
  }

  .reminderModelId {
    font-family: var(--uiFontMono);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;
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

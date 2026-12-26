<template>
  <ul v-if="items.length" class="transferList" aria-label="传输进度">
    <li v-for="item in items" :key="item.opId" class="transferItem" :data-status="item.status">
      <span class="transferLabel" :title="item.note || item.label">{{ item.label }}</span>
      <span class="transferState">{{ stateText(item) }}</span>
      <button v-if="item.status === 'failed' && item.canRetry" type="button" class="transferButton" title="重试" aria-label="重试" @click="emit('retry', item.opId)">
        <icon-refresh :size="12" aria-hidden="true" />
      </button>
      <button
        v-if="item.status === 'queued' || item.status === 'running'"
        type="button"
        class="transferButton"
        title="取消"
        aria-label="取消传输"
        @click="emit('cancel', item.opId)">
        <icon-x :size="12" aria-hidden="true" />
      </button>
      <button v-else-if="item.status !== 'cancelling'" type="button" class="transferButton" title="关闭" aria-label="关闭" @click="emit('dismiss', item.opId)">
        <icon-x :size="12" aria-hidden="true" />
      </button>
      <span v-if="item.status === 'running'" class="transferBar" aria-hidden="true"><span :style="{ width: `${item.percent}%` }" /></span>
    </li>
  </ul>
</template>

<script setup lang="ts">
// 传输进度：文件栏、远程终端与中栏会话共用。
import { IconRefresh, IconX } from "@tabler/icons-vue";
import type { TransferItem } from "./fileTransfers";

defineProps<{ items: readonly TransferItem[] }>();
const emit = defineEmits<{ retry: [opId: string]; cancel: [opId: string]; dismiss: [opId: string] }>();

const stateNames = { queued: "等待中", cancelling: "正在取消…", done: "完成", cancelled: "已取消", failed: "失败" };
const stateText = (item: TransferItem) => item.status === "running" ? `${item.percent}%` : item.note ?? stateNames[item.status];
</script>

<style lang="scss" scoped>
.transferList {
  display: flex;
  flex-shrink: 0;
  flex-direction: column;
  gap: var(--uiSpace2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.transferItem {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace4) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  font-size: var(--uiFontCaption);

  &[data-status="failed"] {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
  }
}

.transferLabel {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.transferState {
  color: var(--uiTextSecondary);
}

.transferBar {
  flex-basis: 100%;
  height: 3px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  overflow: hidden;

  span {
    display: block;
    height: 100%;
    background: var(--uiBrand);
  }
}

.transferButton {
  display: grid;
  place-items: center;
  width: 18px;
  height: 18px;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: inherit;
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }
}
</style>

<template>
  <div class="selectionMenu" role="menu" :style="{ left: `${x}px`, top: `${y}px` }" @pointerdown.stop>
    <template v-if="text.trim()">
      <button type="button" role="menuitem" class="menuItem" @click="sendToHarness">发到 Harness 对话</button>
      <button type="button" role="menuitem" class="menuItem" @click="copy">复制</button>
    </template>
    <button type="button" role="menuitem" class="menuItem" @click="emit('paste')">粘贴</button>
    <button v-if="canSendCtrlV" type="button" role="menuitem" class="menuItem" title="把 Ctrl+V 按键本身发给远端程序，如 vim 的列选" @click="emit('sendCtrlV')">发送 Ctrl+V</button>
  </div>
</template>

<script setup lang="ts">
import { useHost } from "../../host";
import { useSyncStore } from "./syncStore";

// text：右键时选中的文字，没有选中为空，只显示粘贴类操作。canSendCtrlV：Windows / Linux 上 Ctrl+V 用于粘贴，这里保留发送按键本身的入口。
const props = defineProps<{ x: number; y: number; text: string; title: string; hostAlias: string; canSendCtrlV: boolean }>();
const emit = defineEmits<{ close: []; paste: []; sendCtrlV: [] }>();

const { remote, toast } = useHost();
const store = useSyncStore();
const maxChars = 20_000;

// 引用块的围栏比选中文本里最长的反引号串多一个，避免内容提前闭合。
function quote(text: string) {
  const longest = Math.max(2, ...(text.match(/`+/g) ?? []).map(item => item.length));
  const fence = "`".repeat(longest + 1);
  return `${fence}\n${text}\n${fence}`;
}

function sendToHarness() {
  emit("close");
  const clipped = props.text.length > maxChars;
  const body = clipped ? props.text.slice(0, maxChars) : props.text;
  const header = `以下是远程终端「${props.title}」（${props.hostAlias}）中选中的内容${clipped ? "（已截断）" : ""}：`;
  if (!store.hooks.send?.(`${header}\n${quote(body)}`)) toast.warning("Harness 对话正忙、输入框里有未发送的内容或尚未就绪，请稍后再试");
}

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchParams = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : undefined;
const isLinuxWindow = isLinux && searchParams?.get("desktop") === "1" && searchParams.get("remote") !== "1";

function copy() {
  emit("close");
  if (!isLinuxWindow) {
    void navigator.clipboard?.writeText(props.text).catch(() => toast.error("复制失败"));
    return;
  }
  void (remote?.writeClipboard ? remote.writeClipboard(props.text) : navigator.clipboard?.writeText(props.text))
    ?.catch(() => toast.error("复制失败"));
}
</script>

<style lang="scss" scoped>
.selectionMenu {
  position: fixed;
  // 由 terminalView 经 Teleport 挂在 body 下，层级要压过页面各层与对话框。
  z-index: var(--uiZPopover);
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 160px;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: none;
}

.menuItem {
  padding: var(--uiSpace6) var(--uiSpace10);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  text-align: left;
  cursor: pointer;

  &:hover,
  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }
}
</style>

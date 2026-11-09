import { onScopeDispose, watch, type Ref } from "vue";

const tabbableSelector = "button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href]";
const actionSelector = "input:not(:disabled):not([readonly]):not([type=hidden]), select:not(:disabled), textarea:not(:disabled):not([readonly]), button:not(:disabled):not(.iconCloseButton), a[href]";

type DialogRoot = HTMLElement | null | undefined;

export function useAutoClear<T>(state: Ref<T>, emptyValue: T, delayMs = 5000) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  const clear = () => {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
  };
  watch(state, value => {
    clear();
    if (value !== emptyValue && Boolean(value)) {
      timer = setTimeout(() => {
        state.value = emptyValue;
        timer = null;
      }, delayMs);
    }
  }, { immediate: true });
  onScopeDispose(clear);
}

// 打开弹层后把焦点交给第一个可操作的表单项或按钮；关闭按钮只作兜底。
export function focusFirstAction(root: DialogRoot) {
  if (!root) return;
  const target = root.querySelector<HTMLElement>(actionSelector) ?? root.querySelector<HTMLElement>(".iconCloseButton:not(:disabled)") ?? root;
  target.focus();
}

// Esc 关闭，Tab 锁在弹层内；root 需带 tabindex -1，没有可聚焦元素时焦点留在弹层本身。
export function trapDialogKeydown(event: KeyboardEvent, root: DialogRoot, close: () => void) {
  if (event.key === "Escape") {
    event.preventDefault();
    close();
    return;
  }
  if (event.key !== "Tab" || !root) return;
  const items = Array.from(root.querySelectorAll<HTMLElement>(tabbableSelector));
  const first = items[0];
  const last = items[items.length - 1];
  if (!first || !last) {
    event.preventDefault();
    root.focus();
    return;
  }
  const active = document.activeElement;
  if (!root.contains(active)) {
    event.preventDefault();
    (event.shiftKey ? last : first).focus();
  } else if (event.shiftKey && active === first) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && active === last) {
    event.preventDefault();
    first.focus();
  }
}

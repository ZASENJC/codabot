import { ref, watch, type Ref } from "vue";
import { insertTextareaText } from "../rows/composerExpand";

// 前面紧挨英文、数字、下划线、`/` 或另一个 @ 时不算引用（邮箱、装饰器链、网址里的用户名等），中文与其他标点后可以直接输入。
const mentionPattern = /(?:^|[^\w@/])@([^\s@]*)$/;

/** 正文里是否还留着这条引用：后面接着路径字符的是另一个更长的路径（`@a.ts` 与 `@a.tsx`）。 */
export function hasMention(text: string, mention: string): boolean {
  for (let at = text.indexOf(mention); at >= 0; at = text.indexOf(mention, at + 1)) {
    if (!/^(?:[\w/-]|\.\w)/.test(text.slice(at + mention.length))) return true;
  }
  return false;
}

/**
 * 多行输入框里的 @ 文件引用：@ 与后面的文字照常留在输入框里，按光标前的内容得出筛选词；
 * 选中后把「@筛选词」就地换成引用文字，保留原生撤销。浮层见 `fileMentionMenu.vue`。
 */
const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);

export function useFileMention(textareaRef: Ref<HTMLTextAreaElement | undefined>, text: Ref<string>) {
  const query = ref<string>();
  let start = -1;
  // 按 Esc 关掉的那个 @ 的位置：继续写同一段文字不再弹出，光标离开后恢复。
  let dismissed = -1;

  function update(event?: KeyboardEvent) {
    if (event?.isComposing || (isLinux && event?.keyCode === 229)) return;
    const el = textareaRef.value;
    const caret = el && document.activeElement === el && el.selectionStart === el.selectionEnd ? el.selectionStart : -1;
    const typed = caret < 0 ? undefined : mentionPattern.exec(el!.value.slice(0, caret))?.[1];
    start = typed === undefined ? -1 : caret - typed.length - 1;
    if (start !== dismissed) dismissed = -1;
    query.value = dismissed < 0 ? typed : undefined;
  }

  function close() {
    query.value = undefined;
  }

  function dismiss() {
    dismissed = start;
    close();
  }

  function insert(mention: string) {
    const el = textareaRef.value;
    if (!el || start < 0) return;
    const caret = el.selectionStart;
    el.setSelectionRange(start, el.value[caret] === " " ? caret + 1 : caret);
    insertTextareaText(el, `${mention} `);
    close();
  }

  /** 从菜单进入：在光标处补一个 @。 */
  function open() {
    const el = textareaRef.value;
    if (!el) return;
    el.focus({ preventScroll: true });
    insertTextareaText(el, /[\w@/]$/.test(el.value.slice(0, el.selectionStart)) ? " @" : "@");
  }

  watch(text, () => update(), { flush: "post" });

  return { query, update, close, dismiss, insert, open };
}

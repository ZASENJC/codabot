import type { Terminal } from "@xterm/xterm";

// 单个标点或符号（不是字母、数字或空白）。
const symbolKey = /^[^\p{L}\p{N}\s]$/u;
const modifierKey = /^(?:Shift|Control|Alt|Meta|CapsLock)$/;

// 中文输入法的全角标点（？（），。：等）在 xterm 6 里会丢：搜狗、微信等输入法打标点时按键事件不带 keyCode 229，
// xterm 按原始按键直接发出半角的 `?`、`(` 并取消默认行为，输入法要上屏的全角字符随之作废；按键之后才送到的 insertText，
// xterm 又只认没有按键在先的那种，同样丢掉（xterm.js #4486）。这里接管两处：
// 1. 不带 Ctrl / Alt / ⌘ 的标点与符号键不交给 xterm 的按键处理，让浏览器与输入法照常上屏；
// 2. 按键期间输入框收到、xterm 会丢掉的 insertText 由这里送出：它就是输入法实际上屏的字符，没开输入法时即按键本身。
// 组字过程与 keyCode 229 的按键仍由 xterm 自己处理（组字结束或按键之后读输入框的变化），这里不重复发送。
export function installImeText(term: Terminal) {
  const textarea = term.textarea;
  // 与 xterm 内部的「按键在先」标记同步：keydown 置位、keyup 清除。
  let keyDown = false;
  let lastKeyCode = 0;
  // 死键或 AltGr 之后的那一键要留给 xterm：它等着从 keypress 取这个字符，等不到就会吞掉再下一个键（如回车）。
  let deadKey = false;
  let afterDeadKey = false;
  // 空格与大写字母由 xterm 在 keypress 里发出，但不取消默认行为，随后还会有一次同样的 insertText。
  let sent = false;
  const onSent = term.onKey(({ domEvent }) => { if (domEvent.type === "keypress") sent = true; });
  // 组字开始到组字结果送出为止：xterm 在 compositionend 后的下一个任务读输入框，本监听注册在它之后，计时器也排在它之后。
  let composing = false;

  const onCompositionStart = () => { composing = true; };
  const onCompositionEnd = () => { setTimeout(() => { composing = false; }); };
  const onInput = (event: Event) => {
    const { inputType, data, isComposing } = event as InputEvent;
    if (inputType !== "insertText" || !data || isComposing || composing) return;
    // 与 xterm 的丢弃条件互补：没有按键在先（表情面板、听写）或非 composed 事件由 xterm 自己送出；keyCode 229 由 xterm 读输入框变化送出；
    // xterm 已在 keypress 里发出的不再送一遍，只抵消一次：按键没松开时输入法另外上屏的字符照常送出。
    if (!event.composed || !keyDown || lastKeyCode === 229) return;
    if (sent) {
      sent = false;
      return;
    }
    term.input(data, true);
  };
  textarea?.addEventListener("compositionstart", onCompositionStart);
  textarea?.addEventListener("compositionend", onCompositionEnd);
  textarea?.addEventListener("input", onInput);

  return {
    /** 接在 `attachCustomKeyEventHandler` 里、每个按键事件都要经过；返回 false 表示交给浏览器与输入法上屏，xterm 不处理。 */
    onKey(event: KeyboardEvent) {
      if (event.type === "keyup") {
        keyDown = false;
        return true;
      }
      if (event.type === "keydown") {
        keyDown = true;
        sent = false;
        lastKeyCode = event.keyCode;
      }
      if (composing || event.isComposing || event.keyCode === 229) return true;
      if (event.type === "keydown") {
        if (event.key === "Dead" || event.key === "AltGraph") {
          afterDeadKey = deadKey;
          deadKey = true;
        } else if (!modifierKey.test(event.key)) {
          afterDeadKey = deadKey;
          deadKey = false;
        }
      } else if (afterDeadKey) deadKey = false;
      return afterDeadKey || event.ctrlKey || event.altKey || event.metaKey || !symbolKey.test(event.key);
    },
    dispose() {
      onSent.dispose();
      textarea?.removeEventListener("compositionstart", onCompositionStart);
      textarea?.removeEventListener("compositionend", onCompositionEnd);
      textarea?.removeEventListener("input", onInput);
    },
  };
}

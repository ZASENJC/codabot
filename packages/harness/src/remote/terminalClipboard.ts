// 粘贴内容里换行与制表以外的控制字符一律去掉：夹带的 `ESC[201~` 会提前结束粘贴，后面的内容就被远端当成按键执行。
export const cleanPaste = (text: string) => text.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/gu, "");

// 远端程序经 OSC 52 写剪贴板（设计 §4.5）：这里只做纯文本层的解码与屏幕核对，放行与否由 terminalView.vue 按手势判定。

// 超过这个长度的写入不予理会：屏幕上可见的文字远到不了这么多。
const maxPayload = 1 << 20;

// `OSC 52 ; <目标> ; <base64>`，`data` 为 `52;` 之后的部分。读请求（`?`）、清空请求（空内容）、非法 base64 或 UTF-8 一律返回 null。
export function decodeOsc52(data: string) {
  const split = data.indexOf(";");
  if (split < 0) return null;
  const payload = data.slice(split + 1);
  if (!payload || payload === "?" || payload.length > maxPayload) return null;
  try {
    const bytes = Uint8Array.from(atob(payload), char => char.charCodeAt(0));
    const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return text.trim() ? text : null;
  } catch {
    return null;
  }
}

// 写入内容是否就是屏幕上的文字：按空白切段，每段都要依次出现在各行去掉空白后首尾相接的屏幕文字里。
// 程序复制时会去掉行首的 `⎿`、项目符号等装饰，或把自己折断的行拼回去，所以不要求整段连续，只要求顺序一致。
export function isOnScreen(text: string, rows: string[]) {
  const screen = rows.join("").replace(/\s+/gu, "");
  let from = 0;
  for (const part of text.split(/\s+/u)) {
    if (!part) continue;
    const at = screen.indexOf(part, from);
    if (at < 0) return false;
    from = at + part.length;
  }
  return true;
}

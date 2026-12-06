import type { Terminal } from "@xterm/xterm";

// 远端程序接管鼠标（Claude Code 全屏界面、Codex、vim 等），或停在备用屏且没开鼠标时，xterm 6 每个滚轮事件只发一次滚轮上报
// 或一个方向键，不看滚了多远；触控板的位移还要先乘 0.3 再累计。结果是触控板划很长一段才动一下，鼠标滚一格也只动一下，
// 远端 CLI 里滑动明显发慢。这两种情形改由这里处理：按滚过的距离折算行数，每行补发一次。补发的事件仍走 xterm 自己的滚轮路径，
// 由它按当前协议编码滚轮上报、按光标键模式选方向键，再经 onData 照常送出。iTerm2、Ghostty 这类终端也这样放大滚轮。
// 主屏的本地回滚不经过这里，仍由 xterm 原生滚动。

/** 单个事件的像素位移达到这个值，视为鼠标滚轮的一格；触控板的单个事件通常远小于此（xterm 用的是同一个分界）。 */
const notchPixels = 50;
/** 鼠标滚一格按 3 行折算。Chromium 一格 100px，对应系统默认的每格 3 行；Codex 也按每格约 3 个事件来换算。 */
const notchLinePixels = 100 / 3;
/** 拿不到行高时的兜底值（13px 字号的行高）。 */
const fallbackCellHeight = 16;
/** 会上报滚轮的鼠标模式（X10 只报按下，不报滚轮）。 */
const wheelModes = new Set(["vt200", "drag", "any"]);

export interface WheelBoostOptions {
  /**
   * 备用屏且没开鼠标时是否放大方向键。tmux 终端返回 false：那里的备用屏是 tmux 自己的，里面跑的可能是 shell，
   * 方向键会翻命令历史，不能放大。
   */
  boostArrows(): boolean;
}

export function installWheelBoost(term: Terminal, options: WheelBoostOptions) {
  let replaying = false;
  // 不足一行的余量，换向时清零。
  let partial = 0;

  function cellHeight() {
    const screen = term.element?.querySelector<HTMLElement>(".xterm-screen");
    const height = screen && term.rows > 0 ? screen.clientHeight / term.rows : 0;
    return height > 0 ? height : fallbackCellHeight;
  }

  function linesOf(event: WheelEvent) {
    if (event.deltaMode === WheelEvent.DOM_DELTA_LINE) return event.deltaY;
    if (event.deltaMode === WheelEvent.DOM_DELTA_PAGE) return event.deltaY * term.rows;
    return event.deltaY / (Math.abs(event.deltaY) >= notchPixels ? notchLinePixels : cellHeight());
  }

  function replay(target: HTMLElement, from: WheelEvent, lines: number) {
    replaying = true;
    try {
      for (let index = 0; index < Math.abs(lines); index += 1) {
        target.dispatchEvent(new WheelEvent("wheel", {
          deltaY: Math.sign(lines),
          deltaMode: WheelEvent.DOM_DELTA_LINE,
          clientX: from.clientX,
          clientY: from.clientY,
          screenX: from.screenX,
          screenY: from.screenY,
          bubbles: true,
          cancelable: true,
        }));
      }
    } finally {
      replaying = false;
    }
  }

  term.attachCustomWheelEventHandler(event => {
    if (replaying) return true;
    const target = term.element;
    // 带修饰键的滚动（横向、快速滚动、触控板捏合缩放）保持 xterm 原样处理。
    if (!target || event.deltaY === 0 || event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return true;
    const mouse = wheelModes.has(term.modes.mouseTrackingMode);
    const arrows = !mouse && term.buffer.active.type === "alternate" && options.boostArrows();
    if (!mouse && !arrows) return true;
    event.preventDefault();
    if (Math.sign(event.deltaY) !== Math.sign(partial)) partial = 0;
    partial += linesOf(event);
    // 一个事件最多补发一屏，余量随之丢弃，避免一次猛甩把成百上千个事件压给远端。
    const whole = Math.trunc(partial);
    const lines = Math.sign(whole) * Math.min(Math.abs(whole), term.rows);
    partial = lines === whole ? partial - whole : 0;
    if (lines) replay(target, event, lines);
    return false;
  });
}

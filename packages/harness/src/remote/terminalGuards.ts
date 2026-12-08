import type { Terminal } from "@xterm/xterm";

// 后端 `PtyHub` 是唯一的终端应答者：xterm 必须吞掉所有会产生回复的查询，否则远端程序会收到两份应答，侧边栏卸载时也会不一致。
// `clipboardWrite` 收到 OSC 52 的原始内容，由调用方按设计 §4.5 判定是否写入本机剪贴板。
export function installReplyGuards(term: Terminal, clipboardWrite: (data: string) => void) {
  const { parser } = term;
  const swallow = () => true;
  // 设备状态与光标位置报告：`CSI 5 n`、`CSI 6 n`、`CSI ? … n`。
  parser.registerCsiHandler({ final: "n" }, params => params[0] === 5 || params[0] === 6);
  parser.registerCsiHandler({ prefix: "?", final: "n" }, swallow);
  // 设备属性：`CSI c`、`CSI 0 c`、`CSI > c`、`CSI > 0 c`、`CSI = c`。
  parser.registerCsiHandler({ final: "c" }, params => params.length === 0 || params[0] === 0);
  parser.registerCsiHandler({ prefix: ">", final: "c" }, swallow);
  parser.registerCsiHandler({ prefix: "=", final: "c" }, swallow);
  // 其余回读类查询：模式查询（DECRQM）、版本查询、窗口尺寸回报。
  parser.registerCsiHandler({ intermediates: "$", final: "p" }, swallow);
  parser.registerCsiHandler({ prefix: "?", intermediates: "$", final: "p" }, swallow);
  parser.registerCsiHandler({ prefix: ">", final: "q" }, swallow);
  parser.registerCsiHandler({ final: "t" }, params => [14, 15, 16, 18, 19, 20, 21].includes(params[0] as number));
  // 颜色查询（`OSC 4/10/11/12 ; ?`）；设置颜色的写入照常处理。
  for (const code of [4, 10, 11, 12]) parser.registerOscHandler(code, data => data.endsWith("?"));
  // OSC 52 一律不交给 xterm：读永久禁用；写只转给 `clipboardWrite`，默认丢弃（设计 §4.5）。
  parser.registerOscHandler(52, data => {
    clipboardWrite(data);
    return true;
  });
}

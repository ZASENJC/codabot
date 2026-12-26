// 远程 CLI 常用的斜杠命令：输入 `/` 时提示。没列出的照样可以直接输入，由 CLI 自己识别。与手机 `TuiCommands` 保持一致。
import type { HarnessCcAdapter } from "@coda/contracts/harnessRemote";

export interface CcCommand {
  name: string;
  hint: string;
}

const list = (rows: [string, string][]): CcCommand[] => rows.map(([name, hint]) => ({ name, hint }));

const commands: Record<HarnessCcAdapter, CcCommand[]> = {
  claudeCode: list([
    ["/compact", "压缩上下文"], ["/clear", "清空上下文，开始新会话"], ["/rewind", "回退对话与改动"], ["/resume", "切换到其他会话"],
    ["/context", "查看上下文占用"], ["/tasks", "查看与结束后台任务"], ["/usage", "用量与费用"], ["/mcp", "MCP 服务器"],
    ["/permissions", "工具权限规则"], ["/memory", "编辑记忆文件"], ["/skills", "技能"], ["/hooks", "查看钩子"],
    ["/config", "设置"], ["/status", "版本、账号与连接状态"], ["/init", "生成 CLAUDE.md"], ["/review", "审查改动"], ["/help", "帮助"],
  ]),
  codex: list([
    ["/compact", "压缩上下文"], ["/new", "开始新会话"], ["/resume", "切换到其他会话"], ["/model", "模型与思考强度"], ["/permissions", "权限"],
    ["/review", "审查改动"], ["/diff", "查看改动"], ["/mcp", "MCP 服务器"], ["/status", "会话状态与用量"], ["/init", "生成 AGENTS.md"],
  ]),
  agy: list([["/clear", "清空上下文，开始新会话"], ["/resume", "切换到其他会话"], ["/usage", "用量"], ["/help", "帮助与全部命令"]]),
};

/** 草稿以斜杠开头（中文输入法会打出全角的）。 */
export const isSlashDraft = (text: string) => /^[/／]/.test(text);

/**
 * 整段草稿是命令时的候选，与手机 `CommandSuggest.match` 同一规则。`/` 开头：名字或说明里含有输入的都列出，以它开头的在前；
 * 不带斜杠：命令名的前三个字母起，或说明开头的两个汉字起，最多三条。已写全的不再提示。
 */
export function matchCcCommands(adapter: HarnessCcAdapter, text: string): CcCommand[] {
  if (!text || /\s/.test(text)) return [];
  const all = commands[adapter];
  const typed = text.toLowerCase();
  if (isSlashDraft(typed)) {
    const word = typed.slice(1);
    if (typed.startsWith("/") && all.some(item => item.name === typed)) return [];
    const rank = (item: CcCommand) => (item.name.startsWith(`/${word}`) ? 0 : item.name.includes(word) ? 1 : item.hint.toLowerCase().includes(word) ? 2 : 3);
    return all.filter(item => rank(item) < 3).sort((a, b) => rank(a) - rank(b));
  }
  if (/^[a-z-]{3,}$/.test(typed)) return all.filter(item => item.name.startsWith(`/${typed}`)).slice(0, 3);
  return /^[\u4e00-\u9fff]{2,}$/.test(typed) ? all.filter(item => item.hint.startsWith(typed)).slice(0, 3) : [];
}

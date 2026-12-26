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

/** 只写了 `/` 或命令开头时的候选；已写全的命令不再提示。 */
export function matchCcCommands(adapter: HarnessCcAdapter, text: string): CcCommand[] {
  if (!/^\/[a-z-]*$/i.test(text)) return [];
  const typed = text.toLowerCase();
  return commands[adapter].filter(item => item.name.startsWith(typed) && item.name !== typed);
}

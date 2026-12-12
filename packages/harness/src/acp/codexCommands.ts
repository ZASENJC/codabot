export const codexCommands = [
  { name: "review", title: "代码审查" },
  { name: "goal", title: "会话目标" },
  { name: "compact", title: "压缩上下文" },
  { name: "rollback", title: "回退对话" },
  { name: "rename", title: "重命名" },
  { name: "resume", title: "搜索历史" },
  { name: "archive", title: "归档与恢复" },
  { name: "agents", title: "子代理" },
  { name: "ps", title: "后台终端" },
  { name: "plugins", title: "插件" },
  { name: "mcp", title: "MCP 服务" },
  { name: "hooks", title: "钩子" },
] as const;

export type CodexCommandName = typeof codexCommands[number]["name"];
export const goalLabels = {
  active: "进行中", paused: "已暂停", blocked: "受阻", complete: "已完成",
  usageLimited: "达到用量上限", budgetLimited: "达到目标预算",
};

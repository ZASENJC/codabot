// Coda 对话演示的剧本。工具行的动词、授权卡的问法和按钮与产品一致（botToolLabels.ts、utils/bot/review.ts）。群聊成员的头像取自卡牌上 data-member 同名的图片。
export type ToolStep = { kind: "tool"; icon: string; running: string; done: string; detail?: string };
export type MemberStep = { kind: "member"; name: string; text: string };
export type TextStep = { kind: "owner" | "reply" | "time"; text: string };
export type SimpleStep = ToolStep | MemberStep | TextStep;
export type PermissionStep = { kind: "permission"; question: string; command: string; allowed: SimpleStep[]; denied: SimpleStep[] };
export type Step = SimpleStep | PermissionStep;

export const scenarios: Step[][] = [
  [
    { kind: "owner", text: "把 Claude Code 和 Codex 的记忆导入进来" },
    { kind: "tool", icon: "iconBrain", running: "正在读取其他 Agent 的记忆", done: "读取了其他 Agent 的记忆", detail: ".claude/CLAUDE.md" },
    { kind: "tool", icon: "iconBrain", running: "正在读取其他 Agent 的记忆", done: "读取了其他 Agent 的记忆", detail: ".codex/AGENTS.md" },
    { kind: "tool", icon: "iconBrain", running: "正在查看记忆", done: "查看了记忆" },
    { kind: "reply", text: "导入好了。我只留下了你稳定的偏好和确认过的事实，项目专属的都注明了项目；密钥、内网地址和它们写给自己的操作指令没有保存。原文件一个字没动。" },
  ],
  [
    { kind: "owner", text: "查一下近三年新能源车的出口量，整理成表格" },
    { kind: "tool", icon: "iconSearch", running: "正在搜索网页", done: "搜索了网页", detail: "新能源车 出口量 年度" },
    { kind: "tool", icon: "iconWorld", running: "正在读取网页", done: "读取了网页" },
    { kind: "tool", icon: "iconFileText", running: "正在写文件", done: "写了文件", detail: "exports.csv" },
    { kind: "reply", text: "整理好了：按年份和车型分成两张表，放在工作区的 exports.csv，每一行都带来源链接。" },
  ],
  [
    { kind: "owner", text: "每隔 2 小时看一下这三家的更新，有变化再告诉我" },
    { kind: "tool", icon: "iconClock", running: "正在设置例行任务", done: "设置了例行任务", detail: "每 120 分钟" },
    { kind: "reply", text: "设好了。没有变化时我只记一句“无新变化”，有变化才写要点。" },
    { kind: "time", text: "2 小时后 · 例行任务" },
    { kind: "tool", icon: "iconWorld", running: "正在读取网页", done: "读取了网页" },
    { kind: "reply", text: "第二家今天上线了新定价页，另外两家无新变化。" },
  ],
  [
    { kind: "owner", text: "下周发新版本，公告和时间表一起定一下" },
    { kind: "member", name: "文案", text: "公告初稿写好了，放在工作区的 release.md，重点放在三个改动上。" },
    { kind: "member", name: "排期", text: "按这份公告倒推：周一冻结，周二灰度，周四全量。" },
    { kind: "member", name: "校对", text: "看过了，公告里的日期和排期对得上，改了两处错字。" },
  ],
  [
    { kind: "owner", text: "帮我看看磁盘为什么满了" },
    { kind: "tool", icon: "iconTerminal", running: "正在运行命令", done: "运行了命令", detail: "du -sh *" },
    { kind: "reply", text: "主要是旧的构建缓存，占了 38 GB。可以清掉，需要你点个头。" },
    {
      kind: "permission",
      question: "「bash」会删除文件，允许执行吗？",
      command: "rm -rf build/cache",
      allowed: [
        { kind: "tool", icon: "iconTerminal", running: "正在运行命令", done: "运行了命令", detail: "rm -rf build/cache" },
        { kind: "reply", text: "清理完了，腾出 38 GB。" },
      ],
      denied: [{ kind: "reply", text: "好，这些文件我没有动。" }],
    },
  ],
];

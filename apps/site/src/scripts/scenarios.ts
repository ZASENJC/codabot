// Coda 对话演示的剧本。工具行的动词、授权卡的问法和按钮与产品一致（botToolLabels.ts、utils/bot/review.ts）。群聊成员的头像取自卡牌上 data-member 同名的形象。
import type { Locale } from "./locale";

export type MemberKey = "copy" | "schedule" | "review";
export type ToolStep = { kind: "tool"; icon: string; running: string; done: string; detail?: string };
export type MemberStep = { kind: "member"; member: MemberKey; name: string; text: string };
export type TextStep = { kind: "owner" | "reply" | "time"; text: string };
export type SimpleStep = ToolStep | MemberStep | TextStep;
export type PermissionStep = { kind: "permission"; question: string; command: string; allowed: SimpleStep[]; denied: SimpleStep[] };
export type Step = SimpleStep | PermissionStep;

const zhScenarios: Step[][] = [
  [
    { kind: "owner", text: "查一下近三年新能源车的出口量，整理成表格" },
    { kind: "tool", icon: "iconSearch", running: "正在搜索网页", done: "搜索了网页", detail: "新能源车 出口量 年度" },
    { kind: "tool", icon: "iconWorld", running: "正在读取网页", done: "读取了网页" },
    { kind: "tool", icon: "iconFileText", running: "正在写文件", done: "写了文件", detail: "exports.csv" },
    { kind: "reply", text: "整理好了：按年份和车型分成两张表，放在工作区的 exports.csv，每一行都带来源链接。" },
  ],
  [
    { kind: "owner", text: "以后写东西少用感叹号，段落短一点" },
    { kind: "tool", icon: "iconBrain", running: "正在查看记忆", done: "查看了记忆" },
    { kind: "reply", text: "记住了。以后不管是我还是别的 Coda 帮你写，都会照这个来。" },
    { kind: "owner", text: "帮我写一段周末露营的朋友圈" },
    { kind: "reply", text: "山里的风比城里慢。搭好帐篷，煮一壶咖啡，什么都不急着做。" },
  ],
  [
    { kind: "owner", text: "每隔 2 小时看一下这三家的官网，有变化再告诉我" },
    { kind: "tool", icon: "iconClock", running: "正在设置例行任务", done: "设置了例行任务", detail: "每 120 分钟" },
    { kind: "reply", text: "设好了。没有变化时我只记一句“无新变化”，有变化才告诉你要点。" },
    { kind: "time", text: "2 小时后 · 例行任务" },
    { kind: "tool", icon: "iconWorld", running: "正在读取网页", done: "读取了网页" },
    { kind: "reply", text: "第二家今天上线了新定价页，另外两家无新变化。" },
  ],
  [
    { kind: "owner", text: "下周发新版本，公告和时间表一起定一下" },
    { kind: "member", member: "copy", name: "文案", text: "公告初稿写好了，放在工作区的 release.md，重点放在三个改动上。" },
    { kind: "member", member: "schedule", name: "排期", text: "按这份公告倒推：周一冻结，周二灰度，周四全量。" },
    { kind: "member", member: "review", name: "校对", text: "看过了，公告里的日期和排期对得上，改了两处错字。" },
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

const enScenarios: Step[][] = [
  [
    { kind: "owner", text: "Look up global EV exports over the past three years and put them in a table" },
    { kind: "tool", icon: "iconSearch", running: "Searching the web", done: "Searched the web", detail: "global EV exports annual" },
    { kind: "tool", icon: "iconWorld", running: "Reading web pages", done: "Read web pages" },
    { kind: "tool", icon: "iconFileText", running: "Writing file", done: "Wrote file", detail: "exports.csv" },
    { kind: "reply", text: "All set — split into two tables by year and vehicle type in exports.csv inside your workspace, with a source link on every row." },
  ],
  [
    { kind: "owner", text: "Go easy on exclamation marks when you write for me, and keep paragraphs short" },
    { kind: "tool", icon: "iconBrain", running: "Checking memory", done: "Checked memory" },
    { kind: "reply", text: "Got it. Whether it's me or another Coda writing for you, we'll stick to that." },
    { kind: "owner", text: "Write a short weekend camping caption for me" },
    { kind: "reply", text: "The wind moves slower in the hills. Pitch the tent, brew a pot of coffee, and leave the rush behind." },
  ],
  [
    { kind: "owner", text: "Check these three websites every 2 hours and only ping me if something changes" },
    { kind: "tool", icon: "iconClock", running: "Setting up routine", done: "Set up routine", detail: "Every 120 min" },
    { kind: "reply", text: "Scheduled. When nothing changes I'll just log \"no updates\" quietly, and only message you what's new." },
    { kind: "time", text: "2 hours later · Routine" },
    { kind: "tool", icon: "iconWorld", running: "Reading web pages", done: "Read web pages" },
    { kind: "reply", text: "Site #2 launched a new pricing page today. No changes on the other two." },
  ],
  [
    { kind: "owner", text: "We're shipping next week — let's lock down the release notes and rollout schedule" },
    { kind: "member", member: "copy", name: "Copy", text: "Drafted the announcement in release.md in the workspace, focused on the three main changes." },
    { kind: "member", member: "schedule", name: "Planner", text: "Working back from that draft: code freeze Monday, staged rollout Tuesday, full release Thursday." },
    { kind: "member", member: "review", name: "Editor", text: "Reviewed both — dates match the rollout plan, and I fixed two typos in the notes." },
  ],
  [
    { kind: "owner", text: "Check why my disk is almost full" },
    { kind: "tool", icon: "iconTerminal", running: "Running command", done: "Ran command", detail: "du -sh *" },
    { kind: "reply", text: "Mostly old build caches taking up 38 GB. I can clear them out once you give the word." },
    {
      kind: "permission",
      question: "\"bash\" will delete files. Allow it to run?",
      command: "rm -rf build/cache",
      allowed: [
        { kind: "tool", icon: "iconTerminal", running: "Running command", done: "Ran command", detail: "rm -rf build/cache" },
        { kind: "reply", text: "Cleared. Freed up 38 GB." },
      ],
      denied: [{ kind: "reply", text: "Okay, I left those files untouched." }],
    },
  ],
];

export const scenariosByLocale: Record<Locale, Step[][]> = {
  zh: zhScenarios,
  en: enScenarios,
};

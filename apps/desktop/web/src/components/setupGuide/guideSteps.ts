import type { Component } from "vue";
import {
  IconArrowsExchange,
  IconBolt,
  IconBook2,
  IconChartDots3,
  IconCloudComputing,
  IconFolderCode,
  IconGitCompare,
  IconLayoutKanban,
  IconLockCheck,
  IconMessage2,
  IconPhoto,
  IconSparkles,
  IconTerminal2,
  IconTopologyStar3,
  IconUsersGroup,
} from "@tabler/icons-vue";
import type { AppMode } from "@/lib/appMode";

export type GuideStepId =
  | "welcome"
  | "bot"
  | "workCanvas"
  | "workCollab"
  | "harness"
  | "science"
  | "permission"
  | "ready";
export type GuideLayout = "welcomeWindow" | "showcaseWindow" | "spotlightWindow" | "finaleWindow";
export type WindowVariant = "wideSplit" | "splitRight" | "splitLeft" | "editorial" | "compact" | "finale";
export type GuidePoint = { icon: Component; title: string; text: string };

export type GuideStep = {
  id: GuideStepId;
  navLabel: string;
  layout: GuideLayout;
  windowVariant: WindowVariant;
  mode: AppMode;
  workTrack?: "canvas" | "collab";
  spotlight?: string;
  eyebrow: string;
  title: string;
  lead: string;
  points?: GuidePoint[];
  note?: string;
};

// 八步同级悬浮毛玻璃弹窗引导（设计规范 v2.0 §11.10）：
// 每一步均叠在真实内部工程/工作区页面之上（/coda、/workbench?guidePreview=1、/workspace?guidePreview=1、/harness?guidePreview=1、/science?guidePreview=1），
// 画布工作台与协作空间作为同级独立步骤展示，并在对应功能区给出真实界面聚光灯框选。
export const guideSteps: GuideStep[] = [
  {
    id: "welcome",
    navLabel: "欢迎",
    layout: "welcomeWindow",
    windowVariant: "wideSplit",
    mode: "bot",
    spotlight: ".modeSwitch",
    eyebrow: "CODA PRODUCT FAMILY",
    title: "一段对话，三种内核",
    lead: "Coda Bot 默认使用 codacli。桌面单聊可切换到本机 Codex 或 Antigravity，继续同一段对话。工作台、编程与科研模块可按需开启。",
  },
  {
    id: "bot",
    navLabel: "Coda Bot",
    layout: "showcaseWindow",
    windowVariant: "splitRight",
    mode: "bot",
    spotlight: ".botMode .botDock .dockTrack",
    eyebrow: "CODA BOT · 核心主体",
    title: "让 Coda 接着做",
    lead: "从输入栏选择内核，直接说出想做的事。切换后保留聊天记录，发送时再按需补充上下文。",
    points: [
      { icon: IconMessage2, title: "自主执行并交付", text: "安全读写文件、跑命令与查网页，结果直接呈现。" },
      { icon: IconPhoto, title: "图片、音频与文件", text: "在聊天中加入附件，支持范围取决于内核和模型。" },
      { icon: IconUsersGroup, title: "多卡助手协作", text: "每张卡独立目录与记忆，支持群聊分工协作。" },
    ],
  },
  {
    id: "workCanvas",
    navLabel: "画布工作台",
    layout: "showcaseWindow",
    windowVariant: "splitLeft",
    mode: "work",
    workTrack: "canvas",
    spotlight: ".workspacePage .panelSwitcher",
    eyebrow: "CODA FOR WORK · 画布工作台",
    title: "节点连线编排创作流",
    lead: "以工程目录为中心的无限画布，串联文本与视听生成。",
    points: [
      { icon: IconTopologyStar3, title: "多模态节点连线", text: "自由串联文本、生图、视频与配乐，产物自动落盘。" },
      { icon: IconSparkles, title: "Agent 辅助搭流", text: "右侧 Agent 自动读写工程、连线并调参。" },
      { icon: IconFolderCode, title: "本地工程目录", text: "工程文件与生成产物统一落盘在工程目录。" },
    ],
  },
  {
    id: "workCollab",
    navLabel: "协作空间",
    layout: "showcaseWindow",
    windowVariant: "splitRight",
    mode: "work",
    workTrack: "collab",
    spotlight: ".collabRoot .todoBoardView .moduleHeader",
    eyebrow: "CODA FOR WORK · 协作空间",
    title: "文档看板与团队空间",
    lead: "共享文档、TODO 看板与知识库，支持本地与云端。",
    points: [
      { icon: IconLockCheck, title: "版本锁协同文档", text: "多人编辑自动冲突校验，修订记录清晰可溯。" },
      { icon: IconLayoutKanban, title: "看板与知识库", text: "管理 TODO 看板、审稿队列与对外调研表单。" },
      { icon: IconCloudComputing, title: "本地与 Cloudflare 部署", text: "单人离线即用，也可一键部署至 Cloudflare Worker。" },
    ],
  },
  {
    id: "harness",
    navLabel: "Harness",
    layout: "showcaseWindow",
    windowVariant: "splitLeft",
    mode: "harness",
    spotlight: ".harnessPage .projectSelect",
    eyebrow: "CODA HARNESS · 编程工坊",
    title: "高信噪比编程 Agent",
    lead: "面向深度开发与 Vibe Coding，改动与校验一屏闭环。",
    points: [
      { icon: IconBolt, title: "收束式执行流", text: "连续读写自动折叠串联，耗时与改动行数清晰。" },
      { icon: IconGitCompare, title: "行级 Diff 审阅", text: "等宽对比清晰标出增删行，随时核查代码范围。" },
      { icon: IconTerminal2, title: "终端校验与双入口", text: "内置命令退出状态，支持独立页或工作区唤出。" },
    ],
  },
  {
    id: "science",
    navLabel: "Science",
    layout: "showcaseWindow",
    windowVariant: "editorial",
    mode: "science",
    spotlight: ".scienceWorkspace .stageTopBar",
    eyebrow: "CODA FOR SCIENCE · 科研工作区",
    title: "从文献到图表的学术台面",
    lead: "三栏沉浸排版，涵盖文献精读、圆桌推演与科研出图。",
    points: [
      { icon: IconBook2, title: "Zotero 与三审 OCR", text: "同步文献与信源收件箱，支持对照精读与三校。" },
      { icon: IconArrowsExchange, title: "多模型圆桌推演", text: "多席位盲答与互评投票，一键沉淀为知识卡。" },
      { icon: IconChartDots3, title: "代码出图与溯源", text: "附带脚本 Diff 与指纹追踪，图表可完整复现。" },
    ],
  },
  {
    id: "permission",
    navLabel: "权限",
    layout: "spotlightWindow",
    windowVariant: "compact",
    mode: "bot",
    spotlight: ".botMode .permissionButton",
    eyebrow: "安全与控制权",
    title: "每次调用，由你掌舵",
    lead: "文件与命令调用先经本机审查，随时点盾牌切换级别。",
    note: "格式化磁盘、删除主目录等高危操作在任何模式下均拦截。",
  },
  {
    id: "ready",
    navLabel: "开始",
    layout: "finaleWindow",
    windowVariant: "finale",
    mode: "bot",
    eyebrow: "一切就绪",
    title: "连接模型，开始创造",
    lead: "登录启用云端模型路由与跨端接力，或接入离线供应商。",
  },
];

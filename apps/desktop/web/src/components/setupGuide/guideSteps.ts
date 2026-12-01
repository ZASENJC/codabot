import type { Component } from "vue";
import {
  IconArrowsExchange,
  IconCalendarRepeat,
  IconCards,
  IconFolder,
  IconMusic,
  IconPhoto,
  IconRobot,
  IconTopologyStar3,
  IconUsersGroup,
} from "@tabler/icons-vue";

import type { AppMode } from "@/lib/appMode";

// 设置引导的内容：每页一个顶部场景（guideHero.vue）、眉标、大标题与导语，正文按页给出功能条目、示例或专属组件。
// 引导窗叠在真实界面上：mode 是这一页下面要显示的一级入口（缺省停在当前入口；模块不可用时留在 Coda），
// spotlight 是真实界面里要高亮的元素（找不到或不可见时整层只铺遮罩）。
export type GuideStepId = "overview" | "bot" | "cards" | "work" | "permission";
export type GuideTone = "brand" | "info" | "success";
export type GuideItem = { icon: Component; title?: string; text: string };
export type GuideStep = {
  id: GuideStepId;
  mode?: AppMode;
  spotlight?: string;
  eyebrow: string;
  title: string;
  lead: string;
  tone: GuideTone;
  features?: GuideItem[];
  examples?: GuideItem[];
  note?: string;
};

export const guideSteps: GuideStep[] = [
  {
    id: "overview",
    spotlight: ".modeSwitch",
    eyebrow: "欢迎使用 Coda",
    title: "Coda Bot 与产品入口",
    lead: "Coda Bot 是全天候的个人 Agent 主体，可按需搭配 Coda for Work 与 Coda Harness 等模块。账号、模型与素材共用，左下角随时切换一级入口。",
    tone: "brand",
  },
  {
    id: "bot",
    mode: "bot",
    spotlight: ".botMode .messageInput",
    eyebrow: "Coda Bot",
    title: "在对话里完成一切",
    lead: "说出你想要的结果，Coda 自己读写文件、执行命令、搜索网页，再调用工具把图片、视频和音乐直接生成在对话里。",
    tone: "brand",
    examples: [
      { icon: IconPhoto, text: "把这份产品文案配成 4 张海报" },
      { icon: IconMusic, text: "给这段 vlog 配一首 30 秒的轻快背景音乐" },
      { icon: IconFolder, text: "整理下载文件夹，列出可以安全删除的文件" },
      { icon: IconCalendarRepeat, text: "每天早上 9 点把行业新闻整理成一页简报" },
    ],
    note: "生成图片、视频和音乐之前，Coda 会先让你挑选模型。",
  },
  {
    id: "cards",
    mode: "bot",
    spotlight: ".botMode .botDock .dockTrack",
    eyebrow: "Coda Bot",
    title: "一手卡牌，一群助手",
    lead: "每位 Coda 都是一张卡牌，各有专属文件夹、记忆与模型，可以同时各忙各的。",
    tone: "brand",
    features: [
      { icon: IconCards, title: "卡片分布式", text: "新建多位 Coda 分管不同的事，拖动卡牌即可排序、合成分组。" },
      { icon: IconUsersGroup, title: "群聊模式", text: "把 2 到 12 位 Coda 拉进同一个群，由主持分派，成员实时协作。" },
      { icon: IconArrowsExchange, title: "互相协作", text: "Coda 之间可以互相传话、共享记忆，把几件事串成一件事。" },
    ],
  },
  {
    id: "work",
    mode: "work",
    eyebrow: "Coda for Work",
    title: "强大而直观的节点工作台",
    lead: "用节点和连线把文本、图片、视频与音频串成流程，每一步都看得见、改得动。",
    tone: "info",
    features: [
      { icon: IconTopologyStar3, title: "节点工作台", text: "拖出节点、连上线就能生成，工程与素材都留在本机文件夹。" },
      { icon: IconRobot, title: "Agent 辅助操作", text: "内置 Agent 帮你搭节点、改参数、批量生成；Coda 也能直接操作工作台。" },
    ],
  },
  {
    id: "permission",
    mode: "bot",
    spotlight: ".botMode .permissionButton",
    eyebrow: "电脑权限",
    title: "由你决定 Coda 能做多少",
    lead: "Coda 运行在你的电脑上，每一次工具调用都先经过审查。之后可以随时用输入框旁的盾牌按钮切换。",
    tone: "success",
    note: "格式化磁盘、删除主目录这类破坏性命令，在任何模式下都不会执行。",
  },
];

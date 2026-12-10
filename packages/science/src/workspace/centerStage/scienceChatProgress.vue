<template>
  <div v-if="state" class="scienceChatProgress">
    <span class="progressIconSlot" aria-hidden="true">
      <transition name="sciIconSwap" mode="out-in">
        <!-- 1. 像素扫描：科研绘图 / 多模态视觉 OCR -->
        <svg
          v-if="state.kind === 'pixelScan'"
          key="pixelScan"
          class="activityIcon"
          viewBox="0 0 24 24">
          <defs>
            <clipPath :id="`${uid}-ps-inner`">
              <rect x="4.6" y="4.6" width="14.8" height="14.8" rx="2.7" />
            </clipPath>
            <clipPath :id="`${uid}-ps-left`">
              <rect x="0" y="0" :width="pixelWiperX" height="24" />
            </clipPath>
            <clipPath :id="`${uid}-ps-right`">
              <rect :x="pixelWiperX" y="0" :width="24 - pixelWiperX" height="24" />
            </clipPath>
          </defs>
          <g :clip-path="`url(#${uid}-ps-inner)`">
            <g :clip-path="`url(#${uid}-ps-left)`">
              <circle cx="14.3" cy="9.6" r="1.7" />
              <path d="M 4 16 L 6.3 13.7 Q 7.7 12.3 9.1 13.7 L 15.4 20" />
            </g>
            <g class="fillOnly" :clip-path="`url(#${uid}-ps-right)`">
              <rect
                v-for="(cell, idx) in pixelCells"
                :key="idx"
                :x="cell.x"
                :y="cell.y"
                :width="cell.w"
                :height="cell.h" />
            </g>
          </g>
          <rect x="4" y="4" width="16" height="16" rx="3.2" />
          <line :x1="pixelWiperX" y1="2" :x2="pixelWiperX" y2="22" />
        </svg>

        <!-- 2. 书本翻页：查阅搜索论文 / Zotero / 文献知识库 / 研读文稿 -->
        <svg
          v-else-if="state.kind === 'bookFlip'"
          key="bookFlip"
          class="activityIcon"
          viewBox="0 0 24 24">
          <path d="M 12 6.8 C 9.8 5.4, 7.0 4.9, 4.5 5.1 C 3.9 5.15, 3.5 5.6, 3.5 6.2 L 3.5 17.8 C 3.5 18.4, 3.9 18.8, 4.5 18.85 C 7.0 19.0, 9.8 19.5, 12 20.75" />
          <path d="M 12 6.8 C 14.2 5.4, 17.0 4.9, 19.5 5.1 C 20.1 5.15, 20.5 5.6, 20.5 6.2 L 20.5 17.8 C 20.5 18.4, 20.1 18.8, 19.5 18.85 C 17.0 19.0, 14.2 19.5, 12 20.75" />
          <line x1="12" y1="6.8" x2="12" y2="20.75" />
          <path :d="bookPagePath" />
        </svg>

        <!-- 3. 地球自转：公开信源订阅 / 外部检索 / 异构圆桌并发研讨 -->
        <svg
          v-else-if="state.kind === 'globeSpin'"
          key="globeSpin"
          class="activityIcon"
          viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="9" />
          <line x1="3" y1="12" x2="21" y2="12" />
          <path v-for="(d, idx) in globeMeridians" :key="idx" :d="d" />
        </svg>

        <!-- 4. 流式文本：输出回复正文 / 撰写文稿修改建议 -->
        <svg
          v-else-if="state.kind === 'streamText'"
          key="streamText"
          class="activityIcon"
          viewBox="0 0 24 24">
          <defs>
            <clipPath :id="`${uid}-st-inner`">
              <rect x="4.8" y="4.8" width="14.4" height="14.4" rx="2.3" />
            </clipPath>
          </defs>
          <g :clip-path="`url(#${uid}-st-inner)`">
            <line
              v-for="(seg, idx) in streamSegments"
              :key="idx"
              :x1="seg.x1"
              :x2="seg.x2"
              :y1="seg.y"
              :y2="seg.y"
              :stroke-opacity="seg.opacity" />
          </g>
          <rect x="4" y="4" width="16" height="16" rx="3.2" />
        </svg>

        <!-- 5. 点阵下落：深度思考链推演 / 首包等待 / 多步推理 -->
        <svg
          v-else
          key="dotRain"
          class="activityIcon"
          viewBox="0 0 24 24">
          <defs>
            <clipPath :id="`${uid}-dr-inner`">
              <rect x="4.8" y="4.8" width="14.4" height="14.4" rx="2.3" />
            </clipPath>
          </defs>
          <g class="fillOnly" :clip-path="`url(#${uid}-dr-inner)`">
            <circle
              v-for="(dot, idx) in rainDots"
              :key="idx"
              :cx="dot.x"
              :cy="dot.y"
              r="1"
              :fill-opacity="dot.opacity" />
          </g>
          <rect x="4" y="4" width="16" height="16" rx="3.2" />
        </svg>
      </transition>
    </span>

    <span class="progressTextSlot" role="status" aria-live="polite" aria-atomic="true">
      <transition name="progressSwap" type="transition" mode="out-in">
        <span :key="state.label" class="progressText" :title="state.label">{{ state.label }}</span>
      </transition>
    </span>

    <div v-if="metaText || state.mentionSeats?.length" class="progressTrailing">
      <span v-if="metaText" class="progressMeta tabularNums" aria-hidden="true">{{ metaText }}</span>
      <div v-if="state.mentionSeats?.length" class="quickMentionChips" role="group" aria-label="点击快捷 @ 圆桌席位插话">
        <button
          v-for="seat in state.mentionSeats"
          :key="seat.seatId"
          type="button"
          class="quickMentionBtn"
          :title="`点击插入 @${seat.roleName} 定向插话`"
          @click="emit('mentionSeat', seat.roleName)">
          @{{ seat.roleName }}
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { ScienceChatMessage, ScienceToolCall } from "../../api";

export type ScienceActivityKind = "pixelScan" | "bookFlip" | "globeSpin" | "streamText" | "dotRain";
export type SingleStreamPhase = "thinking" | "tool" | "text";

type MentionSeatChip = {
  seatId: string;
  roleName: string;
};

type ResolvedProgressState = {
  kind: ScienceActivityKind;
  label: string;
  stepCount: number;
  mentionSeats?: readonly MentionSeatChip[];
};

const props = defineProps<{
  messages: readonly ScienceChatMessage[];
  streaming: boolean;
  loadingHistory: boolean;
  activeStreamKind: "single" | "roundtable" | null;
  singleStreamPhase: SingleStreamPhase;
}>();

const emit = defineEmits<{
  mentionSeat: [roleName: string];
}>();

let uidSeed = 0;
function nextUid() {
  uidSeed += 1;
  return `sciProg-${uidSeed}-${Math.random().toString(36).slice(2, 7)}`;
}
const uid = nextUid();

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

function makeCubicBezier(x1: number, y1: number, x2: number, y2: number) {
  const cx = 3 * x1;
  const bx = 3 * (x2 - x1) - cx;
  const ax = 1 - cx - bx;
  const cy = 3 * y1;
  const by = 3 * (y2 - y1) - cy;
  const ay = 1 - cy - by;
  const sampleX = (t: number) => ((ax * t + bx) * t + cx) * t;
  const sampleY = (t: number) => ((ay * t + by) * t + cy) * t;
  const derivX = (t: number) => (3 * ax * t + 2 * bx) * t + cx;
  return (x: number) => {
    if (x <= 0) return 0;
    if (x >= 1) return 1;
    let t = x;
    for (let i = 0; i < 6; i++) {
      const err = sampleX(t) - x;
      const d = derivX(t);
      if (Math.abs(err) < 1e-5 || Math.abs(d) < 1e-6) break;
      t -= err / d;
    }
    return sampleY(clamp(t, 0, 1));
  };
}

const easeSnappyInOut = makeCubicBezier(0.76, 0, 0.24, 1);
const easeCosineStep = (u: number) => 0.5 - 0.5 * Math.cos(Math.PI * u);

// 1. 像素扫描固定 7x7 抖动像素网格（边缘格适度外延至描边下方避免亚像素白缝）
const pixelGrid = [
  [1, 0, 0, 0, 1, 0, 1],
  [0, 1, 0, 1, 0, 1, 0],
  [1, 0, 1, 0, 0, 0, 1],
  [0, 1, 0, 1, 0, 1, 0],
  [1, 1, 1, 0, 1, 0, 0],
  [0, 1, 0, 1, 0, 1, 0],
  [1, 0, 1, 1, 1, 0, 1],
] as const;

const pixelCells = (() => {
  const cells: { x: number; y: number; w: number; h: number }[] = [];
  for (let r = 0; r < 7; r++) {
    for (let c = 0; c < 7; c++) {
      if (!pixelGrid[r]?.[c]) continue;
      cells.push({
        x: Number((c === 0 ? 4.4 : 5 + c * 2 - 0.03).toFixed(2)),
        y: Number((r === 0 ? 4.4 : 5 + r * 2 - 0.03).toFixed(2)),
        w: c === 0 || c === 6 ? 2.65 : 2.06,
        h: r === 0 || r === 6 ? 2.65 : 2.06,
      });
    }
  }
  return cells;
})();

const streamPatterns: readonly (readonly [number, number])[][] = [
  [[8, 15]],
  [[8, 11], [14, 16]],
  [[8, 13]],
];

const rainTrailOpacities = [1.0, 0.72, 0.54, 0.38] as const;
const rainColumns = [
  { x: 7.0, v: 13.7, passes: [0.31, 1.7] },
  { x: 10.33, v: 13.7, passes: [0.73, 2.18] },
  { x: 13.67, v: 13.7, passes: [1.48, 2.61] },
  { x: 17.0, v: 24.8, passes: [0.94, 1.74, 2.65] },
] as const;

function readStringArg(args: unknown, key: string): string {
  if (!args || typeof args !== "object") return "";
  const val = (args as Record<string, unknown>)[key];
  return typeof val === "string" ? val.trim() : "";
}

function shortHint(raw: string, maxLen = 22): string {
  const clean = raw.replace(/\s+/g, " ").trim();
  if (!clean) return "";
  return clean.length > maxLen ? `${clean.slice(0, maxLen)}…` : clean;
}

function withHint(base: string, hint: string): string {
  const clean = shortHint(hint);
  return clean ? `${base} · ${clean}` : `${base}…`;
}

function resolveToolActivity(tool: ScienceToolCall): { kind: ScienceActivityKind; label: string } {
  const awaiting = tool.status === "awaitingApproval";
  const action = readStringArg(tool.args, "action");

  switch (tool.name) {
    case "runScienceFigure": {
      const figHint = readStringArg(tool.args, "title") || readStringArg(tool.args, "figId");
      if (awaiting) return { kind: "pixelScan", label: withHint("等待授权运行科研绘图脚本", figHint) };
      if (action === "rollback") return { kind: "pixelScan", label: withHint("正在回滚重绘科研图表", figHint) };
      if (action === "inspect" || action === "list") return { kind: "pixelScan", label: withHint("正在检视科研图表版本", figHint) };
      return { kind: "pixelScan", label: withHint("正在运行脚本绘制科研图表", figHint) };
    }

    case "scienceOcrWorkflow": {
      const docHint = readStringArg(tool.args, "title") || readStringArg(tool.args, "paperSlug") || readStringArg(tool.args, "relativePath");
      if (awaiting) return { kind: "pixelScan", label: withHint("等待授权执行多模态 OCR 审校", docHint) };
      if (action === "status") return { kind: "pixelScan", label: "正在检测系统视觉 OCR 能力…" };
      if (action === "list" || action === "read") return { kind: "pixelScan", label: withHint("正在读取 OCR 审校记录", docHint) };
      if (action === "export") return { kind: "pixelScan", label: withHint("正在导出 OCR 审校定稿", docHint) };
      return { kind: "pixelScan", label: withHint("正在执行多模态视觉 OCR 审校", docHint) };
    }

    case "generateImage":
    case "downloadImage":
    case "generateVideo":
    case "ffmpeg":
    case "ffprobe":
      return { kind: "pixelScan", label: awaiting ? "等待授权处理图像素材…" : "正在生成或处理视觉图像…" };

    case "literatureSearch": {
      const snowball = readStringArg(tool.args, "snowballMode");
      const queryHint = readStringArg(tool.args, "query") || readStringArg(tool.args, "journal") || readStringArg(tool.args, "doi");
      if (snowball === "citedBy") return { kind: "bookFlip", label: withHint("正在正向追踪施引文献", queryHint) };
      if (snowball === "references") return { kind: "bookFlip", label: withHint("正在反向溯源参考文献", queryHint) };
      return { kind: "bookFlip", label: withHint("正在检索公开学术论文", queryHint) };
    }

    case "zoteroLibrary": {
      const q = readStringArg(tool.args, "query");
      if (awaiting) return { kind: "bookFlip", label: "等待授权读取本机 Zotero 文献库…" };
      if (action === "collections") return { kind: "bookFlip", label: "正在翻阅 Zotero 文献分类…" };
      if (action === "status") return { kind: "bookFlip", label: "正在检测本机 Zotero 文献库…" };
      return { kind: "bookFlip", label: withHint("正在检索 Zotero 本地文献库", q) };
    }

    case "memory": {
      const q = readStringArg(tool.args, "query");
      if (action === "search" || action === "read") {
        return { kind: "bookFlip", label: withHint("正在检索论文工作区记忆", q) };
      }
      return { kind: "bookFlip", label: "正在记录论文工作区记忆…" };
    }

    case "scienceKnowledge": {
      const ocrMode = readStringArg(tool.args, "ocrMode");
      if (action === "importPaper") {
        const paperHint = readStringArg(tool.args, "doi") || readStringArg(tool.args, "arxivId") || readStringArg(tool.args, "title");
        if (ocrMode === "vision") {
          return {
            kind: "pixelScan",
            label: awaiting ? withHint("等待授权多模态视觉解析文献", paperHint) : withHint("正在多模态视觉 OCR 解析文献", paperHint),
          };
        }
        return {
          kind: "bookFlip",
          label: awaiting ? withHint("等待授权导入学术文献", paperHint) : withHint("正在导入并解析学术文献", paperHint),
        };
      }
      if (action === "read") {
        const target = readStringArg(tool.args, "paperSlug") || readStringArg(tool.args, "relPath");
        return {
          kind: "bookFlip",
          label: awaiting ? withHint("等待授权精读论文与知识笔记", target) : withHint("正在精读论文与知识笔记", target),
        };
      }
      if (action === "saveCard") {
        const cardTitle = readStringArg(tool.args, "title") || readStringArg(tool.args, "cardSlug");
        return {
          kind: "bookFlip",
          label: awaiting ? withHint("等待授权沉淀研究知识卡", cardTitle) : withHint("正在沉淀研究知识卡", cardTitle),
        };
      }
      const q = readStringArg(tool.args, "query");
      return {
        kind: "bookFlip",
        label: awaiting ? withHint("等待授权查阅文献与知识库", q) : withHint("正在查阅工作区文献与知识库", q),
      };
    }

    case "scienceManuscript": {
      const docHint = readStringArg(tool.args, "title") || readStringArg(tool.args, "path") || readStringArg(tool.args, "slug");
      if (action === "proposeEdit") {
        return {
          kind: "streamText",
          label: awaiting ? withHint("等待授权提交文稿修改建议", docHint) : withHint("正在撰写文稿修改建议", docHint),
        };
      }
      if (action === "create") {
        return {
          kind: "streamText",
          label: awaiting ? withHint("等待授权新建论文文稿", docHint) : withHint("正在创建并撰写论文文稿", docHint),
        };
      }
      if (action === "listSuggestions") {
        return {
          kind: "bookFlip",
          label: awaiting ? withHint("等待授权查阅文稿待审建议", docHint) : withHint("正在查阅文稿待审建议", docHint),
        };
      }
      return {
        kind: "bookFlip",
        label: awaiting ? withHint("等待授权研读论文文稿", docHint) : withHint("正在研读论文文稿", docHint),
      };
    }

    case "literatureFeed": {
      const feedHint = readStringArg(tool.args, "query") || readStringArg(tool.args, "journal") || readStringArg(tool.args, "category");
      if (action === "listSubscriptions") return { kind: "globeSpin", label: "正在查看学术信源订阅列表…" };
      return { kind: "globeSpin", label: withHint("正在拉取公开信源最新文献", feedHint) };
    }

    case "web_search": {
      const q = readStringArg(tool.args, "query");
      return { kind: "globeSpin", label: withHint("正在联网搜索外部信源", q) };
    }

    case "web_fetch":
      return { kind: "globeSpin", label: awaiting ? "等待授权访问外部网页信源…" : "正在读取外部网页信源…" };

    case "browser": {
      const url = readStringArg(tool.args, "url");
      if (awaiting) return { kind: "globeSpin", label: withHint("等待授权操作浏览器", url) };
      if (url) return { kind: "globeSpin", label: withHint("正在用浏览器打开网页", url) };
      if (action === "close") return { kind: "globeSpin", label: "正在关闭浏览器…" };
      return { kind: "globeSpin", label: "正在操作浏览器页面…" };
    }

    default: {
      if (tool.name.startsWith("mcp_")) {
        return { kind: "globeSpin", label: awaiting ? "等待授权调用外部 MCP 工具…" : "正在调用外部 MCP 科研工具…" };
      }
      if (awaiting) {
        const header = tool.approval?.request.header || tool.approval?.request.title || "";
        return { kind: "dotRain", label: withHint("等待你授权执行操作", header) };
      }
      return { kind: "dotRain", label: `正在执行 ${tool.name}…` };
    }
  }
}

const state = computed<ResolvedProgressState | null>(() => {
  if (!props.streaming && props.loadingHistory) {
    return {
      kind: "bookFlip",
      label: "正在翻阅研讨会话记录…",
      stepCount: 0,
    };
  }
  if (!props.streaming) return null;

  // 圆桌研讨与 @席位 续答
  if (props.activeStreamKind === "roundtable") {
    let activeTurn = undefined;
    for (let i = props.messages.length - 1; i >= 0; i--) {
      const item = props.messages[i];
      if (item?.role === "roundtable" && item.roundtable) {
        activeTurn = item.roundtable;
        break;
      }
    }
    if (!activeTurn) {
      return { kind: "dotRain", label: "正在初始化异构多模型圆桌…", stepCount: 0 };
    }

    const activeFollowUp = [...activeTurn.followUps].reverse().find(f => f.status === "streaming");
    if (activeFollowUp) {
      const hasText = activeFollowUp.content.trim().length > 0;
      return {
        kind: hasText ? "streamText" : "dotRain",
        label: hasText
          ? `@${activeFollowUp.targetSeatName} 正在流式输出续答…`
          : `@${activeFollowUp.targetSeatName} 正在思考推演…`,
        stepCount: 0,
      };
    }

    const mentionSeats: MentionSeatChip[] = activeTurn.seats.map(s => ({
      seatId: s.seatId,
      roleName: s.roleName,
    }));

    const maxIter = Math.max(1, activeTurn.maxIterations ?? 1);
    const currentIter = Math.max(
      1,
      activeTurn.currentIteration
        ?? activeTurn.iterations?.[activeTurn.iterations.length - 1]?.iteration
        ?? 1,
    );
    const iterPrefix = maxIter > 1 ? `第 ${currentIter}/${maxIter} 轮 · ` : "";
    const activeSeats = activeTurn.iterations?.find(it => it.iteration === currentIter)?.seats ?? activeTurn.seats;

    if (
      activeTurn.enableSynthesis !== false && (
        activeTurn.status === "synthesis" ||
        activeTurn.moderator.status === "thinking" ||
        activeTurn.moderator.status === "streaming"
      )
    ) {
      const hasSynthesisText = activeTurn.moderator.content.trim().length > 0;
      return {
        kind: hasSynthesisText ? "streamText" : "dotRain",
        label: hasSynthesisText ? "主持综合 · 正在输出收束结论…" : "主持综合 · 正在综合各方观点推演…",
        stepCount: 0,
        mentionSeats,
      };
    }

    if (activeTurn.status === "review") {
      const votedCount = activeSeats.filter(s => Boolean(s.vote)).length;
      return {
        kind: "globeSpin",
        label:
          votedCount > 0
            ? `${iterPrefix}交叉互评（已表决 ${votedCount}/${activeSeats.length}）…`
            : `${iterPrefix}交叉互评与表决…`,
        stepCount: 0,
        mentionSeats,
      };
    }

    const doneSeats = activeSeats.filter(s => s.status === "done").length;
    const streamingSeats = activeSeats.filter(s => s.status === "streaming" && s.content.trim().length > 0).length;

    if (activeTurn.status === "revise" || currentIter > 1) {
      return {
        kind: streamingSeats > 0 || doneSeats > 0 ? "globeSpin" : "dotRain",
        label:
          streamingSeats > 0 || doneSeats > 0
            ? `${iterPrefix}修订观点（已完成 ${doneSeats}/${activeSeats.length} 席）…`
            : `${iterPrefix}各席位正在基于上轮观点修订…`,
        stepCount: 0,
        mentionSeats,
      };
    }

    if (activeTurn.openingMode === "sequential") {
      const speakingSeat = activeSeats.find(s => s.status === "thinking" || s.status === "streaming");
      return {
        kind: speakingSeat?.status === "streaming" ? "streamText" : "dotRain",
        label: speakingSeat
          ? `${iterPrefix}顺序接力 · @${speakingSeat.roleName} 正在发言…`
          : `${iterPrefix}顺序接力（已完成 ${doneSeats}/${activeSeats.length} 席）…`,
        stepCount: 0,
        mentionSeats,
      };
    }

    if (streamingSeats > 0 || doneSeats > 0) {
      return {
        kind: "globeSpin",
        label: `${iterPrefix}圆桌并发盲答（已完成 ${doneSeats}/${activeSeats.length} 席）…`,
        stepCount: 0,
        mentionSeats,
      };
    }

    return {
      kind: "dotRain",
      label: `${iterPrefix}圆桌 ${activeSeats.length} 席位正在独立思考推演…`,
      stepCount: 0,
      mentionSeats,
    };
  }

  // 单模型研讨
  let assistantMsg: ScienceChatMessage | undefined;
  for (let i = props.messages.length - 1; i >= 0; i--) {
    const item = props.messages[i];
    if (item?.role === "assistant" && item.streaming) {
      assistantMsg = item;
      break;
    }
  }

  const tools = assistantMsg?.tools ?? [];
  const stepCount = tools.length;

  // 优先响应正在等待授权或正在运行的工具
  for (let i = tools.length - 1; i >= 0; i--) {
    const tool = tools[i]!;
    if (tool.status === "awaitingApproval" || tool.status === "running") {
      const resolved = resolveToolActivity(tool);
      return { ...resolved, stepCount };
    }
  }

  if (props.singleStreamPhase === "text" && assistantMsg?.content.trim()) {
    return {
      kind: "streamText",
      label: "正在流式输出回复…",
      stepCount,
    };
  }

  if (stepCount > 0) {
    return {
      kind: "dotRain",
      label: "正在结合工具结果继续推演…",
      stepCount,
    };
  }

  return {
    kind: "dotRain",
    label: assistantMsg?.thinking ? "正在深度思考推演…" : "正在思考并组织推演…",
    stepCount: 0,
  };
});

// ============================================================================
// 帧时钟与已耗时计时器（后台标签页或无活动状态时零开销停转，遵循 prefers-reduced-motion）
// ============================================================================
const animSec = ref(0);
const elapsedSec = ref(0);
const reducedMotion = ref(false);
const pageHidden = ref(false);

let rafId: number | null = null;
let lastFrameMs = 0;
let startedAtMs = 0;
let elapsedTimer: ReturnType<typeof setInterval> | undefined;
let motionMedia: MediaQueryList | undefined;

function formatElapsed(sec: number): string {
  if (sec < 60) return `${sec}s`;
  const mins = Math.floor(sec / 60);
  const rem = sec % 60;
  return rem > 0 ? `${mins}m ${rem}s` : `${mins}m`;
}

const metaText = computed(() => {
  const cur = state.value;
  if (!cur) return "";
  const parts: string[] = [];
  if (cur.stepCount > 0) parts.push(`第 ${cur.stepCount} 步`);
  if (elapsedSec.value >= 2) parts.push(formatElapsed(elapsedSec.value));
  return parts.join(" · ");
});

function stopRaf() {
  if (rafId !== null) {
    cancelAnimationFrame(rafId);
    rafId = null;
  }
}

function tickFrame(nowMs: number) {
  rafId = null;
  if (!state.value || reducedMotion.value || pageHidden.value) return;
  const dt = lastFrameMs > 0 ? Math.min((nowMs - lastFrameMs) / 1000, 0.1) : 0;
  lastFrameMs = nowMs;
  animSec.value += dt;
  rafId = requestAnimationFrame(tickFrame);
}

function stopElapsedTimer() {
  if (elapsedTimer !== undefined) {
    clearInterval(elapsedTimer);
    elapsedTimer = undefined;
  }
}

function syncRuntimeLoops() {
  const active = Boolean(state.value);
  if (active && !pageHidden.value) {
    if (startedAtMs > 0) {
      elapsedSec.value = Math.max(0, Math.floor((Date.now() - startedAtMs) / 1000));
    }
    if (elapsedTimer === undefined) {
      elapsedTimer = setInterval(() => {
        elapsedSec.value = Math.max(0, Math.floor((Date.now() - startedAtMs) / 1000));
      }, 1000);
    }
  } else {
    stopElapsedTimer();
  }

  if (active && !reducedMotion.value && !pageHidden.value) {
    if (rafId === null) {
      lastFrameMs = performance.now();
      rafId = requestAnimationFrame(tickFrame);
    }
  } else {
    stopRaf();
  }
}

watch(
  () => Boolean(state.value),
  active => {
    if (active) {
      startedAtMs = Date.now();
      elapsedSec.value = 0;
      animSec.value = 0;
    } else {
      startedAtMs = 0;
      elapsedSec.value = 0;
    }
    syncRuntimeLoops();
  },
  { immediate: true },
);

function onMotionPrefChange() {
  reducedMotion.value = Boolean(motionMedia?.matches);
  syncRuntimeLoops();
}

function onVisibilityChange() {
  pageHidden.value = typeof document !== "undefined" ? document.hidden : false;
  syncRuntimeLoops();
}

onMounted(() => {
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    motionMedia = window.matchMedia("(prefers-reduced-motion: reduce)");
    reducedMotion.value = motionMedia.matches;
    motionMedia.addEventListener("change", onMotionPrefChange);
  }
  if (typeof document !== "undefined") {
    pageHidden.value = document.hidden;
    document.addEventListener("visibilitychange", onVisibilityChange);
  }
  syncRuntimeLoops();
});

onBeforeUnmount(() => {
  stopRaf();
  stopElapsedTimer();
  motionMedia?.removeEventListener("change", onMotionPrefChange);
  if (typeof document !== "undefined") {
    document.removeEventListener("visibilitychange", onVisibilityChange);
  }
});

// ============================================================================
// 5 类矢量动画实时几何投影（仅当前激活的 kind 会被模板求值）
// ============================================================================

// 1. 像素扫描（T = 1.667s）
const pixelWiperX = computed(() => {
  if (reducedMotion.value) return 12;
  const period = 1.667;
  const half = period / 2;
  const sweepRatio = 0.66;
  const local = animSec.value % period;
  if (local < half) {
    const u = clamp(local / (half * sweepRatio), 0, 1);
    return Number((20 - 16 * easeSnappyInOut(u)).toFixed(3));
  }
  const u = clamp((local - half) / (half * sweepRatio), 0, 1);
  return Number((4 + 16 * easeSnappyInOut(u)).toFixed(3));
});

// 2. 书本翻页（T = 0.60s）
const bookPagePath = computed(() => {
  const t = reducedMotion.value ? 0.16 : animSec.value;
  const period = 0.6;
  const p = (t % period) / period;
  const theta = p * Math.PI;
  const c = Math.cos(theta);
  const s = Math.sin(theta);
  const ox = 12 + 8.5 * c;
  const topY = 5.1 - 2.25 * s;
  const botY = 18.85 - 1.35 * s;

  if (Math.abs(c) < 0.035) {
    return `M 12 6.8 L 12 ${topY.toFixed(3)} L 12 20.75`;
  }

  const sx = Math.sign(c);
  const cr = 0.9 * Math.abs(c);
  const tx1 = 12 + 2.2 * c;
  const ty1 = 5.4 - 1.7 * s;
  const tx2 = 12 + 5.0 * c;
  const ty2 = 4.9 - 2.0 * s;
  const bx2 = 12 + 5.0 * c;
  const by2 = 19.0 - 1.45 * s;
  const bx1 = 12 + 2.2 * c;
  const by1 = 19.5 - 1.0 * s;

  return (
    `M 12 6.8 ` +
    `C ${tx1.toFixed(2)} ${ty1.toFixed(2)}, ${tx2.toFixed(2)} ${ty2.toFixed(2)}, ${(ox - sx * cr).toFixed(2)} ${topY.toFixed(2)} ` +
    `Q ${ox.toFixed(2)} ${topY.toFixed(2)}, ${ox.toFixed(2)} ${(topY + cr).toFixed(2)} ` +
    `L ${ox.toFixed(2)} ${(botY - cr).toFixed(2)} ` +
    `Q ${ox.toFixed(2)} ${botY.toFixed(2)}, ${(ox - sx * cr).toFixed(2)} ${botY.toFixed(2)} ` +
    `C ${bx2.toFixed(2)} ${by2.toFixed(2)}, ${bx1.toFixed(2)} ${by1.toFixed(2)}, 12 20.75`
  );
});

// 3. 地球自转（T = 1.68s，单次缓动扫过 3 条经线后回到对称双经线）
const globeMeridians = computed(() => {
  const t = reducedMotion.value ? 0 : animSec.value;
  const period = 1.68;
  const p = (t % period) / period;
  const spacing = 0.8;
  const shift = 2.4 * easeSnappyInOut(p);
  const base = shift % spacing;
  const out: string[] = [];

  for (let k = -2; k <= 2; k++) {
    const u = -0.4 + k * spacing + base;
    if (Math.abs(u) >= 0.992) continue;
    if (Math.abs(u) < 0.015) {
      out.push("M 12 3 L 12 21");
    } else {
      const rx = (Math.abs(u) * 9).toFixed(3);
      const sweep = u > 0 ? 1 : 0;
      out.push(`M 12 3 A ${rx} 9 0 0 ${sweep} 12 21`);
    }
  }
  return out;
});

// 4. 流式文本（T = 1.20s = 3 × 0.40s）
const streamSegments = computed(() => {
  const t = reducedMotion.value ? 0.5 : animSec.value;
  const stepDur = 0.4;
  const totalSteps = t / stepDur;
  const stepIdx = Math.floor(totalSteps);
  const u = totalSteps - stepIdx;
  const e = easeCosineStep(u);
  const out: { x1: string; x2: string; y: string; opacity: string }[] = [];

  const pushSeg = (x1: number, x2: number, y: number, op: number) => {
    out.push({
      x1: x1.toFixed(2),
      x2: x2.toFixed(2),
      y: y.toFixed(2),
      opacity: op.toFixed(3),
    });
  };

  // 顶行上移淡出
  const pTop = streamPatterns[stepIdx % 3]!;
  const yTop = 8 - 4 * e;
  const opTop = clamp(1 - e * 1.18, 0, 1);
  if (opTop > 0.01) {
    for (const [x1, x2] of pTop) pushSeg(x1, x2, yTop, opTop);
  }

  // 中行平滑上移
  const pMid = streamPatterns[(stepIdx + 1) % 3]!;
  const yMid = 12 - 4 * e;
  for (const [x1, x2] of pMid) pushSeg(x1, x2, yMid, 1);

  // 底行自左向右打字生长并上移
  const pBot = streamPatterns[(stepIdx + 2) % 3]!;
  const yBot = 16 - 4 * e;
  const tp = clamp((u - 0.14) / 0.8, 0, 1);
  if (tp > 0) {
    if (pBot.length === 1) {
      const [x1, x2] = pBot[0]!;
      pushSeg(x1, x1 + (x2 - x1) * tp, yBot, 1);
    } else {
      const [first, second] = pBot;
      if (first && second) {
        const p1 = clamp(tp / 0.54, 0, 1);
        pushSeg(first[0], first[0] + (first[1] - first[0]) * p1, yBot, 1);
        if (tp > 0.62) {
          const p2 = clamp((tp - 0.62) / 0.38, 0, 1);
          pushSeg(second[0], second[0] + (second[1] - second[0]) * p2, yBot, 1);
        }
      }
    }
  }

  return out;
});

// 5. 点阵下落（T = 3.00s，4 列独立四点尾迹）
const rainDots = computed(() => {
  const period = 3.0;
  const t = (reducedMotion.value ? 0.1 : animSec.value) % period;
  const out: { x: string; y: string; opacity: string }[] = [];

  for (const col of rainColumns) {
    const xStr = col.x.toFixed(2);
    for (const basePass of col.passes) {
      for (let shift = -1; shift <= 1; shift++) {
        const passT = basePass + shift * period;
        const headY = 12 + (t - passT) * col.v;
        if (headY < 3.5 || headY - 9 > 20.5) continue;
        for (let k = 0; k < 4; k++) {
          const y = headY - k * 3.0;
          if (y < 3.8 || y > 20.2) continue;
          out.push({
            x: xStr,
            y: y.toFixed(2),
            opacity: rainTrailOpacities[k]!.toFixed(2),
          });
        }
      }
    }
  }
  return out;
});
</script>

<style scoped lang="scss">
.scienceChatProgress {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace8) var(--uiSpace10);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  box-shadow: none;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  -webkit-user-select: none;
  user-select: none;

  .progressIconSlot {
    display: inline-grid;
    place-items: center;
    flex-shrink: 0;
    width: 24px;
    height: 24px;
    color: var(--uiTextPrimary);

    .activityIcon {
      display: block;
      width: 24px;
      height: 24px;
      overflow: visible;
      fill: none;
      stroke: currentColor;
      stroke-width: 2;
      stroke-linecap: round;
      stroke-linejoin: round;

      .fillOnly {
        stroke: none;
        fill: currentColor;
      }
    }
  }

  .progressTextSlot {
    position: relative;
    display: flex;
    flex: 1 1 180px;
    align-items: center;
    min-width: 0;

    .progressText {
      display: block;
      min-width: 0;
      max-width: 100%;
      overflow: hidden;
      background: linear-gradient(
          90deg,
          var(--uiTextSecondary) 28%,
          var(--uiTextPrimary) 50%,
          var(--uiTextSecondary) 72%
        )
        0 0 / 200% 100%;
      -webkit-background-clip: text;
      background-clip: text;
      color: transparent;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 500;
      text-overflow: ellipsis;
      white-space: nowrap;
      animation: sciProgressShade var(--uiDurationShimmer) linear infinite;
    }
  }

  .progressTrailing {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    flex-shrink: 0;
    margin-inline-start: auto;

    .progressMeta {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      white-space: nowrap;
    }

    .quickMentionChips {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace4);

      .quickMentionBtn {
        height: 22px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        font-weight: 600;
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }

        &:active {
          transform: scale(0.95);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          color: var(--uiBrandText);
        }
      }
    }
  }
}

.tabularNums {
  font-variant-numeric: tabular-nums;
}

.sciIconSwap-enter-active {
  transition:
    transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy),
    opacity var(--uiDurationFast) var(--uiEaseOutExpo);
}

.sciIconSwap-leave-active {
  transition:
    transform var(--uiDurationInstant) var(--uiEaseExit),
    opacity var(--uiDurationInstant) var(--uiEaseExit);
}

.sciIconSwap-enter-from {
  opacity: 0;
  transform: scale(0.76);
}

.sciIconSwap-leave-to {
  opacity: 0;
  transform: scale(0.84);
}

.progressSwap-enter-active {
  transition:
    opacity var(--uiDurationFast) var(--uiEaseOutExpo),
    transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
}

.progressSwap-leave-active {
  transition:
    opacity var(--uiDurationInstant) var(--uiEaseExit),
    transform var(--uiDurationInstant) var(--uiEaseExit);
}

.progressSwap-enter-from {
  opacity: 0;
  transform: translateY(6px);
}

.progressSwap-leave-to {
  opacity: 0;
  transform: translateY(-6px);
}

@keyframes sciProgressShade {
  from {
    background-position: 200% 0;
  }
  to {
    background-position: 0 0;
  }
}

@media (prefers-reduced-motion: reduce) {
  .scienceChatProgress {
    .progressTextSlot .progressText {
      background: none;
      color: var(--uiTextSecondary);
      animation: none;
    }

    .progressTrailing .quickMentionChips .quickMentionBtn {
      transition: none;
    }
  }

  .sciIconSwap-enter-active,
  .sciIconSwap-leave-active,
  .progressSwap-enter-active,
  .progressSwap-leave-active {
    transition: none;
  }

  .sciIconSwap-enter-from,
  .sciIconSwap-leave-to,
  .progressSwap-enter-from,
  .progressSwap-leave-to {
    transform: none;
  }
}
</style>

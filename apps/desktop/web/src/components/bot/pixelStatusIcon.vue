<template>
  <svg
    class="pixelStatusIcon"
    :class="[kind, { active }]"
    viewBox="0 0 15 15"
    width="15"
    height="15"
    shape-rendering="crispEdges"
    aria-hidden="true">
    <template v-for="cell in cells" :key="cell.key">
      <rect
        v-if="cell.hollow"
        :x="cell.col * 3 + 0.45"
        :y="cell.row * 3 + 0.45"
        width="2.1"
        height="2.1"
        fill="none"
        :stroke="cell.color"
        stroke-width="0.7"
        :opacity="cell.opacity" />
      <rect
        v-else
        :x="cell.col * 3"
        :y="cell.row * 3"
        width="3"
        height="3"
        :fill="cell.color"
        :opacity="cell.opacity" />
    </template>
  </svg>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { reducedMotion } from "@/lib/reducedMotion";

export type PixelStatusKind = "thinking" | "searching" | "writing" | "running" | "asking";

type PixelCell = {
  key: string;
  row: number;
  col: number;
  color: string;
  opacity: number;
  hollow?: boolean;
};

const props = defineProps<{ kind: PixelStatusKind; active: boolean }>();

// 5 阶亮度色槽（由 CSS 变量提供浅色 / 深色双模式映射，深色直接对齐参考视频色阶）
const paletteVars = [
  "var(--pixelTone1)",
  "var(--pixelTone2)",
  "var(--pixelTone3)",
  "var(--pixelTone4)",
  "var(--pixelTone5)",
] as const;

function toneColor(level: number) {
  const index = Math.max(0, Math.min(paletteVars.length - 1, Math.round(level)));
  return paletteVars[index]!;
}

// ---------- 1. Thinking：5×5 对称几何棱镜形变 + 顺时针柔光波 ----------
type ThinkingStep = { duration: number; mask: readonly string[]; boost?: number };

const thinkingSteps: readonly ThinkingStep[] = [
  { duration: 280, mask: [".###.", "##.##", "#...#", "##.##", ".###."] },
  { duration: 65, mask: ["..#..", ".....", "#...#", ".....", "..#.."], boost: 1.5 },
  { duration: 170, mask: [".###.", "#...#", "#...#", "#...#", ".###."] },
  { duration: 230, mask: [".###.", "##.##", "#...#", "##.##", ".###."] },
  { duration: 280, mask: [".#.#.", "##.##", ".....", "##.##", ".#.#."] },
  { duration: 480, mask: [".###.", "#...#", "#...#", "#...#", ".###."] },
  { duration: 220, mask: [".###.", "##.##", "#...#", "##.##", ".###."] },
  { duration: 350, mask: [".#.#.", "##.##", ".....", "##.##", ".#.#."] },
  { duration: 110, mask: [".#.#.", "#####", ".#.#.", "#####", ".#.#."] },
  { duration: 70, mask: [".###.", "#####", "##.##", "#####", ".###."] },
  { duration: 170, mask: ["..#..", ".###.", "##.##", ".###.", "..#.."], boost: 0.6 },
  { duration: 150, mask: ["..#..", "..#..", "##.##", "..#..", "..#.."], boost: 1.4 },
  { duration: 135, mask: [".....", "..#..", ".#.#.", "..#..", "....."], boost: 2.0 },
  { duration: 400, mask: [".....", ".###.", ".#.#.", ".###.", "....."] },
  { duration: 230, mask: [".....", ".###.", ".###.", ".###.", "....."] },
  { duration: 1900, mask: [".....", "..#..", ".###.", "..#..", "....."] },
  { duration: 200, mask: [".....", ".###.", ".###.", ".###.", "....."] },
  { duration: 230, mask: [".....", ".###.", ".#.#.", ".###.", "....."] },
  { duration: 360, mask: [".....", "..#..", ".#.#.", "..#..", "....."], boost: 2.0 },
  { duration: 65, mask: ["..#..", ".###.", "##.##", ".###.", "..#.."], boost: 1.0 },
  { duration: 200, mask: [".....", ".###.", ".#.#.", ".###.", "....."] },
  { duration: 165, mask: [".#.#.", "#####", ".#.#.", "#####", ".#.#."] },
  { duration: 110, mask: [".#.#.", "##.##", ".....", "##.##", ".#.#."] },
  { duration: 55, mask: [".....", ".#.#.", ".....", ".#.#.", "....."], boost: 1.4 },
];
const thinkingTotalMs = thinkingSteps.reduce((sum, step) => sum + step.duration, 0);

function buildThinkingCells(elapsedMs: number): PixelCell[] {
  const safeMs = Math.max(0, elapsedMs);
  const loopMs = safeMs % thinkingTotalMs;
  let acc = 0;
  let current = thinkingSteps[0]!;
  for (const step of thinkingSteps) {
    if (loopMs < acc + step.duration) {
      current = step;
      break;
    }
    acc += step.duration;
  }
  const waveAngle = (safeMs / 1000) * Math.PI * 1.45;
  const breathe = 0.5 + 0.5 * Math.sin((safeMs / 1000) * Math.PI * 2.1);
  const cells: PixelCell[] = [];
  for (let row = 0; row < 5; row++) {
    const line = current.mask[row]!;
    for (let col = 0; col < 5; col++) {
      if (line[col] !== "#") continue;
      const dx = col - 2;
      const dy = row - 2;
      const dist = Math.hypot(dx, dy);
      const wave = dist < 0.1
        ? 0.4 + 0.6 * breathe
        : 0.5 + 0.5 * Math.sin(Math.atan2(dy, dx) * 2 - waveAngle);
      const level = 0.8 + wave * 2.3 + (current.boost ?? 0) * (dist <= 1.5 ? 1 : 0.45);
      cells.push({
        key: `${row}-${col}`,
        row,
        col,
        color: toneColor(level),
        opacity: 1,
      });
    }
  }
  return cells;
}

// ---------- 2. Searching：5×5 顺时针雷达扫描扇区 + 空心方块目标锁定 ----------
type SearchTarget = { row: number; col: number; triggerAngle: number };

const searchPeriodMs = 1800;
const searchTargets: readonly SearchTarget[] = [
  { row: 0, col: 4, triggerAngle: -Math.PI / 4 },
  { row: 4, col: 1, triggerAngle: (Math.PI * 2) / 3 },
  { row: 4, col: 3, triggerAngle: Math.PI / 3 },
];

function positiveAngleDiff(a: number, b: number) {
  const twoPi = Math.PI * 2;
  return (((a - b) % twoPi) + twoPi) % twoPi;
}

function buildSearchingCells(elapsedMs: number): PixelCell[] {
  const safeMs = Math.max(0, elapsedMs);
  const twoPi = Math.PI * 2;
  const beamAngle = ((safeMs % searchPeriodMs) / searchPeriodMs) * twoPi - Math.PI / 2;
  const cycleIndex = Math.floor(safeMs / searchPeriodMs);
  const activeTarget = searchTargets[cycleIndex % searchTargets.length]!;
  const targetDelta = positiveAngleDiff(beamAngle, activeTarget.triggerAngle);
  const targetVisible = targetDelta < Math.PI * 1.35;
  const targetFade = targetVisible ? Math.max(0.28, 1 - targetDelta / (Math.PI * 1.45)) : 0;

  const cells: PixelCell[] = [];
  for (let row = 0; row < 5; row++) {
    for (let col = 0; col < 5; col++) {
      if (targetVisible && row === activeTarget.row && col === activeTarget.col) {
        cells.push({
          key: `target-${row}-${col}`,
          row,
          col,
          color: toneColor(1.4 + targetFade * 2.6),
          opacity: 0.4 + targetFade * 0.6,
          hollow: true,
        });
        continue;
      }
      const dx = col - 2;
      const dy = row - 2;
      const dist = Math.hypot(dx, dy);
      if (dist < 0.1) {
        cells.push({
          key: `${row}-${col}`,
          row,
          col,
          color: toneColor(2.2),
          opacity: 0.95,
        });
        continue;
      }
      if (dist > 2.35) continue;
      const cellAngle = Math.atan2(dy, dx);
      const lag = positiveAngleDiff(beamAngle, cellAngle);
      const coneSpan = Math.PI * 0.72;
      if (lag > coneSpan) continue;
      const strength = 1 - lag / coneSpan;
      const edgeBoost = dist >= 1.8 && lag < 0.35 ? 1.15 : 0;
      const level = strength * 3.1 + edgeBoost;
      cells.push({
        key: `${row}-${col}`,
        row,
        col,
        color: toneColor(level),
        opacity: Math.max(0.32, Math.min(1, 0.25 + strength * 0.85)),
      });
    }
  }
  return cells;
}

// ---------- 3. Writing：5×5 三行打字稿 + 光标闪烁 + 暖金扫光 + 翻页清空 ----------
type WritingStep = { duration: number; lines: readonly [number, number, number]; flash?: boolean; tip?: readonly [number, number] };

const writingSteps: readonly WritingStep[] = [
  { duration: 90, lines: [1, 0, 0], tip: [0, 0] },
  { duration: 90, lines: [2, 0, 0], tip: [0, 1] },
  { duration: 85, lines: [3, 0, 0], tip: [0, 2] },
  { duration: 90, lines: [4, 0, 0], tip: [0, 3] },
  { duration: 95, lines: [5, 0, 0], tip: [0, 4] },
  { duration: 95, lines: [5, 1, 0], tip: [2, 0] },
  { duration: 95, lines: [5, 2, 0], tip: [2, 1] },
  { duration: 95, lines: [5, 3, 0], tip: [2, 2] },
  { duration: 95, lines: [5, 4, 0], tip: [2, 3] },
  { duration: 95, lines: [5, 4, 1], tip: [4, 0] },
  { duration: 95, lines: [5, 4, 2], tip: [4, 1] },
  { duration: 95, lines: [5, 4, 3], tip: [4, 2] },
  { duration: 330, lines: [5, 4, 4], tip: [4, 3] },
  { duration: 330, lines: [5, 4, 3] },
  { duration: 330, lines: [5, 4, 4], tip: [4, 3] },
  { duration: 330, lines: [5, 4, 3] },
  { duration: 330, lines: [5, 4, 4], tip: [4, 3] },
  { duration: 330, lines: [5, 4, 3] },
  { duration: 140, lines: [5, 4, 3], flash: true },
  { duration: 120, lines: [0, 0, 0] },
];
const writingTotalMs = writingSteps.reduce((sum, step) => sum + step.duration, 0);

function buildWritingCells(elapsedMs: number): PixelCell[] {
  const safeMs = Math.max(0, elapsedMs);
  const loopMs = safeMs % writingTotalMs;
  let acc = 0;
  let current = writingSteps[0]!;
  for (const step of writingSteps) {
    if (loopMs < acc + step.duration) {
      current = step;
      break;
    }
    acc += step.duration;
  }
  const rows = [0, 2, 4] as const;
  const shimmerPos = ((safeMs % 1600) / 1600) * 7 - 1;
  const cells: PixelCell[] = [];
  rows.forEach((row, index) => {
    const length = current.lines[index]!;
    for (let col = 0; col < length; col++) {
      if (current.flash) {
        cells.push({ key: `${row}-${col}`, row, col, color: toneColor(0), opacity: 0.92 });
        continue;
      }
      const isTip = current.tip?.[0] === row && current.tip?.[1] === col;
      const dist = Math.abs(col + row * 0.25 - shimmerPos);
      const shimmer = Math.max(0, 1 - dist / 2.2);
      const level = isTip ? 4 : 1.3 + shimmer * 2.3;
      cells.push({
        key: `${row}-${col}`,
        row,
        col,
        color: toneColor(level),
        opacity: 1,
      });
    }
  });
  return cells;
}

// ---------- 4. Running code：5×5 外圈 16 格顺时针 4 像素彗星 + 中心脉动点 ----------
const perimeterPath: readonly (readonly [number, number])[] = [
  [0, 0], [0, 1], [0, 2], [0, 3], [0, 4],
  [1, 4], [2, 4], [3, 4], [4, 4],
  [4, 3], [4, 2], [4, 1], [4, 0],
  [3, 0], [2, 0], [1, 0],
];
const runningLapMs = 1070;

function buildRunningCells(elapsedMs: number): PixelCell[] {
  const safeMs = Math.max(0, elapsedMs);
  const stepIndex = Math.floor(((safeMs % runningLapMs) / runningLapMs) * perimeterPath.length);
  const pulse = 0.5 + 0.5 * Math.sin((safeMs / runningLapMs) * Math.PI * 2);
  const cells: PixelCell[] = [
    {
      key: "center",
      row: 2,
      col: 2,
      color: toneColor(1.4 + pulse * 1.4),
      opacity: 0.78 + pulse * 0.22,
    },
  ];
  const trailLevels = [4, 3, 2, 0.8] as const;
  const trailOpacity = [1, 0.96, 0.86, 0.72] as const;
  for (let offset = 0; offset < trailLevels.length; offset++) {
    const idx = (stepIndex - offset + perimeterPath.length) % perimeterPath.length;
    const [row, col] = perimeterPath[idx]!;
    cells.push({
      key: `comet-${offset}`,
      row,
      col,
      color: toneColor(trailLevels[offset]!),
      opacity: trailOpacity[offset]!,
    });
  }
  return cells;
}

// ---------- 5. Asking you：5×5 像素问号逐笔描出 + 柔粉扫光 ----------
const questionPixels: readonly (readonly [number, number])[] = [
  [0, 1], [0, 2], [0, 3], [1, 3], [2, 2], [4, 2],
];

type AskingStep = { duration: number; count: number; dim?: boolean };

const askingSteps: readonly AskingStep[] = [
  { duration: 95, count: 1 },
  { duration: 85, count: 2 },
  { duration: 95, count: 3 },
  { duration: 75, count: 4 },
  { duration: 230, count: 5 },
  { duration: 2100, count: 6 },
  { duration: 170, count: 6, dim: true },
  { duration: 150, count: 0 },
];
const askingTotalMs = askingSteps.reduce((sum, step) => sum + step.duration, 0);

function buildAskingCells(elapsedMs: number): PixelCell[] {
  const safeMs = Math.max(0, elapsedMs);
  const loopMs = safeMs % askingTotalMs;
  let acc = 0;
  let current = askingSteps[0]!;
  for (const step of askingSteps) {
    if (loopMs < acc + step.duration) {
      current = step;
      break;
    }
    acc += step.duration;
  }
  const shimmerPos = ((safeMs % 1500) / 1500) * 7 - 1;
  const cells: PixelCell[] = [];
  for (let index = 0; index < current.count; index++) {
    const [row, col] = questionPixels[index]!;
    if (current.dim) {
      cells.push({ key: `${row}-${col}`, row, col, color: toneColor(0), opacity: 0.72 });
      continue;
    }
    const dist = Math.abs(row + col * 0.35 - shimmerPos);
    const shimmer = Math.max(0, 1 - dist / 2.4);
    const isNewest = current.count < 6 && index === current.count - 1;
    const level = isNewest ? 4 : 1.6 + shimmer * 2.2;
    cells.push({
      key: `${row}-${col}`,
      row,
      col,
      color: toneColor(level),
      opacity: 1,
    });
  }
  return cells;
}

// 减弱动效时展示每种状态最具辨识度的静态关键帧。
const staticPhaseMs: Record<PixelStatusKind, number> = {
  thinking: 420,
  searching: 350,
  writing: 1400,
  running: 420,
  asking: 1200,
};

const elapsed = ref(staticPhaseMs[props.kind]);
let rafId = 0;
let originMs = 0;
let lastTickMs = 0;
const frameIntervalMs = 33; // ~30fps，贴合参考视频原始像素帧率且零多余重绘

function stopLoop() {
  if (!rafId) return;
  cancelAnimationFrame(rafId);
  rafId = 0;
}

function tick(now: number) {
  if (!props.active || reducedMotion() || document.hidden) {
    rafId = 0;
    return;
  }
  if (!originMs) originMs = now;
  if (now - lastTickMs >= frameIntervalMs) {
    lastTickMs = now;
    elapsed.value = Math.max(0, now - originMs);
  }
  rafId = requestAnimationFrame(tick);
}

function syncLoop() {
  stopLoop();
  if (!props.active) return;
  if (reducedMotion()) {
    elapsed.value = staticPhaseMs[props.kind];
    return;
  }
  if (document.hidden) return;
  originMs = 0;
  lastTickMs = 0;
  elapsed.value = 0;
  rafId = requestAnimationFrame(tick);
}

function handleVisibilityChange() {
  if (document.hidden) stopLoop();
  else if (props.active && !rafId) syncLoop();
}

document.addEventListener("visibilitychange", handleVisibilityChange);

watch(() => [props.active, props.kind] as const, () => {
  syncLoop();
}, { immediate: true });

onBeforeUnmount(() => {
  stopLoop();
  document.removeEventListener("visibilitychange", handleVisibilityChange);
});

const cells = computed<PixelCell[]>(() => {
  const t = elapsed.value;
  switch (props.kind) {
    case "searching": return buildSearchingCells(t);
    case "writing": return buildWritingCells(t);
    case "running": return buildRunningCells(t);
    case "asking": return buildAskingCells(t);
    default: return buildThinkingCells(t);
  }
});
</script>

<style scoped lang="scss">
// 5 组 5×5 像素状态色阶：浅色（暖纸底高对比墨阶）与深色（对齐参考视频发光色阶）。
.pixelStatusIcon {
  display: block;
  flex-shrink: 0;
  width: 15px;
  height: 15px;
  opacity: 0;
  transform: scale(0.84);
  transition: opacity var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard);

  &.active {
    opacity: 1;
    transform: scale(1);
  }

  &.thinking {
    --pixelTone1: #C8BCF7;
    --pixelTone2: #9A84F2;
    --pixelTone3: #7154E4;
    --pixelTone4: #5436CC;
    --pixelTone5: #3C1FA8;
  }

  &.searching {
    --pixelTone1: #B4DDF9;
    --pixelTone2: #6DBBF2;
    --pixelTone3: #2E90DB;
    --pixelTone4: #136FC0;
    --pixelTone5: #0A5294;
  }

  &.writing {
    --pixelTone1: #F0D284;
    --pixelTone2: #E3AF38;
    --pixelTone3: #CC8C12;
    --pixelTone4: #AD6D07;
    --pixelTone5: #885000;
  }

  &.running {
    --pixelTone1: #A4E4D9;
    --pixelTone2: #4EC6B4;
    --pixelTone3: #1E9E8D;
    --pixelTone4: #0E7E70;
    --pixelTone5: #065B51;
  }

  &.asking {
    --pixelTone1: #F2BCE0;
    --pixelTone2: #E280C1;
    --pixelTone3: #C94D9E;
    --pixelTone4: #AC3284;
    --pixelTone5: #8A1D67;
  }
}

:global(html.dark) .pixelStatusIcon {
  &.thinking {
    --pixelTone1: #4B36BA;
    --pixelTone2: #6C54E4;
    --pixelTone3: #9078F5;
    --pixelTone4: #C4B7FF;
    --pixelTone5: #EEF0FF;
  }

  &.searching {
    --pixelTone1: #1E6288;
    --pixelTone2: #2E84B8;
    --pixelTone3: #50AEF2;
    --pixelTone4: #88D4FF;
    --pixelTone5: #E4F7FF;
  }

  &.writing {
    --pixelTone1: #C27E00;
    --pixelTone2: #E6AE30;
    --pixelTone3: #F5CE6C;
    --pixelTone4: #FCE3A8;
    --pixelTone5: #FFF5D8;
  }

  &.running {
    --pixelTone1: #187C72;
    --pixelTone2: #24A89C;
    --pixelTone3: #3ED2BC;
    --pixelTone4: #8BF2E2;
    --pixelTone5: #E4FFFA;
  }

  &.asking {
    --pixelTone1: #962A6E;
    --pixelTone2: #DC6CB8;
    --pixelTone3: #F098D4;
    --pixelTone4: #F8C2E6;
    --pixelTone5: #FFE6F7;
  }
}

@media (prefers-reduced-motion: reduce) {
  .pixelStatusIcon {
    transition: none;
  }
}
</style>

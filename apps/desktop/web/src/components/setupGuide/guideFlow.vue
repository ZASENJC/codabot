<template>
  <figure class="guideFlow" aria-label="你的想法经 Coda Bot 或 Coda for Work 变成成果">
    <svg class="flowLinks" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
      <path d="M13 50 C 32 50, 30 30, 50 30" />
      <path class="quiet" d="M13 50 C 32 50, 30 70, 50 70" />
      <path d="M50 30 C 70 30, 68 50, 87 50" />
      <path class="quiet" d="M50 70 C 70 70, 68 50, 87 50" />
    </svg>
    <div v-for="node in nodes" :key="node.id" class="flowNode" :class="[node.id, node.labelAbove && 'labelAbove']" :style="{ left: node.left, top: node.top }">
      <span class="nodeTile">
        <botAvatar v-if="node.id === 'bot'" neutral :size="34" />
        <workMark v-else-if="node.id === 'work'" :size="32" />
        <component :is="node.icon" v-else :size="24" aria-hidden="true" />
      </span>
      <span class="nodeLabel"><strong>{{ node.title }}</strong><span>{{ node.text }}</span></span>
    </div>
  </figure>
</template>

<script setup lang="ts">
import { IconBulb, IconSparkles } from "@tabler/icons-vue";
import botAvatar from "@/components/bot/botAvatar.vue";
import workMark from "@/components/bot/workMark.vue";

// 第一页的流程示意（参照参考图的本地/云端流程图）：同一个想法，可以交给 Coda 在对话里完成，也可以在 Work 里用节点编排。
const nodes = [
  { id: "idea", title: "你的想法", text: "一句话或一个工程", icon: IconBulb, left: "13%", top: "50%" },
  { id: "bot", title: "Coda Bot", text: "在对话里完成", left: "50%", top: "30%", labelAbove: true },
  { id: "work", title: "Coda for Work", text: "在画布上编排", left: "50%", top: "70%" },
  { id: "result", title: "成果", text: "图片、视频、音乐与文件", icon: IconSparkles, left: "87%", top: "50%" },
];
</script>

<style scoped lang="scss">
// 线连到各节点中心，被不透明的节点块盖住两端，宽度变化时不用重新计算端点。窄时（容器查询）缩小图块与标签，标签不压到中间的图块。
.guideFlow {
  position: relative;
  container-type: inline-size;
  height: 264px;
  margin: 0;

  .flowLinks {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;

    path {
      fill: none;
      stroke: var(--uiBorderControl);
      stroke-width: 1.25;
      stroke-dasharray: 4 5;
      vector-effect: non-scaling-stroke;
      animation: flow 1.6s linear infinite;
    }

    .quiet { stroke: var(--uiTextDisabled); }
  }

  .flowNode {
    position: absolute;
    width: 0;
    height: 0;

    .nodeTile {
      position: absolute;
      top: 0;
      left: 0;
      display: grid;
      place-items: center;
      width: 60px;
      height: 60px;
      border-radius: var(--uiRadiusMd);
      background:
        radial-gradient(circle, color-mix(in oklch, var(--uiTextDisabled) 45%, transparent) 0.7px, transparent 1px) 0 0 / 6px 6px,
        var(--uiBgElevated);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      color: var(--uiTextSecondary);
      transform: translate(-50%, -50%);
    }

    .nodeLabel {
      position: absolute;
      top: 36px;
      left: 0;
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: var(--uiSpace2);
      width: 136px;
      text-align: center;
      transform: translateX(-50%);

      strong { color: var(--uiTextPrimary); font-size: var(--uiFontBodySm); font-weight: 600; line-height: var(--uiLineBodySm); }
      span { color: var(--uiTextTertiary); font-size: var(--uiFontLabel); line-height: var(--uiLineLabel); }
    }

    &.labelAbove .nodeLabel { top: auto; bottom: 36px; }
  }

  @container (max-width: 460px) {
    .flowNode {
      .nodeTile { width: 48px; height: 48px; }
      .nodeLabel { top: 30px; width: 100px; }
      &.labelAbove .nodeLabel { bottom: 30px; }
    }
  }
}

@keyframes flow {
  to { stroke-dashoffset: -18; }
}

@media (prefers-reduced-motion: reduce) {
  .guideFlow .flowLinks path { animation: none; }
}
</style>

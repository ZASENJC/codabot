<template>
  <section class="mermaidCard" :aria-label="diagramTitle">
    <header class="mermaidHeader">
      <div class="mermaidMeta">
        <icon-git-fork :size="15" aria-hidden="true" />
        <span class="mermaidBadge">{{ diagramKindLabel }}</span>
        <span class="mermaidStats">{{ summaryText }}</span>
      </div>
      <div class="mermaidActions">
        <button
          type="button"
          class="mermaidToggle"
          @click="showSource = !showSource">
          <component :is="showSource ? IconEye : IconCode" :size="14" aria-hidden="true" />
          <span>{{ showSource ? "图表预览" : "源码" }}</span>
        </button>
      </div>
    </header>

    <pre v-if="showSource || parsed.kind === 'other'" class="mermaidSource"><code>{{ code.trim() }}</code></pre>

    <div v-else-if="parsed.kind === 'flowchart' && flowLayout" class="mermaidViewport">
      <svg
        class="mermaidSvg"
        :viewBox="`0 0 ${flowLayout.width} ${flowLayout.height}`"
        :style="{ width: `${flowLayout.width}px`, maxWidth: '100%', height: 'auto' }"
        role="img"
        :aria-label="`流程图（${flowLayout.nodes.length} 个节点）`">
        <defs>
          <marker
            :id="markerId"
            viewBox="0 0 10 10"
            refX="8"
            refY="5"
            markerWidth="6"
            markerHeight="6"
            orient="auto-start-reverse">
            <path d="M 1 2 L 9 5 L 1 8 z" class="arrowHead" />
          </marker>
        </defs>
        <g v-for="edge in flowLayout.edges" :key="edge.key" class="flowEdge">
          <path
            :d="edge.path"
            :class="['edgePath', { dashed: edge.dashed, thick: edge.thick }]"
            :marker-end="`url(#${markerId})`" />
          <g v-if="edge.label" :transform="`translate(${edge.labelX}, ${edge.labelY})`">
            <rect
              :x="-edge.labelWidth / 2"
              y="-10"
              :width="edge.labelWidth"
              height="20"
              rx="6"
              class="edgeLabelBg" />
            <text y="4" text-anchor="middle" class="edgeLabelText">{{ edge.label }}</text>
          </g>
        </g>
        <g v-for="node in flowLayout.nodes" :key="node.id" class="flowNode">
          <polygon
            v-if="node.shape === 'diamond'"
            :points="diamondPoints(node)"
            class="nodeBox diamond" />
          <rect
            v-else
            :x="node.x - node.width / 2"
            :y="node.y - node.height / 2"
            :width="node.width"
            :height="node.height"
            :rx="node.shape === 'pill' || node.shape === 'circle' ? node.height / 2 : 10"
            class="nodeBox" />
          <text
            :x="node.x"
            :y="node.y + 4"
            text-anchor="middle"
            class="nodeText">{{ node.label }}</text>
        </g>
      </svg>
    </div>

    <div v-else-if="parsed.kind === 'sequence' && seqLayout" class="mermaidViewport">
      <svg
        class="mermaidSvg"
        :viewBox="`0 0 ${seqLayout.width} ${seqLayout.height}`"
        :style="{ width: `${seqLayout.width}px`, maxWidth: '100%', height: 'auto' }"
        role="img"
        :aria-label="`时序图（${seqLayout.participants.length} 个参与者）`">
        <defs>
          <marker
            :id="markerId"
            viewBox="0 0 10 10"
            refX="8"
            refY="5"
            markerWidth="6"
            markerHeight="6"
            orient="auto-start-reverse">
            <path d="M 1 2 L 9 5 L 1 8 z" class="arrowHead" />
          </marker>
        </defs>
        <g v-for="actor in seqLayout.participants" :key="actor.id" class="seqActor">
          <line
            :x1="actor.x"
            :y1="46"
            :x2="actor.x"
            :y2="seqLayout.height - 20"
            class="seqLifeline" />
          <rect
            :x="actor.x - actor.width / 2"
            y="12"
            :width="actor.width"
            height="32"
            rx="10"
            class="nodeBox" />
          <text :x="actor.x" y="32" text-anchor="middle" class="nodeText">{{ actor.label }}</text>
        </g>
        <g v-for="(msg, index) in seqLayout.messages" :key="index" class="seqMessage">
          <template v-if="msg.isNote">
            <rect
              :x="msg.x1 - 76"
              :y="msg.y - 14"
              width="152"
              height="24"
              rx="8"
              class="seqNoteBox" />
            <text :x="msg.x1" :y="msg.y + 2" text-anchor="middle" class="edgeLabelText">{{ msg.label }}</text>
          </template>
          <template v-else-if="msg.x1 === msg.x2">
            <path
              :d="`M ${msg.x1} ${msg.y - 6} H ${msg.x1 + 38} V ${msg.y + 12} H ${msg.x1}`"
              :class="['edgePath', { dashed: msg.dashed }]"
              :marker-end="`url(#${markerId})`" />
            <text :x="msg.x1 + 44" :y="msg.y + 6" class="edgeLabelText">{{ msg.label }}</text>
          </template>
          <template v-else>
            <line
              :x1="msg.x1"
              :y1="msg.y"
              :x2="msg.x2"
              :y2="msg.y"
              :class="['edgePath', { dashed: msg.dashed }]"
              :marker-end="`url(#${markerId})`" />
            <text
              :x="(msg.x1 + msg.x2) / 2"
              :y="msg.y - 7"
              text-anchor="middle"
              class="edgeLabelText">{{ msg.label }}</text>
          </template>
        </g>
      </svg>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { graphlib, layout } from "@dagrejs/dagre";
import { IconCode, IconEye, IconGitFork } from "@tabler/icons-vue";

const props = defineProps<{ code: string }>();
const showSource = ref(false);
const markerId = `mermaidArrow-${Math.random().toString(36).slice(2, 9)}`;

type NodeShape = "rect" | "round" | "pill" | "diamond" | "circle";
interface FlowNode { id: string; label: string; shape: NodeShape }
interface FlowEdge { from: string; to: string; label: string; dashed: boolean; thick: boolean }
interface SeqParticipant { id: string; label: string }
interface SeqMessage { from: string; to: string; label: string; dashed: boolean; isNote?: boolean }

type ParsedDiagram =
  | { kind: "flowchart"; direction: "TB" | "LR" | "BT" | "RL"; nodes: FlowNode[]; edges: FlowEdge[] }
  | { kind: "sequence"; participants: SeqParticipant[]; messages: SeqMessage[] }
  | { kind: "other"; header: string; lineCount: number };

function parseNodeToken(raw: string): FlowNode {
  const trimmed = raw.trim();
  const patterns: [RegExp, NodeShape][] = [
    [/^([A-Za-z0-9_.-]+)\(\((.+)\)\)$/, "circle"],
    [/^([A-Za-z0-9_.-]+)\(\[(.+)\]\)$/, "pill"],
    [/^([A-Za-z0-9_.-]+)\{(.+)\}$/, "diamond"],
    [/^([A-Za-z0-9_.-]+)\((.+)\)$/, "round"],
    [/^([A-Za-z0-9_.-]+)\[(.+)\]$/, "rect"],
  ];
  for (const [re, shape] of patterns) {
    const m = trimmed.match(re);
    if (m) {
      return { id: m[1]!, label: m[2]!.replace(/^["']|["']$/g, ""), shape };
    }
  }
  const cleanId = trimmed.replace(/[^A-Za-z0-9_.-]/g, "") || trimmed;
  return { id: cleanId, label: cleanId, shape: "rect" };
}

function parseFlowchart(lines: string[]): ParsedDiagram {
  const first = lines[0]?.trim() ?? "";
  const dirMatch = first.match(/^(?:flowchart|graph)\s+(TB|TD|BT|LR|RL)/i);
  const rawDir = (dirMatch?.[1]?.toUpperCase() ?? "TB") as "TB" | "TD" | "BT" | "LR" | "RL";
  const direction: "TB" | "LR" | "BT" | "RL" = rawDir === "TD" ? "TB" : rawDir;
  const nodeMap = new Map<string, FlowNode>();
  const edges: FlowEdge[] = [];

  const registerNode = (token: string): string => {
    const parsed = parseNodeToken(token);
    const prev = nodeMap.get(parsed.id);
    if (!prev || (prev.label === prev.id && parsed.label !== parsed.id)) {
      nodeMap.set(parsed.id, parsed);
    }
    return parsed.id;
  };

  for (const rawLine of lines.slice(1)) {
    const line = rawLine.replace(/%%.*$/, "").trim();
    if (!line || line === "end" || /^(?:subgraph|classDef|class|style|linkStyle|click)\b/i.test(line)) continue;

    // 匹配带标签连线：A -->|label| B 或 A -- label --> B 或普通 A --> B / -.-> / ==>
    const pipeEdge = line.match(/^(.+?)\s*(-->|---|-\.->|==>)\s*\|([^|]+)\|\s*(.+)$/);
    if (pipeEdge) {
      const from = registerNode(pipeEdge[1]!);
      const to = registerNode(pipeEdge[4]!);
      edges.push({ from, to, label: pipeEdge[3]!.trim(), dashed: pipeEdge[2]!.includes("."), thick: pipeEdge[2]!.includes("=") });
      continue;
    }

    const inlineLabelEdge = line.match(/^(.+?)\s*(?:--\s+(.+?)\s+-->|-\.\s*(.+?)\s*\.->|==\s+(.+?)\s+==>)\s*(.+)$/);
    if (inlineLabelEdge) {
      const from = registerNode(inlineLabelEdge[1]!);
      const to = registerNode(inlineLabelEdge[5]!);
      const label = (inlineLabelEdge[2] || inlineLabelEdge[3] || inlineLabelEdge[4] || "").trim();
      edges.push({ from, to, label, dashed: Boolean(inlineLabelEdge[3]), thick: Boolean(inlineLabelEdge[4]) });
      continue;
    }

    const simpleEdge = line.match(/^(.+?)\s*(-->|---|-\.->|==>|--o|--x)\s*(.+)$/);
    if (simpleEdge) {
      const from = registerNode(simpleEdge[1]!);
      const to = registerNode(simpleEdge[3]!);
      edges.push({ from, to, label: "", dashed: simpleEdge[2]!.includes("."), thick: simpleEdge[2]!.includes("=") });
      continue;
    }

    if (/^[A-Za-z0-9_.-]+(?:\[|\(|\{)/.test(line)) {
      registerNode(line);
    }
  }

  return { kind: "flowchart", direction, nodes: [...nodeMap.values()], edges };
}

function parseSequence(lines: string[]): ParsedDiagram {
  const participantMap = new Map<string, SeqParticipant>();
  const messages: SeqMessage[] = [];
  const ensureParticipant = (rawId: string, alias?: string) => {
    const id = rawId.trim();
    if (!id) return;
    if (!participantMap.has(id)) {
      participantMap.set(id, { id, label: alias?.trim() || id });
    } else if (alias?.trim()) {
      participantMap.set(id, { id, label: alias.trim() });
    }
  };

  for (const rawLine of lines.slice(1)) {
    const line = rawLine.replace(/%%.*$/, "").trim();
    if (!line || /^(?:autonumber|loop|alt|else|opt|par|and|end|activate|deactivate)\b/i.test(line)) continue;
    const partMatch = line.match(/^(?:participant|actor)\s+([A-Za-z0-9_.-]+)(?:\s+as\s+(.+))?$/i);
    if (partMatch) {
      ensureParticipant(partMatch[1]!, partMatch[2]);
      continue;
    }
    const noteMatch = line.match(/^Note\s+(?:over|left of|right of)\s+([^:]+):\s*(.+)$/i);
    if (noteMatch) {
      const target = noteMatch[1]!.split(",")[0]!.trim();
      ensureParticipant(target);
      messages.push({ from: target, to: target, label: noteMatch[2]!.trim(), dashed: false, isNote: true });
      continue;
    }
    const msgMatch = line.match(/^([A-Za-z0-9_.-]+)\s*(-->>|->>|-->|->)\s*([A-Za-z0-9_.-]+)\s*:\s*(.*)$/);
    if (msgMatch) {
      ensureParticipant(msgMatch[1]!);
      ensureParticipant(msgMatch[3]!);
      messages.push({
        from: msgMatch[1]!,
        to: msgMatch[3]!,
        label: msgMatch[4]!.trim(),
        dashed: msgMatch[2]!.startsWith("--"),
      });
    }
  }

  return { kind: "sequence", participants: [...participantMap.values()], messages };
}

const parsed = computed<ParsedDiagram>(() => {
  const lines = props.code.replaceAll("\r\n", "\n").split("\n").filter(line => line.trim().length > 0);
  const first = lines[0]?.trim() ?? "";
  if (/^(?:flowchart|graph)\b/i.test(first)) return parseFlowchart(lines);
  if (/^sequenceDiagram\b/i.test(first)) return parseSequence(lines);
  return { kind: "other", header: first.split(/\s+/)[0] || "mermaid", lineCount: lines.length };
});

const diagramKindLabel = computed(() => {
  if (parsed.value.kind === "flowchart") return `Mermaid 流程图 (${parsed.value.direction})`;
  if (parsed.value.kind === "sequence") return "Mermaid 时序图";
  return `Mermaid (${parsed.value.header})`;
});

const diagramTitle = computed(() => diagramKindLabel.value);

const summaryText = computed(() => {
  if (parsed.value.kind === "flowchart") return `${parsed.value.nodes.length} 节点 · ${parsed.value.edges.length} 连线`;
  if (parsed.value.kind === "sequence") return `${parsed.value.participants.length} 参与者 · ${parsed.value.messages.length} 消息`;
  return `${parsed.value.lineCount} 行结构`;
});

const flowLayout = computed(() => {
  if (parsed.value.kind !== "flowchart" || !parsed.value.nodes.length) return null;
  const g = new graphlib.Graph();
  g.setGraph({ rankdir: parsed.value.direction, nodesep: 36, ranksep: 48, marginx: 20, marginy: 20 });
  g.setDefaultEdgeLabel(() => ({}));

  for (const n of parsed.value.nodes) {
    const charUnits = [...n.label].reduce((sum, ch) => sum + (ch.charCodeAt(0) > 127 ? 13 : 7.5), 0);
    const width = Math.max(88, Math.min(240, Math.round(charUnits + 28)));
    const height = n.shape === "diamond" ? 46 : 36;
    g.setNode(n.id, { width, height, label: n.label, shape: n.shape });
  }
  parsed.value.edges.forEach((e, idx) => {
    g.setEdge(e.from, e.to, { label: e.label, dashed: e.dashed, thick: e.thick, key: `${e.from}-${e.to}-${idx}` });
  });
  layout(g);

  const graphMeta = g.graph();
  const width = Math.max(240, Math.ceil((graphMeta.width ?? 320) + 16));
  const height = Math.max(140, Math.ceil((graphMeta.height ?? 180) + 16));

  const nodes = g.nodes().map(id => {
    const data = g.node(id) as unknown as { x: number; y: number; width: number; height: number; label: string; shape: NodeShape };
    return { id, ...data };
  });

  const edges = g.edges().map(edgeObj => {
    const edgeData = g.edge(edgeObj) as unknown as {
      points?: { x: number; y: number }[];
      label: string;
      dashed: boolean;
      thick: boolean;
      key: string;
    };
    const pts = edgeData.points ?? [];
    const path = pts.length
      ? `M ${pts[0]!.x.toFixed(1)} ${pts[0]!.y.toFixed(1)} ` + pts.slice(1).map(p => `L ${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join(" ")
      : "";
    const mid = pts[Math.floor(pts.length / 2)] ?? { x: 0, y: 0 };
    const labelWidth = edgeData.label ? Math.max(40, edgeData.label.length * 10 + 16) : 0;
    return {
      key: edgeData.key,
      path,
      label: edgeData.label,
      dashed: edgeData.dashed,
      thick: edgeData.thick,
      labelX: mid.x,
      labelY: mid.y,
      labelWidth,
    };
  });

  return { width, height, nodes, edges };
});

const seqLayout = computed(() => {
  if (parsed.value.kind !== "sequence" || !parsed.value.participants.length) return null;
  const colGap = 148;
  const padX = 88;
  const participants = parsed.value.participants.map((p, index) => ({
    ...p,
    x: padX + index * colGap,
    width: Math.max(88, Math.min(132, p.label.length * 11 + 24)),
  }));
  const xMap = new Map(participants.map(p => [p.id, p.x]));
  const startY = 74;
  const rowGap = 42;
  const messages = parsed.value.messages.map((m, idx) => ({
    ...m,
    x1: xMap.get(m.from) ?? padX,
    x2: xMap.get(m.to) ?? padX,
    y: startY + idx * rowGap,
  }));
  const width = Math.max(320, padX * 2 + Math.max(0, participants.length - 1) * colGap);
  const height = Math.max(160, startY + messages.length * rowGap + 28);
  return { width, height, participants, messages };
});

function diamondPoints(node: { x: number; y: number; width: number; height: number }): string {
  const hw = node.width / 2;
  const hh = node.height / 2;
  return `${node.x},${node.y - hh} ${node.x + hw},${node.y} ${node.x},${node.y + hh} ${node.x - hw},${node.y}`;
}
</script>

<style scoped lang="scss">
.mermaidCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgNode);
  box-shadow: var(--uiSurfaceRim, 0 0 0 0 transparent), var(--uiShadowNode);
}

.mermaidHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
}

.mermaidMeta {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.mermaidBadge {
  padding: 2px var(--uiSpace8);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-weight: 500;
}

.mermaidStats {
  color: var(--uiTextTertiary);
  font-variant-numeric: tabular-nums;
}

.mermaidToggle {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  height: 26px;
  padding: 0 var(--uiSpace10, 10px);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextSecondary);
  font: inherit;
  font-size: var(--uiFontLabel);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiBrandTintStrong);
  }
}

.mermaidViewport {
  overflow-x: auto;
  padding: var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  text-align: center;
}

.mermaidSvg {
  display: inline-block;
  vertical-align: middle;

  .arrowHead {
    fill: var(--uiTextSecondary);
  }

  .edgePath {
    fill: none;
    stroke: var(--uiBorderControl);
    stroke-width: 1.5;

    &.dashed {
      stroke-dasharray: 5 4;
    }

    &.thick {
      stroke: var(--uiBrand);
      stroke-width: 2.2;
    }
  }

  .edgeLabelBg {
    fill: var(--uiBgElevated);
    stroke: var(--uiBorderDefault);
    stroke-width: 1;
  }

  .edgeLabelText {
    fill: var(--uiTextSecondary);
    font-family: var(--uiFontSans);
    font-size: var(--uiFontCaption);
  }

  .nodeBox {
    fill: var(--uiBgElevated);
    stroke: var(--uiBorderControl);
    stroke-width: 1.3;
  }

  .nodeText {
    fill: var(--uiTextPrimary);
    font-family: var(--uiFontSans);
    font-size: var(--uiFontLabel);
    font-weight: 500;
  }

  .seqLifeline {
    stroke: var(--uiBorderDefault);
    stroke-width: 1.2;
    stroke-dasharray: 4 4;
  }

  .seqNoteBox {
    fill: var(--uiWarningTint);
    stroke: var(--uiWarningIcon);
    stroke-width: 1;
  }
}

.mermaidSource {
  margin: 0;
  padding: var(--uiSpace12);
  overflow-x: auto;
  border-radius: var(--uiRadiusSm);
  background: var(--uiTerminalBg, var(--uiFillSubtle));
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontMonoSize, var(--uiFontLabel));
  line-height: var(--uiLineMono, var(--uiLineLabel));
}
</style>

import { computed, getCurrentInstance, inject, readonly, ref, type Component, type Ref } from "vue";
import { useNode as useFlowNode, useVueFlow } from "@vue-flow/core";
import { getCardScale, isTypeCompatible, type NodeData, type NodeHandle } from "./connection";
import { isNodeOutput, type NodeOutputs } from "./values";
import { useNodeEvent } from "./nodeEvent";
import { nodeTools } from "./nodeTools";
import { useNodeFiles } from "./workspaceFiles";
import { useNodeAi } from "./nodeAi";
import { useNodeFfmpeg } from "./nodeFfmpeg";
import { useNodeAsr } from "./nodeAsr";
import { useNodePreviewReady } from "./useNodePreviewReady";
import type { NodeDocumentContext } from "./nodeDocument";

export type NodeOptions<T extends NodeOutputs = NodeOutputs> = {
  label?: string;
  icon?: Component;
  handles?: NodeHandle[];
  outputs?: T;
};

export function useNode<T extends NodeOutputs = NodeOutputs>(options: NodeOptions<T> = {}) {
  const { id, node } = useFlowNode<NodeData>();
  const documentContext = inject<NodeDocumentContext | undefined>("nodeDocument", undefined);
  const getNodeConfig = inject<((nodeType: string) => Record<string, unknown>) | undefined>("nodeConfig", undefined);
  const config = computed(() => readonly(getNodeConfig?.(node.type ?? "") ?? {}));
  const previewReady = useNodePreviewReady();
  const { updateNodeInternals, updateNode } = useVueFlow();
  const defaults = getCurrentInstance()?.type as Pick<NodeOptions, "handles" | "icon"> | undefined;
  const handles = ref<NodeHandle[]>(options.handles ?? structuredClone(defaults?.handles ?? []));
  const savedOutputs = Object.fromEntries(Object.entries(node.data.outputs ?? {}).filter(([handleId, output]) => {
    const handle = handles.value.find(item => item.type === "source" && item.id === handleId);
    const defaultOutput = options.outputs?.[handleId];
    return handle && isNodeOutput(output) && isTypeCompatible(output.dataType, handle.dataType)
      && (!defaultOutput || defaultOutput.dataType === output.dataType);
  }));
  const outputs = ref({ ...options.outputs, ...savedOutputs }) as Ref<T>;
  const nodeProps = computed(() => ({
    previewReady: previewReady.value,
    label: node.data.label ?? options.label,
    icon: options.icon ?? defaults?.icon,
    handles: handles.value,
    outputs: outputs.value,
  }));
  const nodeEvent = useNodeEvent();
  const { getWorkspaceFiles, uploadFile, removeNodeFiles, useFileUrl } = useNodeFiles();

  return {
    id,
    node,
    config,
    previewReady,
    cardScale: computed(() => getCardScale(node)),
    nodeProps,
    handles,
    outputs,
    nodeEvent,
    nodeTools,
    ai: useNodeAi(),
    ffmpeg: useNodeFfmpeg(),
    asr: useNodeAsr(),
    files: {
      getWorkspaceFiles,
      useFileUrl,
      uploadFile: (file: File) => uploadFile(id, file),
      removeNodeFiles: () => removeNodeFiles(id),
    },
    updateNodeInternals: () => {
      if (!documentContext?.targets.has(id)) updateNodeInternals([id]);
    },
    // 按媒体内容宽高比定卡片宽度，卡片边距取实际渲染值。默认尺寸的卡片媒体区高 240×倍率，返回卡片宽度交给节点绑定；
    // 手动缩放过的卡片保留当前高度，直接改写宽度以贴合新内容，返回 undefined。
    fitMediaWidth: (media: HTMLElement, ratio: number, minMediaWidth = 0) => {
      const skeleton = media.closest<HTMLElement>(".nodeSkeleton");
      if (!skeleton || !Number.isFinite(ratio) || ratio <= 0 || documentContext?.targets.has(id)) return undefined;
      const chrome = skeleton.offsetWidth - media.offsetWidth;
      const style = typeof node.style === "object" ? node.style : undefined;
      if (!style?.height) return chrome + Math.max(minMediaWidth, 240 * getCardScale(node) * ratio);
      const width = Math.round(chrome + Math.max(minMediaWidth, media.offsetHeight * ratio));
      if (Math.abs(width - skeleton.offsetWidth) > 1) updateNode(id, { style: { ...style, width: `${width}px` } });
      return undefined;
    },
  };
}

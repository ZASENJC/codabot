import { computed, ref } from "vue";
import { useNode, useVueFlow } from "@vue-flow/core";
import type { NodeData } from "@coda/nodes-scaffold/connection";
import { useNodeEvent } from "@coda/nodes-scaffold/nodeEvent";
import type { NodeInputValue } from "@coda/nodes-scaffold/values";

export function useNodeReferences(handleId = "in") {
  const { id, node } = useNode<NodeData & { referenceOrder?: Record<string, string[]> }>();
  const { removeEdges } = useVueFlow();
  const inputValues = ref<NodeInputValue[]>([]);
  const previews = ref(new Map<string, string>());
  const durations = ref(new Map<string, number>());
  const refList = computed({
    get() {
      const order = new Map(node.data.referenceOrder?.[handleId]?.map((key, index) => [key, index]));
      return [...inputValues.value].sort((a, b) => (order.get(referenceKey(a)) ?? order.size) - (order.get(referenceKey(b)) ?? order.size));
    },
    set(values: NodeInputValue[]) {
      node.data.referenceOrder = { ...node.data.referenceOrder, [handleId]: values.map(referenceKey) };
    },
  });
  const referenceMentions = computed(() => refList.value.flatMap((item, index) =>
    typeof item.dataType === "string" && ["IMAGE", "VIDEO", "AUDIO", "STRING", "FILE"].includes(item.dataType)
      ? [{
          id: referenceKey(item),
          name: `参考 ${index + 1}`,
          value: `{{ref ${index + 1}}}`,
          avatar: previews.value.get(referenceKey(item)) || undefined,
        }]
      : []
  ));

  const videoDuration = computed(() => {
    for (const item of refList.value) {
      if (item.dataType === "VIDEO") {
        const value = durations.value.get(referenceKey(item));
        if (value !== undefined) return value;
      }
    }
    return undefined;
  });

  useNodeEvent().on(`input:${handleId}`, (values) => {
    for (const item of values) {
      if (item.dataType !== "VIDEO") continue;
      const previous = inputValues.value.find(value => referenceKey(value) === referenceKey(item));
      if (previous?.dataType === "VIDEO" && previous.value?.url !== item.value?.url) durations.value.delete(referenceKey(item));
    }
    inputValues.value = values;
    const ids = new Set(values.filter(item => item.dataType === "IMAGE" || item.dataType === "VIDEO").map(referenceKey));
    const videoIds = new Set(values.filter(item => item.dataType === "VIDEO").map(referenceKey));
    for (const key of previews.value.keys()) {
      if (!ids.has(key)) previews.value.delete(key);
    }
    for (const key of durations.value.keys()) {
      if (!videoIds.has(key)) durations.value.delete(key);
    }
  });

  function setReferenceDuration(item: NodeInputValue, seconds: number) {
    if (Number.isFinite(seconds) && seconds > 0) durations.value.set(referenceKey(item), Math.max(1, Math.round(seconds)));
  }

  function setReferencePreview(item: NodeInputValue, url: string) {
    previews.value.set(referenceKey(item), url);
  }

  function removeReference(item: NodeInputValue) {
    removeEdges(edges => edges.filter(edge =>
      edge.target === id && edge.targetHandle === handleId && edge.source === item.source && edge.sourceHandle === item.sourceHandle
    ));
  }

  return { refList, referenceMentions, durations, videoDuration, setReferencePreview, setReferenceDuration, removeReference };
}

function referenceKey(item: NodeInputValue) {
  return encodeURIComponent(JSON.stringify([item.source, item.sourceHandle]));
}

import { clientApi } from "@coda/contracts/clientApi";
import { computed, ref, type Ref } from "vue";
import { toast } from "@/components/ui/toast";
import { readNodeModelId } from "@coda/nodes-scaffold/nodeAi";
import type { AgentContext } from "@coda/contracts/agent/types";
import { modelChoices, resolveModelChoice } from "@/stores/settings";
import { mobileConnection } from "@/lib/mobile";
import { botRequest, errorMessage, rememberBotModel, type BotModelPick } from "@/components/bot/botState";
import { useAgentScope } from "../scope";
import type { AgentConversation } from "../types";

export default function useConversationModel(
  props: { initialSession: AgentConversation | null; sessionFile?: string },
  contextUsage: Ref<AgentContext | undefined>,
  onSaved: (modelId: string) => void,
) {
  const scope = useAgentScope();
  const selectedModel = ref(props.initialSession?.providerId && props.initialSession.modelId
    ? JSON.stringify([props.initialSession.providerId, props.initialSession.modelId]) : "");
  const reasoningEffort = ref(props.initialSession?.thinkingLevel ?? "");
  const contextLimit = ref(props.initialSession?.contextWindow);
  const outputLimit = ref(props.initialSession?.maxOutputTokens);
  const selectedModelChoice = computed(() => resolveModelChoice(readNodeModelId(selectedModel.value), modelChoices.value));
  const contextWindow = computed(() => contextLimit.value ?? selectedModelChoice.value?.contextWindow ?? contextUsage.value?.contextWindow ?? 262144);
  const modelSaving = ref(false);
  let saved: BotModelPick = {
    modelId: selectedModel.value, thinkingLevel: reasoningEffort.value,
    contextWindow: contextLimit.value, maxOutputTokens: outputLimit.value,
  };
  let saveQueue = Promise.resolve();
  let revision = 0;

  function saveModel(pick: BotModelPick) {
    if (scope.kind !== "bot") return;
    // 配对设备只改自己的本轮选择；同账号接力与本机才保存主人的卡片配置。
    if (mobileConnection.value.mode === "remote" && mobileConnection.value.kind === "direct") return;
    const file = props.sessionFile;
    const current = ++revision;
    modelSaving.value = true;
    // 每次手选保存完整快照并串行提交，快速切换也不会被先发后到的旧请求覆盖。
    saveQueue = saveQueue.then(async () => {
      try {
        if (!file) throw new Error("会话尚未创建，请重新打开后选择模型");
        await botRequest("post", clientApi.botModelSave.path, { file, ...pick, thinkingLevel: pick.thinkingLevel || undefined });
        saved = { ...pick };
        onSaved(pick.modelId);
        rememberBotModel({ modelId: pick.modelId, thinkingLevel: pick.thinkingLevel });
      } catch (error) {
        if (current === revision) {
          selectedModel.value = saved.modelId;
          reasoningEffort.value = saved.thinkingLevel;
          contextLimit.value = saved.contextWindow;
          outputLimit.value = saved.maxOutputTokens;
          toast.error(`模型配置未保存：${errorMessage(error, "请稍后重新选择")}`);
        }
      } finally {
        if (current === revision) {
          modelSaving.value = false;
        }
      }
    });
  }

  return { selectedModel, reasoningEffort, contextLimit, outputLimit, selectedModelChoice, contextWindow, modelSaving, saveModel };
}

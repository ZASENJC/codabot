import { join } from "node:path";
import { createAgentSession, DefaultResourceLoader, SettingsManager, type AgentSession } from "@earendil-works/pi-coding-agent";
import type { HostAgentSession, HostHistory, HostHistoryMessage, HostModelBinding, HostPromptContext, HostToolDefinition } from "@coda/agent-kernel";
import type { loadAgentSkills } from "@/agent/skills";
import { createCodaExtension } from "./extension";
import { unwrapHistory } from "./history";
import { unwrapPiModel } from "./model";
import { configurePiRequests } from "./requests";
import { toPiToolDefinition } from "./fileTools";

export type SessionOptions = {
  clientId?: string;
  localOwner?: boolean;
  question?: import("@coda/tools-scaffold/runtime").QuestionContext;
  onFallback?: (reason: string) => void;
  cwd: string;
  history: HostHistory;
  binding: HostModelBinding;
  tools: HostToolDefinition[];
  resources: HostPromptContext & { skills?: () => ReturnType<typeof loadAgentSkills> };
  signal?: AbortSignal;
  compaction?: false;
  steerAll?: boolean;
  stopAfterTurn?: () => boolean;
  requestActivity?: { begin(signal?: AbortSignal): Promise<void>; end(): void };
};

function configureTurn(session: AgentSession, { steerAll, stopAfterTurn, requestActivity, compaction }: SessionOptions) {
  if (steerAll) session.agent.steeringMode = "all";
  if (stopAfterTurn) {
    const previous = session.agent.finishTurn;
    session.agent.finishTurn = async (turn, signal) => {
      const decision = await previous?.(turn, signal);
      return stopAfterTurn() ? { action: "end" } : decision ?? undefined;
    };
  }
  if (compaction === false && !requestActivity) return;
  const streamFunction = session.agent.streamFunction;
  session.agent.streamFunction = async (...args) => {
    const compacting = session.isCompacting;
    if (requestActivity) await requestActivity.begin();
    try {
      const stream = await streamFunction(...args);
      if (compacting) {
        const response = await stream.result();
        if (response.stopReason === "stop" && !response.content.some(part => part.type === "text" && part.text.trim())) {
          throw new Error("模型返回了空摘要，已保留原上下文");
        }
      }
      if (requestActivity) void stream.result().then(requestActivity.end, requestActivity.end);
      return stream;
    } catch (error) { requestActivity?.end(); throw error; }
  };
}

export function projectedMessages(history: HostHistory): HostHistoryMessage[] {
  return unwrapHistory(history).buildSessionContext().messages;
}

export async function createPiSession(options: SessionOptions): Promise<HostAgentSession> {
  const { cwd, history, binding, resources, tools } = options;
  const agentDir = join(cwd, ".agent");
  const settingsManager = SettingsManager.inMemory({ retry: { enabled: false, provider: { maxRetries: 0 } },
    ...(options.compaction === false ? { compaction: { enabled: false } } : {}),
  });
  const resourceLoader = new DefaultResourceLoader({
    cwd, agentDir, settingsManager,
    noExtensions: true, noSkills: true, noPromptTemplates: true, noThemes: true, noContextFiles: true,
    ...(resources.skills ? { agentsFilesOverride: () => ({ agentsFiles: [] }), skillsOverride: resources.skills } : {}),
    systemPrompt: "", systemPromptOverride: resources.systemPrompt, appendSystemPrompt: [],
    extensionFactories: [createCodaExtension(resources)],
  });
  await resourceLoader.reload();
  const model = await unwrapPiModel(binding);
  options.signal?.throwIfAborted();
  const { session } = await createAgentSession({ cwd, agentDir, settingsManager, resourceLoader,
    ...model, sessionManager: unwrapHistory(history),
    tools: tools.map(tool => tool.name), customTools: tools.map(toPiToolDefinition),
  });
  configurePiRequests(session);
  configureTurn(session, options);
  return {
    get contextWindow() { return session.model?.contextWindow; },
    get lastAssistant() { return session.messages.findLast(message => message.role === "assistant"); },
    get streamingMessage() { return session.agent.state.streamingMessage; },
    subscribe(listener) {
      return session.subscribe(event => {
        switch (event.type) {
          case "message_start": case "message_end": case "message_update":
          case "tool_execution_start": case "tool_execution_end": case "tool_execution_update":
          case "compaction_start": case "compaction_end": listener(event);
        }
      });
    },
    prompt: (text, options) => session.prompt(text, options),
    async steer(text) { await session.steer(text); },
    hasQueuedCustomMessage: type => session.agent.peekQueuedMessages().some(message => message.role === "custom" && message.customType === type),
    sendCustomMessage: (message, options) => session.sendCustomMessage(message, options),
    getSteeringMessages: () => session.getSteeringMessages(),
    clearQueue: () => session.clearQueue(),
    refreshContext: () => session.refreshContext(),
    setActiveTools: names => session.setActiveToolsByName(names),
    reloadResources: () => resourceLoader.reload(),
    setKeepRecentTokens: keepRecentTokens => settingsManager.applyOverrides({ compaction: { keepRecentTokens } }),
    transformMessages(transform) {
      const previous = session.agent.transformContext;
      session.agent.transformContext = async (messages, signal) => {
        const projected: HostHistoryMessage[] = previous ? await previous(messages, signal) : messages;
        return transform(projected) as typeof messages;
      };
    },
    transformPayload(transform) {
      const previous = session.agent.onPayload;
      session.agent.onPayload = async (payload, model) => transform(await previous?.(payload, model) ?? payload, model.api);
    },
    compact: () => session.compact(), abort: () => session.abort(),
    abortCompaction: () => session.abortCompaction(), dispose: () => session.dispose(),
  };
}

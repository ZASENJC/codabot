import { z } from "zod";

// C4 的 client.channel 管理原生请求去向。会话内部权限还要按已验签的具体操作判定。
export const relayActions = {
  projects: "observe", kernels: "observe", list: "observe", sessions: "observe", snapshot: "observe", events: "observe",
  gitStatus: "observe", gitDiff: "observe", commands: "observe", hosts: "observe", terminals: "observe", history: "observe", conversation: "observe",
  create: "device", discard: "device", connect: "device", open: "device", take: "device",
  rename: "device", archive: "device", remove: "device", fork: "device", login: "device",
  heartbeat: "holder", release: "holder", prompt: "holder", cancel: "holder", model: "holder", config: "holder",
  answer: "holder", elicit: "holder", input: "holder", resize: "holder", codex: "holder",
} as const;
export type HarnessRelayAction = keyof typeof relayActions;

const clientModule = z.strictObject({
  id: z.string(), installed: z.boolean(), enabled: z.boolean(),
}).meta({ id: "ClientModule" });
const clientCapabilities = z.strictObject({
  modules: z.array(clientModule), nativeRelay: z.boolean(),
  // Harness 接力协议版本：2 起支持工程会话一览、新建预建与通用配置（docs/harnessRelayDirectDesign.md）。
  harnessRelay: z.int().optional(),
}).meta({ id: "ClientCapabilities" });
const relayPair = z.strictObject({
  status: z.string(), code: z.string().optional(), ticket: z.string().optional(),
}).meta({ id: "RelayPair" });
const workspaceTodoChange = z.strictObject({
  workspaceId: z.string(), id: z.string().optional(), expectedRevision: z.int().optional(),
  spaceId: z.string().optional(), title: z.string().optional(), bodyMd: z.string().optional(), status: z.string().optional(),
}).meta({ id: "WorkspaceTodoChange" });
const clientSession = z.strictObject({
  directory: z.string(), sessionFile: z.string(),
}).meta({ id: "ClientSession" });
const clientLease = z.strictObject({
  directory: z.string(), clientId: z.string(), force: z.boolean().optional(),
}).meta({ id: "ClientLease" });
const clientReadState = z.strictObject({
  read: z.boolean().optional(), bookmarked: z.boolean().optional(), readLater: z.boolean().optional(),
  dismissed: z.boolean().optional(), userNote: z.string().nullable().optional(),
}).meta({ id: "ClientReadState" });
const clientModel = z.object({
  modelId: z.string(), label: z.string(), providerLabel: z.string(), customProviderId: z.string().optional(),
  reasoningLevels: z.array(z.string()).optional(),
}).meta({ id: "ClientModel" });

// 仅本机账号设置展示。旧版只有归属摘要，无法提供渠道和用户名提示。
const clientBotOwnership = z.strictObject({
  matches: z.boolean(), tenant: z.string().optional(), usernameHint: z.string().optional(),
}).meta({ id: "ClientBotOwnership" });
const clientBotSpace = z.strictObject({
  independent: z.boolean(), pending: z.boolean(), revision: z.string(),
}).meta({ id: "ClientBotSpace" });
const clientBotSpaceChange = z.strictObject({
  revision: z.string(),
}).meta({ id: "ClientBotSpaceChange" });
const clientLoginProgress = z.object({
  state: z.string(), completing: z.boolean().optional(), message: z.string().optional(),
  botOwnership: clientBotOwnership.optional(), botSpace: clientBotSpace.optional(),
}).meta({ id: "ClientLoginProgress" });

const clientBotRevision = z.strictObject({
  file: z.string(), revision: z.string(),
}).meta({ id: "ClientBotRevision" });

const clientBotSync = z.strictObject({
  changed: z.int(), pending: z.int(), total: z.int(), conflicts: z.int(),
  changedKeys: z.array(z.string()), pendingKeys: z.array(z.string()), missingAttachments: z.int().optional(),
}).meta({ id: "ClientBotSync" });
const clientKernelAccess = z.strictObject({
  kernel: z.string(), detected: z.boolean(), remembered: z.boolean(), devices: z.int(), revision: z.string(),
}).meta({ id: "ClientKernelAccess" });
const clientKernelQuery = z.strictObject({
  sessionFile: z.string(), localKernel: z.string(), kernelModel: z.string().optional(),
}).meta({ id: "ClientKernelQuery" });
const clientKernelChoice = z.strictObject({
  key: z.string(), name: z.string(), image: z.boolean().optional(), audio: z.boolean().optional(),
}).meta({ id: "ClientKernelChoice" });
const clientKernelModel = clientKernelChoice.extend({
  levels: z.array(clientKernelChoice).optional(),
}).meta({ id: "ClientKernelModel" });
const clientKernelCatalog = z.strictObject({
  kernel: z.string(), models: z.array(clientKernelModel), efforts: z.array(clientKernelChoice),
  model: z.string().optional(), effort: z.string().optional(),
}).meta({ id: "ClientKernelCatalog" });

const providerProbe = z.strictObject({
  baseUrl: z.string(), protocol: z.string(), id: z.string().optional(), apiKey: z.string().optional(),
  clearApiKey: z.boolean().optional(), modelId: z.string().optional(), modelType: z.string().optional(),
}).meta({ id: "ProviderProbe" });
const providerTestResult = z.strictObject({
  ok: z.boolean(), latencyMs: z.int(), mode: z.string(), detail: z.string(),
}).meta({ id: "ProviderTestResult" });
const clientReleaseNotes = z.strictObject({
  version: z.string(), content: z.string(),
}).meta({ id: "ClientReleaseNotes" });

const harnessDevice = z.strictObject({
  name: z.string(), key: z.string(),
}).meta({ id: "HarnessDevice" });
const harnessPairRequest = z.strictObject({
  name: z.string(), id: z.string(), code: z.string(),
}).meta({ id: "HarnessPairRequest" });
const harnessHandback = z.strictObject({
  title: z.string(), key: z.string(), epoch: z.string(),
}).meta({ id: "HarnessHandback" });
const harnessRelayState = z.strictObject({
  devices: z.array(harnessDevice), pending: z.array(harnessPairRequest), controls: z.array(harnessHandback),
}).meta({ id: "HarnessRelayState" });
const harnessPairInput = z.strictObject({
  name: z.string(),
}).meta({ id: "HarnessPairInput" });
const harnessTerminalInput = z.strictObject({
  inputSeq: z.int(), origin: z.string(), encoding: z.string(), data: z.string(),
}).meta({ id: "HarnessTerminalInput" });
const harnessTerminalSize = z.strictObject({
  cols: z.int(), rows: z.int(),
}).meta({ id: "HarnessTerminalSize" });
const harnessSessionAddress = z.strictObject({
  vendor: z.string(), directory: z.string(), sessionId: z.string(),
}).meta({ id: "HarnessSessionAddress" });
const workspaceDocumentSave = z.strictObject({
  workspaceId: z.string(), docId: z.string(), expectedRevision: z.int(), contentMd: z.string().optional(),
}).meta({ id: "WorkspaceDocumentSave" });
const scienceSeat = z.strictObject({
  seatId: z.string(), roleName: z.string(), modelId: z.string(), thinkingLevel: z.string().optional(),
}).meta({ id: "ScienceSeat" });
const newsCompanion = z.strictObject({
  modelId: z.string(), kind: z.string(), tone: z.string(),
}).meta({ id: "NewsCompanion" });

export const clientSchemas = {
  clientBotOwnership, clientBotSpace, clientBotSpaceChange, clientLoginProgress, clientBotRevision, clientBotSync, clientKernelAccess, clientKernelQuery, clientKernelChoice, clientKernelModel, clientKernelCatalog,
  providerProbe, providerTestResult, clientReleaseNotes, harnessDevice, harnessPairRequest, harnessHandback, harnessRelayState, harnessPairInput,
  harnessTerminalInput, harnessTerminalSize, harnessSessionAddress, workspaceDocumentSave, scienceSeat, newsCompanion,
  clientCapabilities, clientModule, relayPair, workspaceTodoChange, clientSession, clientLease, clientReadState, clientModel,
};
export type ProviderProbe = z.infer<typeof providerProbe>;
export type ProviderTestResult = z.infer<typeof providerTestResult>;
export type ClientReleaseNotes = z.infer<typeof clientReleaseNotes>;
export type HarnessDevice = z.infer<typeof harnessDevice>;
export type HarnessPairRequest = z.infer<typeof harnessPairRequest>;
export type HarnessHandback = z.infer<typeof harnessHandback>;
export type HarnessRelayState = z.infer<typeof harnessRelayState>;
export type HarnessPairInput = z.infer<typeof harnessPairInput>;
export type HarnessTerminalInput = z.infer<typeof harnessTerminalInput>;
export type HarnessTerminalSize = z.infer<typeof harnessTerminalSize>;
export type HarnessSessionAddress = z.infer<typeof harnessSessionAddress>;
export type WorkspaceDocumentSave = z.infer<typeof workspaceDocumentSave>;
export type ScienceSeat = z.infer<typeof scienceSeat>;
export type NewsCompanion = z.infer<typeof newsCompanion>;
export type ClientCapabilities = z.infer<typeof clientCapabilities>;
export type RelayPair = z.infer<typeof relayPair>;
export type WorkspaceTodoChange = z.infer<typeof workspaceTodoChange>;
export type ClientSession = z.infer<typeof clientSession>;
export type ClientLease = z.infer<typeof clientLease>;
export type ClientReadState = z.infer<typeof clientReadState>;
export type ClientModel = z.infer<typeof clientModel>;
export type ClientBotOwnership = z.infer<typeof clientBotOwnership>;
export type ClientBotSpace = z.infer<typeof clientBotSpace>;
export type ClientBotSpaceChange = z.infer<typeof clientBotSpaceChange>;
export type ClientLoginProgress = z.infer<typeof clientLoginProgress>;
export type ClientBotRevision = z.infer<typeof clientBotRevision>;
export type ClientBotSync = z.infer<typeof clientBotSync>;
export type ClientKernelAccess = z.infer<typeof clientKernelAccess>;
export type ClientKernelQuery = z.infer<typeof clientKernelQuery>;
export type ClientKernelChoice = z.infer<typeof clientKernelChoice>;
export type ClientKernelModel = z.infer<typeof clientKernelModel>;
export type ClientKernelCatalog = z.infer<typeof clientKernelCatalog>;

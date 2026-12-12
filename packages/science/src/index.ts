// Coda for Science 公开入口：宿主先 installScience(host)，再异步加载根页面 scienceApp.vue；内部文件只经本入口暴露，不开放深层路径。
export { installScience, scienceHostVersion, tryUseScienceHost, useScienceHost } from "./host";
export type {
  ScienceConfirmDialog,
  ScienceConfirmOptions,
  ScienceHost,
  ScienceHostCapabilities,
  ScienceHostComponents,
  ScienceModelOption,
  ScienceToast,
  ScienceToastInput,
} from "./host";
export type {
  ApiEnvelope,
  CreateScienceProjectRequest,
  FigureDetail,
  FigureIntegrityDetail,
  FigureIntegrityStatus,
  FigureVersionRecord,
  ImportLiteratureRequest,
  LiteratureFeedRequest,
  LiteratureFeedResponse,
  LiteratureSearchRequest,
  OcrStreamEvent,
  PaperParseStatus,
  PeerVoteItem,
  PinnedReference,
  PublicLiteratureItem,
  RoundtableFollowUpItem,
  RoundtableIterationTurn,
  RoundtableModeratorConfig,
  RoundtableModeratorState,
  RoundtableOpeningMode,
  RoundtableSeatConfig,
  RoundtableSeatMeta,
  RoundtableSeatStage,
  RoundtableSeatState,
  RoundtableStage,
  RoundtableSteerItem,
  RoundtableStreamEvent,
  RoundtableTurnData,
  RoundtableVote,
  RoundtableWorkflowConfig,
  SaveKnowledgeCardRequest,
  ScienceChatMessage,
  ScienceChatStreamEvent,
  ScienceFigureSummary,
  ScienceMarkdownItem,
  SciencePaper,
  SciencePaperOcrProgress,
  ScienceProjectSummary,
  ScienceSessionSummary,
  ScienceToolCall,
  ScienceWorkspaceTree,
  TopicRadarConfig,
  ZoteroCollection,
  ZoteroItem,
  ZoteroStatus,
} from "./api";
export type { DiffLine, LiteratureSource, RoundtablePreset, RoundtableSeatTemplate } from "./presets";

export const loadSciencePage = () => import("./scienceApp.vue");

// 向桌面宿主提供 TipTap 3 模块供应函数，供未安装 Work 时 `@coda/doc-editors/word` 仍可按需启动。
export async function loadDocTiptap() {
  const [core, vue3, starterKit, table, highlight, list, subscript, superscript] = await Promise.all([
    import("@tiptap/core"),
    import("@tiptap/vue-3"),
    import("@tiptap/starter-kit"),
    import("@tiptap/extension-table"),
    import("@tiptap/extension-highlight"),
    import("@tiptap/extension-list"),
    import("@tiptap/extension-subscript"),
    import("@tiptap/extension-superscript"),
  ]);
  return { core, vue3, starterKit, table, highlight, list, subscript, superscript };
}

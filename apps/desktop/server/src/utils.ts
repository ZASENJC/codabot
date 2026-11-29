import * as assets from "@/utils/assets";
import * as browser from "@/utils/browser";
import * as singleAgent from "@/utils/singleAgent";
import * as desktop from "@/utils/desktop";
import * as ffmpeg from "@/utils/ffmpeg";
import * as pluginInstall from "@/utils/plugins/install";
import conf, { cleanNodeMenuSettings, isWorkbenchEnabled, pruneNodeMenuSettings, removeLegacySettings } from "@/utils/conf";
import * as ai from "@/utils/ai";
import * as plugins from "@/utils/plugins/tools";
import * as builtinPlugins from "@/utils/plugins/builtins";
import * as nodePlugins from "@/utils/plugins/nodes";
import * as extPlugins from "@/utils/plugins/ext";
import * as agent from "@/agent";
import * as canvas from "@/agent/bridge/canvas";
import * as question from "@/agent/bridge/question";
import * as workspace from "@/utils/workspace";
import * as workspaceFile from "@/utils/workspace/files";
import * as workspaceDownload from "@/utils/workspace/download";
import * as workspaceProjects from "@/utils/workspace/projects";
import { convertKnownHistories } from "@/utils/workspace/convertHistories";
import * as workspaceLease from "@/utils/workspace/lease";
import * as cloudRelay from "@/utils/mobileLink/cloudRelay";
import * as chatImages from "@/utils/workspace/chatImages";
import * as skillFile from "@/utils/skills/files";
import * as mcpControl from "@/utils/mcp/control";
import * as mcpOperations from "@/utils/mcp/operations";
import * as mcpRuntime from "@/utils/mcp/runtime";
import * as mcpServers from "@/utils/mcp/servers";
import * as mcpDxt from "@/utils/mcp/dxt";
import * as mobileLink from "@/utils/mobileLink";
import * as teams from "@/utils/teams";
import * as a2aSettings from "@/agent/a2a/settings";
import * as personalization from "@/utils/personalization";
import * as memoryStore from "@/utils/memoryStore";
import * as mentionFiles from "@/agent/mentionFiles";
import * as desktopAccount from "@/utils/desktop/account";
import * as desktopAccountAvatar from "@/utils/desktop/accountAvatar";
import * as desktopAi from "@/utils/desktop/ai";
import * as desktopMusic from "@/utils/desktop/music";
import * as desktopProviders from "@/utils/desktop/providers";
import * as netease from "@/utils/music/netease";
import * as lyricsAssets from "@/utils/music/lyricsAssets";
import * as musicConfig from "@/utils/music/config";
import * as modules from "@/utils/modules";
import * as bot from "@/utils/bot";
import * as workbench from "@/utils/workbench";
import * as audioTranscription from "@/utils/audioTranscription";
import * as usage from "@/utils/usage";

export default {
  assets,
  browser,
  singleAgent,
  desktop,
  ffmpeg,
  pluginInstall,
  conf,
  cleanNodeMenuSettings,
  isWorkbenchEnabled,
  pruneNodeMenuSettings,
  removeLegacySettings,
  ai,
  plugins,
  builtinPlugins,
  nodePlugins,
  extPlugins,
  agent,
  canvas,
  question,
  workspace,
  workspaceFile,
  workspaceDownload,
  workspaceProjects,
  convertKnownHistories,
  workspaceLease,
  cloudRelay,
  chatImages,
  skillFile,
  mcpControl,
  mcpOperations,
  mcpRuntime,
  mcpServers,
  mcpDxt,
  mobileLink,
  teams,
  a2aSettings,
  personalization,
  memoryStore,
  mentionFiles,
  desktopAccount,
  desktopAccountAvatar,
  desktopAi,
  desktopMusic,
  desktopProviders,
  netease,
  lyricsAssets,
  musicConfig,
  modules,
  bot,
  workbench,
  audioTranscription,
  usage,
};

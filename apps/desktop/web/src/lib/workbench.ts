import { isNavigationFailure, NavigationFailureType } from "vue-router";
import type { WorkbenchHost } from "@coda/workbench";
import router from "@/router";
import qrCode from "@/components/qrCode.vue";
import userMenu from "@/components/bot/userMenu.vue";
import workMark from "@/components/bot/workMark.vue";
import settingsPanel from "@/components/settings/index.vue";
import agent from "@/components/agent/index.vue";
import mentionThumbnail from "@/components/agent/mentionThumbnail.vue";
import workspacePicker from "@/components/workspacePicker.vue";
import actionButton from "@/components/ui/actionButton.vue";
import imageEditor from "@/components/ui/imageEditor/index.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { useWorkspaceStore } from "@/stores/workspace";
import { changeTheme, darkTheme, effectiveCloudSite, generalSettings, modelChoices, saveSettings, settings, settingsStorage } from "@/stores/settings";
import { prepareCloudProject } from "@/lib/cloudClient";
import { hostCapabilities, isWeb } from "@/lib/host";
import { appProduct } from "@/lib/appProduct";
import { isCloudRelay, isDesktop, isMobile, isRemoteConnection, isWindowsWindow } from "@/lib/platform";
import { requireLogin, sessionUser } from "@/lib/webSession";
import { touchInput } from "@/lib/viewport";
import { paneContext, paneNarrowScreen } from "@/lib/paneContext";
import { appMode, pendingCfDeployPrompt, pendingWorkspaceId } from "@/lib/appMode";
import { useMenuCommand } from "@/lib/menuCommand";
import anonymousData from "@/lib/anonymousData";
import { createEasedFollow } from "@/lib/easedFollow";
import { readClipboardFiles, readClipboardText, writeClipboardImage, writeClipboardText } from "@/lib/clipboard";
import { onFileDrop } from "@/lib/fileDrop";
import saveFile from "@/lib/saveFile";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { registerWorkspaceControl, waitForControlValue } from "@/lib/mcpControl";
import { leaveWorkspace, registerCollabLeaveGuard, workPageStaysInBackground } from "@/lib/modeRoute";
import { ensureDocEditors, registerDocTiptapLoader } from "@/lib/docHost";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadWorkbenchModule } from "@/lib/workbenchSource";
import { workbenchAi } from "@/lib/workbenchAi";

async function startCfDeployGuide(options?: { workspaceName?: string }): Promise<"bot" | "floatingAgent"> {
  if (appProduct === "work") return "floatingAgent";
  const prompt = { workspaceName: options?.workspaceName };
  pendingCfDeployPrompt.value = prompt;
  const failure = await router.push("/coda");
  if (isNavigationFailure(failure) && !isNavigationFailure(failure, NavigationFailureType.duplicated)) {
    if (pendingCfDeployPrompt.value === prompt) pendingCfDeployPrompt.value = undefined;
  }
  return "bot";
}

// Work 的前端（首页、画布工作台与协作空间，@coda/workbench）只经这里接入：宿主把共享能力交给它，路由与设置只经 loadWorkbench() 取用它的公开入口。
function createWorkbenchHost(): WorkbenchHost {
  return {
    useWorkspaceFiles,
    workspace: useWorkspaceStore(),
    settings, saveSettings, settingsStorage, generalSettings, modelChoices, effectiveCloudSite, prepareCloudProject,
    ai: workbenchAi, darkTheme, changeTheme,
    hostCapabilities, isWeb, isMobile, isDesktop, isWindowsWindow, isCloudRelay, isRemoteConnection,
    isStandaloneWorkApp: appProduct === "work",
    narrowScreen: paneNarrowScreen("work"), pane: paneContext("work"), touchInput, appMode, useMenuCommand, anonymousData,
    requireLogin, sessionUser,
    toast, confirmDialog, createEasedFollow,
    readClipboardFiles, readClipboardText, writeClipboardImage, writeClipboardText, saveFile, onFileDrop,
    acquireLease, releaseLease, registerWorkspaceControl, waitForControlValue,
    // 切到其他一级入口时 Work 页面留在后台（画布只在 Coda 或 Harness）；关闭工作台或画布、协作空间显示时照常走离开守卫。
    staysInBackground: workPageStaysInBackground,
    leaveWorkspace,
    exitProject: () => router.push("/work"),
    pendingWorkspaceId,
    startCfDeployGuide,
    registerCollabLeaveGuard,
    components: {
      qrCode, userMenu, settings: settingsPanel, agent, mentionThumbnail, workspacePicker, workMark,
      actionButton, dropdownMenu, dropdownItem, imageEditor, spinnerIcon,
    },
  };
}

let host: WorkbenchHost | undefined;

export async function loadWorkbench() {
  await Promise.all([
    ensureElementPlus(),
    isWeb ? Promise.resolve() : ensureDocEditors().catch(() => undefined),
  ]);
  const workbench = await loadWorkbenchModule();
  workbench.installWorkbench(host ??= createWorkbenchHost());
  if (!isWeb && typeof workbench.loadDocTiptap === "function") {
    registerDocTiptapLoader(() => workbench.loadDocTiptap(), { prefer: true });
  }
  return workbench;
}

import { computed } from "vue";
import type { WorkbenchHost } from "@coda/workbench";
import router from "@/router";
import qrCode from "@/components/qrCode.vue";
import userMenu from "@/components/bot/userMenu.vue";
import workMark from "@/components/bot/workMark.vue";
import settingsPanel from "@/components/settings/index.vue";
import accountPanel from "@/components/settings/panels/account.vue";
import agent from "@/components/agent/index.vue";
import mentionThumbnail from "@/components/agent/mentionThumbnail.vue";
import { agentScopeKey } from "@/components/agent/scope";
import messageMarkdown from "@/components/messageMarkdown.vue";
import workspacePicker from "@/components/workspacePicker.vue";
import bg from "@/pages/hello/bg.vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { useWorkspaceStore } from "@/stores/workspace";
import { changeTheme, darkTheme, effectiveCloudSite, generalSettings, modelChoices, refreshAiModels, saveSettings, settings, settingsStorage } from "@/stores/settings";
import { isStaleAccountError, peekDesktopAccount, prepareCloudProject, readAccount, selectedSite, selectSite } from "@/lib/cloudClient";
import { hostCapabilities, isWeb } from "@/lib/host";
import { hasInsetTitlebar, isCloudRelay, isDesktop, isMobile, isRemoteConnection, isWindowsWindow } from "@/lib/platform";
import { forgetLocalDirectory, localDirectorySupported } from "@/lib/localDirectory";
import { requireLogin, sessionUser } from "@/lib/webSession";
import { narrowScreen, touchInput } from "@/lib/viewport";
import { appMode, harnessAvailable, workbenchAvailable } from "@/lib/appMode";
import { useMenuCommand } from "@/lib/menuCommand";
import anonymousData from "@/lib/anonymousData";
import { createEasedFollow } from "@/lib/easedFollow";
import { readClipboardFiles, readClipboardText, writeClipboardImage, writeClipboardText } from "@/lib/clipboard";
import saveFile from "@/lib/saveFile";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { mcpEnabled, registerWorkspaceControl, setMcpEnabled, waitForControlValue } from "@/lib/mcpControl";
import { leaveWorkspace } from "@/lib/modeRoute";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadWorkbenchModule } from "@/lib/workbenchSource";
import { workbenchAi } from "@/lib/workbenchAi";

// 首次分屏选模式已移除，保留只读 true 兼容已发布的 v4 工作台签名包，下一次升 workbenchHostVersion 时移除。
const modeChosen = computed(() => true);

// Work 的前端（首页、独立模块页与工作台，@coda/workbench）只经这里接入：宿主把共享能力交给它，路由与设置只经 loadWorkbench() 取用它的公开入口。
function createWorkbenchHost(): WorkbenchHost {
  return {
    useWorkspaceFiles,
    workspace: useWorkspaceStore(),
    settings, saveSettings, settingsStorage, generalSettings, modelChoices, effectiveCloudSite, prepareCloudProject,
    ai: workbenchAi, darkTheme, changeTheme,
    hostCapabilities, isWeb, isMobile, isDesktop, isWindowsWindow, isCloudRelay, isRemoteConnection, hasInsetTitlebar, localDirectorySupported,
    narrowScreen, touchInput, appMode, harnessAvailable, modeChosen, useMenuCommand, anonymousData,
    requireLogin, sessionUser, forgetLocalDirectory,
    peekDesktopAccount, readAccount, isStaleAccountError, selectedSite, selectSite, refreshAiModels,
    toast, confirmDialog, createEasedFollow,
    readClipboardFiles, readClipboardText, writeClipboardImage, writeClipboardText, saveFile,
    acquireLease, releaseLease, mcpEnabled, setMcpEnabled, registerWorkspaceControl, waitForControlValue, agentScopeKey,
    // 关闭工作台时离开工作台照常保存并释放占用，不留在后台。
    staysInBackground: to => to.path === "/coda" && hostCapabilities.agent && workbenchAvailable.value,
    leaveWorkspace,
    exitProject: () => router.push("/home"),
    components: {
      qrCode, userMenu, settings: settingsPanel, accountPanel, agent, mentionThumbnail, messageMarkdown, workspacePicker, workMark, bg,
      actionButton, modalDialog, dropdownMenu, dropdownItem, selectBox, selectGroup, selectOption, textInput,
    },
  };
}

let host: WorkbenchHost | undefined;

export async function loadWorkbench() {
  await ensureElementPlus();
  const workbench = await loadWorkbenchModule();
  workbench.installWorkbench(host ??= createWorkbenchHost());
  return workbench;
}

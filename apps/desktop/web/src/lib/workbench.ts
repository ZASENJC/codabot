import { defineAsyncComponent } from "vue";
import type { WorkbenchHost } from "@coda/workbench";
import router from "@/router";
import qrCode from "@/components/qrCode.vue";
import userMenu from "@/components/bot/userMenu.vue";
import settingsPanel from "@/components/settings/index.vue";
import agent from "@/components/agent/index.vue";
import mentionThumbnail from "@/components/agent/mentionThumbnail.vue";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { useWorkspaceStore } from "@/stores/workspace";
import { changeTheme, darkTheme, effectiveCloudSite, generalSettings, modelChoices, saveSettings, settings, settingsStorage } from "@/stores/settings";
import { prepareCloudProject } from "@/lib/cloudClient";
import { hostCapabilities, isWeb } from "@/lib/host";
import { isDesktop, isMobile, isWindowsWindow } from "@/lib/platform";
import { narrowScreen, touchInput } from "@/lib/viewport";
import { appMode, workbenchAvailable } from "@/lib/appMode";
import { useMenuCommand } from "@/lib/menuCommand";
import anonymousData from "@/lib/anonymousData";
import { readClipboardFiles, readClipboardText, writeClipboardImage, writeClipboardText } from "@/lib/clipboard";
import saveFile from "@/lib/saveFile";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { mcpEnabled, registerWorkspaceControl, setMcpEnabled, waitForControlValue } from "@/lib/mcpControl";
import { isBuiltinHarness, selectedHarness } from "@/lib/codaWork";
import { leaveWorkspace } from "@/lib/modeRoute";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadWorkbenchModule } from "@/lib/workbenchSource";
import { legacyNodeAi, workbenchAi } from "@/lib/workbenchAi";

// 工作台（@coda/workbench）只经这里接入：宿主把共享能力交给它，路由、首页与设置只经 loadWorkbench() 取用它的公开入口。
function createWorkbenchHost(): WorkbenchHost {
  return {
    useWorkspaceFiles,
    workspace: useWorkspaceStore(),
    settings, saveSettings, settingsStorage, generalSettings, modelChoices, effectiveCloudSite, prepareCloudProject,
    ai: workbenchAi, legacyNodeAi, darkTheme, changeTheme,
    hostCapabilities, isWeb, isMobile, isDesktop, isWindowsWindow, narrowScreen, touchInput, appMode, useMenuCommand, anonymousData,
    readClipboardFiles, readClipboardText, writeClipboardImage, writeClipboardText, saveFile,
    acquireLease, releaseLease, mcpEnabled, setMcpEnabled, registerWorkspaceControl, waitForControlValue, isBuiltinHarness, selectedHarness,
    // 关闭工作台时离开工作台照常保存并释放占用，不留在后台。
    staysInBackground: to => to.path === "/coda" && hostCapabilities.agent && workbenchAvailable.value,
    leaveWorkspace,
    exitProject: () => router.push("/home"),
    components: {
      qrCode, userMenu, settings: settingsPanel, agent, mentionThumbnail,
      codaWork: defineAsyncComponent(() => import("@/pages/module/index.vue")),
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

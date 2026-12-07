import { defineAsyncComponent, defineComponent, h, ref } from "vue";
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
import bg from "@/pages/hello/bg.vue";
import actionButton from "@/components/ui/actionButton.vue";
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
import { narrowScreen, touchInput } from "@/lib/viewport";
import { appMode, harnessAvailable, pendingCfDeployPrompt, pendingWorkspaceId, workbenchAvailable } from "@/lib/appMode";
import { useMenuCommand } from "@/lib/menuCommand";
import anonymousData from "@/lib/anonymousData";
import { createEasedFollow } from "@/lib/easedFollow";
import { readClipboardFiles, readClipboardText, writeClipboardImage, writeClipboardText } from "@/lib/clipboard";
import saveFile from "@/lib/saveFile";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { registerWorkspaceControl, waitForControlValue } from "@/lib/mcpControl";
import { leaveWorkspace, registerCollabLeaveGuard } from "@/lib/modeRoute";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadWorkbenchModule } from "@/lib/workbenchSource";
import { workbenchAi } from "@/lib/workbenchAi";

// 经宿主转接的嵌入 Harness 组件：工作台不直接导入 @coda/harness，仅在切换打开覆盖层时经 loadHarness() 按需加载。
const embeddedHarness = defineComponent({
  name: "embeddedHarness",
  props: {
    projectDirectory: { type: String, default: "" },
  },
  emits: ["exit"],
  setup(props, { emit, expose }) {
    const pageRef = ref<{ isBusy?(): boolean; stopAll?(): void }>();
    expose({
      isBusy: () => pageRef.value?.isBusy?.() ?? false,
      stopAll: () => pageRef.value?.stopAll?.(),
    });
    const inner = defineAsyncComponent(() =>
      import("@/lib/harness")
        .then(({ loadHarness }) => loadHarness())
        .then(harness => harness.loadHarnessPage()),
    );
    return () => h(inner, {
      ref: pageRef,
      embedded: true,
      projectDirectory: props.projectDirectory,
      onExit: () => emit("exit"),
    });
  },
});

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
    narrowScreen, touchInput, appMode, harnessAvailable, useMenuCommand, anonymousData,
    requireLogin, sessionUser,
    toast, confirmDialog, createEasedFollow,
    readClipboardFiles, readClipboardText, writeClipboardImage, writeClipboardText, saveFile,
    acquireLease, releaseLease, registerWorkspaceControl, waitForControlValue,
    // 切到 Coda 或 Harness 时保留后台工作台；关闭工作台或画布显示时照常保存并释放占用。
    staysInBackground: to => (to.path === "/coda" || to.path === "/harness") && hostCapabilities.agent && workbenchAvailable.value && generalSettings.value.workCanvasVisible,
    leaveWorkspace,
    exitProject: () => router.push("/work"),
    pendingWorkspaceId,
    startCfDeployGuide,
    registerCollabLeaveGuard,
    components: {
      qrCode, userMenu, settings: settingsPanel, agent, embeddedHarness, mentionThumbnail, workspacePicker, workMark, bg,
      actionButton, dropdownMenu, dropdownItem, spinnerIcon,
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

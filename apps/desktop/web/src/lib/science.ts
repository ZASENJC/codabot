import axios from "axios";
import { computed, defineAsyncComponent } from "vue";
import { isNavigationFailure } from "vue-router";
import type { ScienceHost, ScienceModelOption } from "@coda/science";
import router from "@/router";
import scienceMark from "@/components/bot/scienceMark.vue";
import userMenu from "@/components/bot/userMenu.vue";
import { botLastModel } from "@/components/bot/botState";
import settingsPanel from "@/components/settings/index.vue";
import messageMarkdown from "@/components/messageMarkdown.vue";
import memoryPanel from "@/components/memory/memoryPanel.vue";
import modelPopover from "@/components/modelPopover.vue";
import thinkingSlider from "@/components/thinkingSlider.vue";
import actionButton from "@/components/ui/actionButton.vue";
import glowField from "@/components/ui/glowField.vue";
import imageGenCard from "@/components/ui/imageGenCard.vue";
import thinkingOrb from "@/components/ui/thinkingOrb.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import trajectoryGraph from "@/components/ui/trajectoryGraph/trajectoryGraph.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import textInput from "@/components/ui/textInput.vue";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { changeTheme, darkTheme, ensureAiModelsLoaded, modelChoices, resolveModelChoice, saveSettings, settings, type ResolvedAiModel } from "@/stores/settings";
import { hostCapabilities, isWeb } from "@/lib/host";
import { isStandaloneApp } from "@/lib/appProduct";
import { isDesktop, isLinuxWindow, isRemoteConnection } from "@/lib/platform";
import { writeClipboardText } from "@/lib/clipboard";
import { paneContext, paneNarrowScreen } from "@/lib/paneContext";
import { appMode, harnessAvailable, pendingHarnessDirectory, pendingScienceDirectory } from "@/lib/appMode";
import { appShortcutHintFor } from "@/lib/appShortcuts";
import { useMenuCommand } from "@/lib/menuCommand";
import { registerScienceLeaveGuard, staysOnScreen } from "@/lib/modeRoute";
import { acquireLease, clientId, confirmLeaseAfterRejection, releaseLease } from "@/lib/projectLease";
import { ensureDocEditors, registerDocTiptapLoader } from "@/lib/docHost";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadScienceModule } from "@/lib/scienceSource";

async function selectDirectory(): Promise<string | null> {
  try {
    if (isDesktop && !isRemoteConnection) {
      const { data } = await axios.post<{ data: { directory: string | null } }>(
        "/api/desktop/selectDirectory",
        null,
        { headers: { "x-coda-desktop": "1" } },
      );
      return data.data.directory ?? null;
    }
    const { data } = await axios.post<{ code: number; data: { native: boolean; directory: string | null } }>(
      "/api/workspaces/selectDirectory",
      null,
      { headers: { "x-coda-workspace": "1" } },
    );
    return data.data.native ? (data.data.directory ?? null) : null;
  } catch (error) {
    toast.error(axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开文件夹选择器，请重试"
      : error instanceof Error ? error.message : "无法打开文件夹选择器，请重试");
    return null;
  }
}

async function openInHarness(directory: string) {
  if (!harnessAvailable.value) {
    toast.warning("Coda Harness 已关闭或尚未下载，可在「设置 → 模块」中开启或下载");
    return;
  }
  pendingHarnessDirectory.value = directory;
  try {
    const failure = await router.push("/harness");
    if (isNavigationFailure(failure) && pendingHarnessDirectory.value === directory) {
      pendingHarnessDirectory.value = undefined;
    }
  } catch (error) {
    if (pendingHarnessDirectory.value === directory) pendingHarnessDirectory.value = undefined;
    toast.error(error instanceof Error ? error.message : "无法在 Harness 中打开工作区");
  }
}

// Coda for Science（@coda/science）只经这里接入：宿主在加载前注入 ScienceHost，路由只经 loadScience() 取用其公开入口。
function createScienceHost(): ScienceHost {
  const availableModels = computed<ScienceModelOption[]>(() =>
    modelChoices.value.map(model => {
      const extended = model as ResolvedAiModel & { vision?: boolean; supportsVision?: boolean };
      return {
        id: model.modelId,
        label: model.label,
        vendor: model.vendor,
        providerLabel: model.providerLabel,
        category: model.category,
        categoryOrder: model.categoryOrder,
        group: model.group,
        groups: model.groups,
        groupRatio: model.pricing?.groupRatio,
        originalGroupRatio: model.pricing?.originalGroupRatio,
        customProviderId: model.customProviderId,
        isPrimary: model.isPrimary,
        upstreamModelId: model.upstreamModelId,
        supportsVision: extended.supportsVision ?? extended.vision ?? !model.customProviderId,
        thinkingLevels: model.reasoningLevels,
      };
    }),
  );
  const defaultModelId = computed(() => {
    const last = botLastModel.value?.modelId;
    if (last) {
      if (!modelChoices.value.length) return last;
      const resolved = resolveModelChoice(last, modelChoices.value);
      if (resolved) return resolved.modelId;
    }
    return modelChoices.value[0]?.modelId ?? "";
  });
  const defaultThinkingLevel = computed(() => botLastModel.value?.thinkingLevel || undefined);

  return {
    settings,
    saveSettings,
    availableModels,
    ensureModelsLoaded: ensureAiModelsLoaded,
    defaultModelId,
    defaultThinkingLevel,
    darkTheme,
    changeTheme,
    hostCapabilities,
    isStandaloneApp,
    harnessAvailable,
    narrowScreen: paneNarrowScreen("science"),
    pane: paneContext("science"),
    appMode,
    useMenuCommand,
    appShortcutHint: appShortcutHintFor,
    selectDirectory,
    writeClipboardText: isLinuxWindow ? writeClipboardText : undefined,
    clientId,
    confirmLeaseAfterRejection,
    // Science 的占用单独一个槽位，分屏时可与画布工作台同时持有。
    acquireLease: (directory, ask) => acquireLease(directory, ask, "science"),
    releaseLease: () => releaseLease("science"),
    staysOnScreen,
    exitToBot: () => { void router.push("/coda"); },
    openInHarness: directory => { void openInHarness(directory); },
    toast,
    confirmDialog,
    registerLeaveGuard: registerScienceLeaveGuard,
    pendingDirectory: pendingScienceDirectory,
    components: {
      userMenu,
      settings: settingsPanel,
      messageMarkdown,
      memoryPanel,
      modelPopover,
      thinkingSlider,
      actionButton,
      modalDialog,
      selectBox,
      selectGroup,
      selectOption,
      textInput,
      glowField,
      thinkingOrb,
      imageGenCard,
      imageEditor: defineAsyncComponent(() => import("@/components/ui/imageEditor/index.vue")),
      spinnerIcon,
      scienceMark,
      trajectoryGraph,
    },
  };
}

let host: ScienceHost | undefined;
let loading: Promise<Awaited<ReturnType<typeof loadScienceModule>>> | undefined;

export function loadScience() {
  ensureAiModelsLoaded();
  return loading ??= Promise.all([
    ensureElementPlus(),
    isWeb ? Promise.resolve() : ensureDocEditors().catch(() => undefined),
    loadScienceModule(),
  ])
    .then(([, , science]) => {
      science.installScience(host ??= createScienceHost());
      if (!isWeb && typeof science.loadDocTiptap === "function") {
        registerDocTiptapLoader(() => science.loadDocTiptap());
      }
      return science;
    })
    .catch(error => {
      loading = undefined;
      throw error;
    });
}

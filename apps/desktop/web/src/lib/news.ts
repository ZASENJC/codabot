import { computed, defineComponent, h } from "vue";
import { isNavigationFailure, NavigationFailureType } from "vue-router";
import type { NewsHost, NewsModelOption } from "@coda/news";
import type { NewsPulseItem, NewsPulseTarget } from "@coda/contracts/news";
import { locale } from "@coda/i18n/vue";
import router from "@/router";
import newsMark from "@/components/bot/newsMark.vue";
import { openHarness } from "@/components/bot/openHarness";
import { botLastModel } from "@/components/bot/botState";
import messageMarkdown from "@/components/messageMarkdown.vue";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import glowField from "@/components/ui/glowField.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import textInput from "@/components/ui/textInput.vue";
import thinkingOrb from "@/components/ui/thinkingOrb.vue";
import toggleSwitch from "@/components/ui/toggleSwitch.vue";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { ensureAiModelsLoaded, modelChoices, resolveModelChoice, saveSettings, settings } from "@/stores/settings";
import { useHarnessWorkspaceStore } from "@/stores/harnessWorkspace";
import { isStandaloneApp } from "@/lib/appProduct";
import { appShortcutHintFor } from "@/lib/appShortcuts";
import { useMenuCommand } from "@/lib/menuCommand";
import { hasInsetTitlebar } from "@/lib/platform";
import { paneContext, paneNarrowScreen } from "@/lib/paneContext";
import {
  appMode,
  harnessAvailable,
  newsDrawerOpen,
  pendingBotFile,
  pendingBotNewsDraft,
  pendingHarnessNewsDraft,
  pendingHarnessPulseTarget,
  workbenchAvailable,
  type PendingHarnessPulseTarget,
} from "@/lib/appMode";
import { enterMode, onHarness } from "@/lib/modeRoute";
import { newsHasUnread } from "@/lib/newsState";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadNewsModule } from "@/lib/newsSource";

async function openExternal(url: string) {
  if (!/^https?:\/\//i.test(url)) {
    toast.warning("只允许打开 http / https 外部链接");
    return;
  }
  const opened = window.open(url, "_blank", "noopener,noreferrer");
  if (opened) opened.opener = null;
}

async function askCoda(draft: { prompt: string; botFile?: string }) {
  const pending = { ...draft, requestId: crypto.randomUUID() };
  pendingBotNewsDraft.value = pending;
  newsDrawerOpen.value = false;
  try {
    const failure = await router.push("/coda");
    if (
      isNavigationFailure(failure)
      && !isNavigationFailure(failure, NavigationFailureType.duplicated)
      && pendingBotNewsDraft.value === pending
    ) {
      pendingBotNewsDraft.value = undefined;
    }
  } catch (error) {
    if (pendingBotNewsDraft.value === pending) pendingBotNewsDraft.value = undefined;
    toast.error(error instanceof Error ? error.message : "无法切换到 Coda");
  }
}

async function sendToHarness(draft: { directory?: string; prompt: string }) {
  if (!harnessAvailable.value) {
    toast.warning("Coda Harness 已关闭或不可用，可在「设置 → 模块」中开启");
    return;
  }
  const pending = { ...draft, requestId: crypto.randomUUID() };
  pendingHarnessNewsDraft.value = pending;
  newsDrawerOpen.value = false;
  try {
    const failure = await router.push("/harness");
    if (
      isNavigationFailure(failure)
      && !isNavigationFailure(failure, NavigationFailureType.duplicated)
      && pendingHarnessNewsDraft.value === pending
    ) {
      pendingHarnessNewsDraft.value = undefined;
    }
  } catch (error) {
    if (pendingHarnessNewsDraft.value === pending) pendingHarnessNewsDraft.value = undefined;
    toast.error(error instanceof Error ? error.message : "无法切换到 Coda Harness");
  }
}

async function jumpToAgentTarget(target: NewsPulseTarget, item?: NewsPulseItem) {
  if (target.route === "/harness" && !harnessAvailable.value) {
    toast.warning("Coda Harness 已关闭或不可用");
    return;
  }
  if (target.route === "/workbench" && !workbenchAvailable.value) {
    toast.warning("Coda for Work 已关闭或不可用");
    return;
  }
  newsDrawerOpen.value = false;
  if (target.route === "/coda") {
    const botFile = target.botId || target.sessionId;
    if (botFile) pendingBotFile.value = botFile;
    try {
      const failure = await router.push("/coda");
      if (
        isNavigationFailure(failure)
        && !isNavigationFailure(failure, NavigationFailureType.duplicated)
        && botFile
        && pendingBotFile.value === botFile
      ) {
        pendingBotFile.value = undefined;
      }
    } catch (error) {
      if (botFile && pendingBotFile.value === botFile) pendingBotFile.value = undefined;
      toast.error(error instanceof Error ? error.message : "跳转目标页面失败");
    }
    return;
  }
  if (target.route === "/workbench") {
    try {
      if (target.directory) {
        await openHarness({ directory: target.directory, sessionFile: target.sessionId });
      } else {
        await enterMode("work");
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "跳转目标页面失败");
    }
    return;
  }
  if (target.route === "/harness") {
    const source: NonNullable<PendingHarnessPulseTarget["source"]> =
      item?.source === "acp" || item?.source === "remote" || item?.source === "codacli"
        ? item.source
        : (target.terminalId || target.hostId || (target.approvalId && !target.runId && !target.sessionId))
          ? "remote"
          : (target.requestId || (target.sessionId && !target.sessionId.endsWith(".jsonl")))
            ? "acp"
            : "codacli";
    const payload: PendingHarnessPulseTarget = {
      source,
      directory: target.directory,
      sessionId: target.sessionId,
      hostId: target.hostId,
      terminalId: target.terminalId,
      approvalId: target.approvalId,
      requestId: target.requestId,
      vendor: target.vendor,
    };
    pendingHarnessPulseTarget.value = payload;
    try {
      const failure = await router.push("/harness");
      if (
        isNavigationFailure(failure)
        && !isNavigationFailure(failure, NavigationFailureType.duplicated)
        && pendingHarnessPulseTarget.value === payload
      ) {
        pendingHarnessPulseTarget.value = undefined;
      }
    } catch (error) {
      if (pendingHarnessPulseTarget.value === payload) pendingHarnessPulseTarget.value = undefined;
      toast.error(error instanceof Error ? error.message : "跳转目标页面失败");
    }
  }
}

async function openFullPage() {
  newsDrawerOpen.value = false;
  await router.push("/news");
}

const newsMessageMarkdown = defineComponent({
  name: "newsMessageMarkdown",
  inheritAttrs: false,
  props: {
    content: { type: String, required: true },
    streaming: { type: Boolean, default: false },
  },
  setup(props, { attrs, slots }) {
    return () => h(messageMarkdown, {
      ...attrs,
      content: props.content,
      streaming: props.streaming,
      directory: "",
      workspace: undefined,
      storeId: undefined,
      generatedImage: undefined,
      remoteImages: false,
      localFiles: false,
    }, slots);
  },
});

function createNewsHost(): NewsHost {
  const harnessWorkspace = useHarnessWorkspaceStore();
  const availableModels = computed<NewsModelOption[]>(() =>
    modelChoices.value.map(model => ({
      id: model.modelId,
      label: model.label,
      vendor: model.vendor,
      providerLabel: model.providerLabel,
      category: model.category,
      customProviderId: model.customProviderId,
    })),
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
  const harnessProjects = computed(() => {
    const activeDir = harnessWorkspace.project?.directory;
    return [...harnessWorkspace.projectList].sort((left, right) => {
      if (activeDir) {
        if (left.directory === activeDir && right.directory !== activeDir) return -1;
        if (right.directory === activeDir && left.directory !== activeDir) return 1;
      }
      return (right.lastOpenedAt ?? 0) - (left.lastOpenedAt ?? 0);
    });
  });
  const activeHarnessDirectory = computed(() => (onHarness.value ? harnessWorkspace.project?.directory : undefined));

  return {
    settings,
    saveSettings: update => {
      if (typeof update === "function") {
        return saveSettings(current => update(current) ?? undefined);
      }
      if (update && typeof update === "object") {
        return saveSettings(() => update);
      }
      return saveSettings();
    },
    availableModels,
    defaultModelId,
    darkTheme: computed(() => document.documentElement.classList.contains("dark")),
    hasInsetTitlebar,
    isStandaloneApp,
    narrowScreen: paneNarrowScreen("news"),
    pane: paneContext("news"),
    appMode,
    useMenuCommand,
    appShortcutHint: appShortcutHintFor,
    locale,
    harnessAvailable,
    harnessProjects,
    activeHarnessDirectory,
    setHasUnread: hasUnread => {
      newsHasUnread.value = hasUnread;
    },
    toast,
    confirmDialog,
    openExternal,
    askCoda,
    sendToHarness,
    jumpToAgentTarget,
    openFullPage,
    closeDrawer: () => {
      newsDrawerOpen.value = false;
    },
    components: {
      messageMarkdown: newsMessageMarkdown,
      actionButton,
      modalDialog,
      popoverPanel,
      dropdownMenu,
      dropdownItem,
      selectBox,
      selectOption,
      textInput,
      toggleSwitch,
      spinnerIcon,
      glowField,
      thinkingOrb,
      newsMark,
    },
  };
}

let host: NewsHost | undefined;

export async function loadNews() {
  ensureAiModelsLoaded();
  await ensureElementPlus();
  const news = await loadNewsModule();
  news.installNews(host ??= createNewsHost());
  return news;
}

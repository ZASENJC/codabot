import { computed } from "vue";
import { isNavigationFailure, NavigationFailureType } from "vue-router";
import type { NewsHost, NewsModelOption } from "@coda/news";
import type { NewsPulseTarget } from "@coda/contracts/news";
import { locale } from "@coda/i18n/vue";
import router from "@/router";
import newsMark from "@/components/bot/newsMark.vue";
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
import { ensureAiModelsLoaded, modelChoices, saveSettings, settings } from "@/stores/settings";
import { useHarnessWorkspaceStore } from "@/stores/harnessWorkspace";
import { isStandaloneApp } from "@/lib/appProduct";
import { hasInsetTitlebar } from "@/lib/platform";
import { narrowScreen } from "@/lib/viewport";
import {
  appMode,
  harnessAvailable,
  newsDrawerOpen,
  pendingBotNewsDraft,
  pendingHarnessDirectory,
  pendingHarnessNewsDraft,
  workbenchAvailable,
} from "@/lib/appMode";
import { onHarness } from "@/lib/modeRoute";
import { newsHasUnread } from "@/lib/newsState";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadNewsModule } from "@/lib/newsSource";

async function openExternal(url: string) {
  if (!/^https?:\/\//i.test(url)) {
    toast.warning("只允许打开 http / https 外部链接");
    return;
  }
  const opened = window.open(url, "_blank");
  if (opened) opened.opener = null;
}

async function askCoda(draft: { prompt: string; botFile?: string }) {
  pendingBotNewsDraft.value = draft;
  newsDrawerOpen.value = false;
  try {
    const failure = await router.push("/coda");
    if (
      isNavigationFailure(failure)
      && !isNavigationFailure(failure, NavigationFailureType.duplicated)
      && pendingBotNewsDraft.value === draft
    ) {
      pendingBotNewsDraft.value = undefined;
    }
  } catch (error) {
    if (pendingBotNewsDraft.value === draft) pendingBotNewsDraft.value = undefined;
    toast.error(error instanceof Error ? error.message : "无法切换到 Coda");
  }
}

async function sendToHarness(draft: { directory?: string; prompt: string }) {
  if (!harnessAvailable.value) {
    toast.warning("Coda Harness 已关闭或不可用，可在「设置 → 模块」中开启");
    return;
  }
  pendingHarnessNewsDraft.value = draft;
  if (draft.directory) pendingHarnessDirectory.value = draft.directory;
  newsDrawerOpen.value = false;
  try {
    const failure = await router.push("/harness");
    if (isNavigationFailure(failure) && !isNavigationFailure(failure, NavigationFailureType.duplicated)) {
      if (pendingHarnessNewsDraft.value === draft) pendingHarnessNewsDraft.value = undefined;
      if (draft.directory && pendingHarnessDirectory.value === draft.directory) pendingHarnessDirectory.value = undefined;
    }
  } catch (error) {
    if (pendingHarnessNewsDraft.value === draft) pendingHarnessNewsDraft.value = undefined;
    if (draft.directory && pendingHarnessDirectory.value === draft.directory) pendingHarnessDirectory.value = undefined;
    toast.error(error instanceof Error ? error.message : "无法切换到 Coda Harness");
  }
}

async function jumpToAgentTarget(target: NewsPulseTarget) {
  if (target.route === "/harness" && !harnessAvailable.value) {
    toast.warning("Coda Harness 已关闭或不可用");
    return;
  }
  if (target.route === "/workbench" && !workbenchAvailable.value) {
    toast.warning("Coda for Work 已关闭或不可用");
    return;
  }
  newsDrawerOpen.value = false;
  const targetDir = target.route === "/harness" ? target.directory : undefined;
  if (targetDir) {
    pendingHarnessDirectory.value = targetDir;
  }
  try {
    const failure = await router.push(target.route);
    if (isNavigationFailure(failure) && !isNavigationFailure(failure, NavigationFailureType.duplicated)) {
      if (targetDir && pendingHarnessDirectory.value === targetDir) {
        pendingHarnessDirectory.value = undefined;
      }
    }
  } catch (error) {
    if (targetDir && pendingHarnessDirectory.value === targetDir) {
      pendingHarnessDirectory.value = undefined;
    }
    toast.error(error instanceof Error ? error.message : "跳转目标页面失败");
  }
}

async function openFullPage() {
  newsDrawerOpen.value = false;
  await router.push("/news");
}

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
    if (last && (!modelChoices.value.length || modelChoices.value.some(item => item.modelId === last))) {
      return last;
    }
    return modelChoices.value[0]?.modelId ?? "";
  });
  const harnessProjects = computed(() => harnessWorkspace.projectList);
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
    narrowScreen,
    appMode,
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
      messageMarkdown,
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

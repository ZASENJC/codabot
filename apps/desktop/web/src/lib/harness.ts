import type { HarnessHost } from "@coda/harness";
import router from "@/router";
import harnessMark from "@/components/bot/harnessMark.vue";
import settingsPanel from "@/components/settings/index.vue";
import agent from "@/components/agent/index.vue";
import { agentScopeKey } from "@/components/agent/scope";
import workspacePicker from "@/components/workspacePicker.vue";
import memoryPanel from "@/components/memory/memoryPanel.vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import selectBox from "@/components/ui/selectBox.vue";
import selectOption from "@/components/ui/selectOption.vue";
import { toast } from "@/components/ui/toast";
import { useWorkspaceStore } from "@/stores/workspace";
import { isStandaloneApp } from "@/lib/appProduct";
import { hostCapabilities } from "@/lib/host";
import { hasInsetTitlebar } from "@/lib/platform";
import { appMode } from "@/lib/appMode";
import { useMenuCommand } from "@/lib/menuCommand";
import { ensureElementPlus } from "@/lib/elementPlus";
import { loadHarnessModule } from "@/lib/harnessSource";

// Coda Harness（@coda/harness）只经这里接入：宿主在加载前注入 HarnessHost，路由与工作区覆盖层只经 loadHarness() 取用其公开入口。
function createHarnessHost(): HarnessHost {
  return {
    workspace: useWorkspaceStore(),
    hostCapabilities,
    hasInsetTitlebar,
    isStandaloneApp,
    appMode,
    useMenuCommand,
    agentScopeKey,
    toast,
    exitHarness: () => router.push("/coda"),
    components: {
      agent,
      settings: settingsPanel,
      workspacePicker,
      actionButton,
      modalDialog,
      selectBox,
      selectOption,
      memoryPanel,
      harnessMark,
    },
  };
}

let host: HarnessHost | undefined;

export async function loadHarness() {
  await ensureElementPlus();
  const harness = await loadHarnessModule();
  harness.installHarness(host ??= createHarnessHost());
  return harness;
}

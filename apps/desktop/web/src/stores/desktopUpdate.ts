import axios from "axios";
import { translate } from "@coda/i18n/vue";
import { computed, ref, shallowRef, watch } from "vue";
import type { updateSnapshot } from "@coda/contracts/desktop";
import { settings } from "@/stores/settings";
import { isDesktop, isRemoteConnection } from "@/lib/platform";
import { getVersionStageLabel } from "@/lib/versionStage";

export const desktopUpdateCustomUrl = computed(() => typeof settings.value.desktopUpdateCustomUrl === "string" ? settings.value.desktopUpdateCustomUrl : "");
// 未选择时默认“自动选择”：主源不可用或校验失败时改用 GitHub 备源。
export const desktopUpdateSource = computed(() => settings.value.desktopUpdateSource === "custom" && desktopUpdateCustomUrl.value ? "custom"
  : settings.value.desktopUpdateSource === "github" || settings.value.desktopUpdateSource === "official" ? settings.value.desktopUpdateSource : "auto");
export const desktopUpdateKey = computed(() => desktopUpdateSource.value === "custom" ? `custom:${desktopUpdateCustomUrl.value}` : desktopUpdateSource.value);
export const desktopUpdateSnapshot = shallowRef<updateSnapshot | null>(null);
export const desktopUpdateAction = ref<"read" | "check" | "download" | "apply" | null>(null);
export const desktopUpdateChecking = computed(() => desktopUpdateAction.value === "check");
export const desktopUpdateError = ref("");
export const desktopUpdateErrorSource = ref<"read" | "check" | "download" | "apply" | null>(null);
export const desktopUpdateDialogVisible = ref(false);
export const hasDesktopUpdate = computed(() => desktopUpdateSnapshot.value?.channel !== "dev"
  && !!(desktopUpdateSnapshot.value?.updateAvailable || desktopUpdateSnapshot.value?.updateReady));

watch(desktopUpdateKey, () => {
  lastUpdateCheckAt = 0;
  lastCheckSucceeded = false;
  if (desktopUpdateSnapshot.value) desktopUpdateSnapshot.value = {
    ...desktopUpdateSnapshot.value, latestVersion: "", latestHash: "", error: "", updateAvailable: false, updateReady: false, updateProgress: undefined, releaseNotes: undefined,
  };
  desktopUpdateError.value = "";
  desktopUpdateErrorSource.value = null;
}, { flush: "sync" });

const updateCheckIntervalMs = 30 * 60 * 1000;
const updateCheckTickMs = 5 * 60 * 1000;
const updateRetryCooldownMs = 60 * 1000;

let pendingUpdate: Promise<updateSnapshot> | undefined;
let updateController: AbortController | undefined;
// 后台静默的检查或下载：不占用弹窗的操作状态，失败也不提示；用户点按钮时转为前台操作。
let silentRun = false;
let pendingAction: typeof desktopUpdateAction.value = null;
let foregroundRunning = false;
let lastUpdateCheckAt = 0;
let lastCheckSucceeded = false;

function getUpdateError(error: unknown) {
  return axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : String(error);
}

function publishUpdate(
  snapshot: updateSnapshot,
  source: string,
  silent = false,
  actionSource: typeof desktopUpdateAction.value = null,
) {
  desktopUpdateSnapshot.value = desktopUpdateKey.value === source ? snapshot : {
    ...snapshot, latestVersion: "", latestHash: "", error: snapshot.installFailure?.message || "", updateAvailable: false, updateReady: false, updateProgress: undefined, releaseNotes: undefined,
  };
  if (!silent || !desktopUpdateSnapshot.value.error || desktopUpdateSnapshot.value.installFailure) {
    desktopUpdateError.value = desktopUpdateSnapshot.value.error;
    desktopUpdateErrorSource.value = desktopUpdateSnapshot.value.error && !desktopUpdateSnapshot.value.installFailure
      ? actionSource
      : null;
  }
  return snapshot;
}

function waitForUpdateRead(signal: AbortSignal, delayMs = 1500) {
  signal.throwIfAborted();
  return new Promise<void>((resolve, reject) => {
    const cancel = () => { clearTimeout(timer); reject(signal.reason); };
    const timer = setTimeout(() => { signal.removeEventListener("abort", cancel); resolve(); }, delayMs);
    signal.addEventListener("abort", cancel, { once: true });
  });
}

async function readUpdate(source: string, signal: AbortSignal, attempts = 3, timeout = 10000, silent = false): Promise<updateSnapshot> {
  for (let attempt = 1; ; attempt++) {
    try {
      const { data } = await axios.get<{ data: updateSnapshot }>("/api/desktop/update", { signal, timeout });
      signal.throwIfAborted();
      return publishUpdate(data.data, source, silent);
    } catch (error) {
      if (signal.aborted || attempt >= attempts) throw error;
      await waitForUpdateRead(signal);
    }
  }
}

async function observeDownloadProgress(source: string, signal: AbortSignal) {
  while (!signal.aborted) {
    try {
      await waitForUpdateRead(signal, 600);
      await readUpdate(source, signal, 1, 10000, silentRun);
    } catch {
      // ACT: 下载请求负责最终结果；进度查询短暂失败只等下一次读取，不重发下载。
    }
  }
}

async function observeUpdate(snapshot: updateSnapshot, source: string, signal: AbortSignal) {
  // ACT: 仅重复读取状态，最多观察三分钟；短暂断连不代表宿主已成功退出，不重发更新请求。
  const deadline = performance.now() + 180000;
  while (snapshot.updating && !snapshot.installFailure) {
    if (performance.now() >= deadline) throw new Error("暂时无法确认更新结果，请稍后重新读取状态，或重新打开客户端。");
    await waitForUpdateRead(signal, snapshot.updateProgress ? 600 : 1500);
    if (performance.now() >= deadline) continue;
    try { snapshot = await readUpdate(source, signal, 1, Math.max(1, Math.min(10000, deadline - performance.now()))); }
    catch (error) { if (signal.aborted) throw error; }
  }
  return snapshot;
}

export function stopDesktopUpdateObservation() {
  updateController?.abort();
}

export function checkDesktopUpdate(readFirst = false, silent = false) {
  return runDesktopUpdate("check", readFirst, silent);
}

export async function triggerDesktopUpdateAction(nextAction: NonNullable<typeof desktopUpdateAction.value>) {
  if (desktopUpdateAction.value || foregroundRunning) return;
  foregroundRunning = true;
  desktopUpdateError.value = "";
  desktopUpdateErrorSource.value = null;
  if (!isDesktop) {
    desktopUpdateError.value = "请在桌面客户端中检查更新。";
    desktopUpdateErrorSource.value = nextAction;
    foregroundRunning = false;
    return;
  }
  try {
    await runDesktopUpdate(nextAction);
    const snapshot = desktopUpdateSnapshot.value;
    if (snapshot?.channel === "dev") {
      const stageLabel = translate(getVersionStageLabel(snapshot.version || import.meta.env.appVersion, snapshot.channel));
      desktopUpdateError.value = `${translate("此源码开发构建不提供更新检查，请使用桌面安装包。")} · ${stageLabel}`;
      desktopUpdateErrorSource.value = nextAction;
    }
  } catch {
    // 错误与交接状态由全局 Store 保留，关闭面板不取消更新观察。
  } finally {
    foregroundRunning = false;
  }
}

export function openDesktopUpdateDialog(options?: { check?: boolean }) {
  desktopUpdateDialogVisible.value = true;
  const shouldCheck = options?.check ?? true;
  const snapshot = desktopUpdateSnapshot.value;
  if (snapshot?.installFailure) return;
  if (pendingUpdate) {
    if (pendingAction === "download" || pendingAction === "apply" || pendingAction === "check") {
      if (silentRun) {
        silentRun = false;
        desktopUpdateAction.value = pendingAction;
        desktopUpdateError.value = "";
        desktopUpdateErrorSource.value = null;
      }
      return;
    }
    if (shouldCheck) void triggerDesktopUpdateAction("check");
    return;
  }
  if (desktopUpdateAction.value || foregroundRunning) return;
  if (snapshot?.updating) {
    void triggerDesktopUpdateAction("read");
    return;
  }
  if (shouldCheck || !snapshot) {
    void triggerDesktopUpdateAction("check");
  }
}

// 检查到可应用内更新的新版后在后台下载并校验；失败不提示，等下一轮复查再试。
function downloadInBackground() {
  const snapshot = desktopUpdateSnapshot.value;
  if (desktopUpdateDialogVisible.value || pendingUpdate || !snapshot || snapshot.channel === "dev" || !snapshot.canUpdate
    || !snapshot.updateAvailable || snapshot.updateReady || snapshot.updating || snapshot.installFailure) return;
  void runDesktopUpdate("download", false, true).catch(() => {});
}

// ACT: 关窗只隐藏窗口不销毁页面；运行期间每 30 分钟及唤醒聚焦、联网恢复时静默复查并在后台下载，后端失败时保留已下载待重启包以免断网冲掉就绪状态。
export function startDesktopUpdateAutoCheck() {
  const runSilentCheck = (readFirst = false) => {
    if (isRemoteConnection || pendingUpdate) return;
    if (desktopUpdateDialogVisible.value && !readFirst) return;
    if (navigator.onLine === false) {
      if (readFirst && !desktopUpdateSnapshot.value) void runDesktopUpdate("read", false, true).catch(() => {});
      return;
    }
    const snapshot = desktopUpdateSnapshot.value;
    if (snapshot && (snapshot.channel === "dev" || snapshot.updating || snapshot.installFailure)) return;
    void checkDesktopUpdate(readFirst, true).then(downloadInBackground, () => {});
  };
  const checkIfDue = () => {
    const interval = lastCheckSucceeded ? updateCheckIntervalMs : updateRetryCooldownMs;
    if (Date.now() - lastUpdateCheckAt < interval) return;
    runSilentCheck();
  };
  const onVisibilityChange = () => {
    if (document.visibilityState === "visible") checkIfDue();
  };
  const onOnline = () => {
    if (!lastCheckSucceeded || Date.now() - lastUpdateCheckAt >= updateCheckIntervalMs) runSilentCheck();
  };
  runSilentCheck(true);
  const timer = window.setInterval(checkIfDue, updateCheckTickMs);
  window.addEventListener("focus", checkIfDue);
  window.addEventListener("online", onOnline);
  document.addEventListener("visibilitychange", onVisibilityChange);
  return () => {
    window.clearInterval(timer);
    window.removeEventListener("focus", checkIfDue);
    window.removeEventListener("online", onOnline);
    document.removeEventListener("visibilitychange", onVisibilityChange);
  };
}

export function runDesktopUpdate(nextAction: NonNullable<typeof desktopUpdateAction.value>, readFirst = false, silent = false): Promise<updateSnapshot> {
  if (isRemoteConnection) return Promise.reject(new Error("连接其他设备时无法更新本机客户端，请断开并独立运行后重试。"));
  if (pendingUpdate) {
    if (silent) return pendingUpdate;
    const canCoalesce = pendingAction === nextAction
      || pendingAction === "download"
      || pendingAction === "apply";
    if (canCoalesce) {
      silentRun = false;
      desktopUpdateAction.value ??= pendingAction ?? nextAction;
      desktopUpdateError.value = "";
      desktopUpdateErrorSource.value = null;
      return pendingUpdate;
    }
    // 前台点击下载、重启或检查时若恰好有后台静默 read/check 在途：先等其结束再按最新状态执行，不吞掉用户操作。
    const inFlight = pendingUpdate;
    desktopUpdateAction.value ??= pendingAction ?? nextAction;
    desktopUpdateError.value = "";
    desktopUpdateErrorSource.value = null;
    return inFlight.catch(() => undefined).then(() => {
      const latest = desktopUpdateSnapshot.value;
      if (nextAction === "apply" && (!latest?.canUpdate || !latest.updateReady || latest.updating || latest.installFailure)) {
        return latest ?? runDesktopUpdate("read");
      }
      if (nextAction === "download" && (!latest?.canUpdate || !latest.updateAvailable || latest.updateReady || latest.updating || latest.installFailure)) {
        return latest ?? runDesktopUpdate("read");
      }
      if (nextAction === "check") {
        if (latest?.installFailure) return latest;
        if (latest?.updating) return runDesktopUpdate("read", false, false);
      }
      return runDesktopUpdate(nextAction, readFirst, false);
    });
  }
  // 上轮观察超时后只能重新读取，不能因客户端没有收到结果而再次提交安装。
  if (desktopUpdateSnapshot.value?.updating) nextAction = "read";
  pendingAction = nextAction;
  silentRun = silent && nextAction !== "apply";
  const source = desktopUpdateKey.value;
  const controller = new AbortController();
  updateController = controller;
  if (!silentRun) {
    desktopUpdateAction.value = nextAction;
    desktopUpdateError.value = "";
    desktopUpdateErrorSource.value = null;
  }
  pendingUpdate = (async () => {
    if (nextAction === "read" || readFirst) {
      const snapshot = await readUpdate(source, controller.signal, 3, 10000, silentRun);
      if (nextAction === "read" || desktopUpdateKey.value !== source || snapshot.channel === "dev" || snapshot.updating
        || snapshot.installFailure
        || (silentRun && (snapshot.updateAvailable || snapshot.updateReady)))
        return observeUpdate(snapshot, source, controller.signal);
    }
    let snapshot: updateSnapshot;
    if ((nextAction === "download" || nextAction === "apply") && desktopUpdateSnapshot.value)
      desktopUpdateSnapshot.value = {
        ...desktopUpdateSnapshot.value, updating: true,
        // 首次进度轮询前先标为下载中，弹窗不会误显示“重新读取状态”。
        updateProgress: nextAction === "download" ? { phase: "downloading", received: 0 } : undefined,
      };
    const progressController = nextAction === "download" ? new AbortController() : undefined;
    const progressTask = progressController && observeDownloadProgress(source, AbortSignal.any([controller.signal, progressController.signal]));
    const requestSilent = silentRun && nextAction === "check";
    const url = requestSilent ? "/api/desktop/update/check?silent=1" : `/api/desktop/update/${nextAction}`;
    try {
      const { data } = await axios.post<{ data: updateSnapshot }>(url, null, {
        headers: { "x-coda-desktop": "1" }, signal: controller.signal,
        timeout: nextAction === "check" ? 45000 : nextAction === "apply" ? 180000 : 0,
      }).finally(async () => {
        progressController?.abort();
        await progressTask;
      });
      controller.signal.throwIfAborted();
      const rawSnapshot = data.data;
      const checkFailed = nextAction === "check" && !!rawSnapshot.error && !rawSnapshot.installFailure;
      snapshot = publishUpdate(
        silentRun && checkFailed ? { ...rawSnapshot, error: "" } : rawSnapshot,
        source,
        silentRun,
        nextAction,
      );
      if (nextAction === "check" && desktopUpdateKey.value === source) {
        lastUpdateCheckAt = Date.now();
        lastCheckSucceeded = snapshot.channel === "dev" || (!checkFailed && !!snapshot.latestVersion);
      }
    } catch (error) {
      if (nextAction === "check" && desktopUpdateKey.value === source && !controller.signal.aborted) {
        lastUpdateCheckAt = Date.now();
        lastCheckSucceeded = false;
      }
      if (controller.signal.aborted) throw error;
      // POST 断连也可能已经交接，只读回查；请求随 App 存活，不随关于页卸载而取消。
      try { snapshot = await readUpdate(source, controller.signal, 3, 10000, silentRun); }
      catch (readError) {
        if (!desktopUpdateSnapshot.value?.updating || controller.signal.aborted) throw readError;
        return observeUpdate(desktopUpdateSnapshot.value, source, controller.signal);
      }
      if (!snapshot.updating && !snapshot.error && !snapshot.installFailure) throw error;
    }
    return observeUpdate(snapshot, source, controller.signal);
  })().catch(error => {
    // 切源后丢弃旧源的检查错误，已经交接或核验失败的安装结果仍需显示；后台静默检查或下载失败不提示错误。
    if (!controller.signal.aborted && (!silentRun || desktopUpdateSnapshot.value?.installFailure)
      && (nextAction !== "check" || desktopUpdateKey.value === source
        || desktopUpdateSnapshot.value?.updating || desktopUpdateSnapshot.value?.installFailure)) {
      desktopUpdateError.value = desktopUpdateSnapshot.value?.installFailure?.message || getUpdateError(error);
      desktopUpdateErrorSource.value = desktopUpdateSnapshot.value?.installFailure ? null : nextAction;
    }
    throw error;
  }).finally(() => {
    pendingUpdate = undefined;
    updateController = undefined;
    silentRun = false;
    pendingAction = null;
    desktopUpdateAction.value = null;
  });
  return pendingUpdate;
}

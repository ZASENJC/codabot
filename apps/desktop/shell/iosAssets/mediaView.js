import {
  ApiError,
  cancelMediaTasks,
  getMediaTaskStatus,
  listMediaTasks,
  readWorkspaceBlob,
  recoverMediaTask,
} from "./api.js";
import { formatRelativeTime, sanitizeExt } from "./format.js";

const mediaPollIntervalMs = 4500;
const defaultTaskLimit = 30;
const activeTaskStates = new Set(["pending", "queued", "running"]);

const statusMetaMap = {
  pending: { label: "排队中", cls: "mediaStatusQueued" },
  queued: { label: "排队中", cls: "mediaStatusQueued" },
  running: { label: "生成中", cls: "mediaStatusRunning" },
  succeeded: { label: "已完成", cls: "mediaStatusSucceeded" },
  failed: { label: "失败", cls: "mediaStatusFailed" },
  cancelled: { label: "已取消", cls: "mediaStatusCancelled" },
  unknown: { label: "待确认", cls: "mediaStatusUnknown" },
};

function isSafeWorkspaceRelPath(relPath) {
  if (typeof relPath !== "string") return false;
  const normalized = relPath.trim().replaceAll("\\", "/");
  if (!normalized || normalized.includes("\0") || normalized.startsWith("/") || /^[a-zA-Z]:/.test(normalized)) {
    return false;
  }
  const parts = normalized.split("/");
  return !parts.some((seg) => seg === "" || seg === "." || seg === "..");
}

function normalizeRelPath(relPath) {
  return String(relPath || "").trim().replaceAll("\\", "/");
}

function setButtonBusy(btn, busy) {
  if (!btn) return;
  btn.disabled = Boolean(busy);
  if (busy) {
    btn.setAttribute("aria-busy", "true");
  } else {
    btn.removeAttribute("aria-busy");
  }
}

function getTaskId(task) {
  if (!task || typeof task !== "object") return "";
  if (typeof task.requestId === "string" && task.requestId) return task.requestId;
  if (typeof task.id === "string" && task.id) return task.id;
  return "";
}

function getTaskState(task) {
  const raw = task && typeof task.state === "string" ? task.state.toLowerCase() : "";
  return statusMetaMap[raw] ? raw : "unknown";
}

function getTaskKindLabel(task) {
  if (!task || typeof task !== "object") return "媒体";
  if (task.kind === "music") return "音乐";
  if (task.mediaType === "image") return "图片";
  if (task.mediaType === "video") return "视频";
  if (task.mediaType === "audio") return "音频";
  return "媒体";
}

function getTaskErrorMessage(task) {
  if (!task || typeof task !== "object") return "";
  if (typeof task.error === "string" && task.error.trim()) return task.error.trim();
  const result = task.result;
  if (result && typeof result === "object") {
    const code = typeof result.code === "number" ? result.code : 200;
    const msg = typeof result.message === "string" ? result.message.trim() : "";
    const state = getTaskState(task);
    if (msg && (code !== 200 || state === "failed" || state === "cancelled" || state === "unknown")) {
      return msg;
    }
  }
  return "";
}

function extractTaskOutputs(task) {
  const assets = [];
  const texts = [];
  if (!task || typeof task !== "object") return { assets, texts };
  const data = task.result && typeof task.result === "object" ? task.result.data : null;
  if (!data) return { assets, texts };

  const rawAssets = Array.isArray(data)
    ? data
    : (typeof data === "object" && data.kind === "media" && Array.isArray(data.assets))
      ? data.assets
      : [];

  for (const item of rawAssets) {
    if (!item || typeof item !== "object" || typeof item.path !== "string") continue;
    if (!isSafeWorkspaceRelPath(item.path)) continue;
    const path = normalizeRelPath(item.path);
    const mimeType = typeof item.mimeType === "string" ? item.mimeType : "";
    const mediaType = typeof item.mediaType === "string"
      ? item.mediaType
      : (task.kind === "music" ? "audio" : (typeof task.mediaType === "string" ? task.mediaType : ""));
    const music = item.music && typeof item.music === "object" ? item.music : null;
    assets.push({ path, mimeType, mediaType, music });
  }

  if (!Array.isArray(data) && typeof data === "object" && data.kind === "text" && Array.isArray(data.versions)) {
    for (const ver of data.versions) {
      if (!ver || typeof ver !== "object" || typeof ver.text !== "string") continue;
      texts.push({
        title: typeof ver.title === "string" ? ver.title.trim() : "",
        text: ver.text,
      });
    }
  }

  return { assets, texts };
}

function resolveAssetKind(asset, task) {
  const mime = (asset.mimeType || "").toLowerCase();
  if (asset.mediaType === "image" || mime.startsWith("image/")) return "image";
  if (asset.mediaType === "video" || mime.startsWith("video/")) return "video";
  if (asset.mediaType === "audio" || mime.startsWith("audio/") || (task && task.kind === "music")) return "audio";
  return "file";
}

function buildExportFileName(asset, task) {
  const baseFromPath = asset.path.split("/").pop() || "media";
  const ext = sanitizeExt(baseFromPath, asset.mimeType);
  const rawTitle = asset.music && typeof asset.music.title === "string" && asset.music.title.trim()
    ? asset.music.title.trim()
    : baseFromPath.replace(/\.[^.]+$/, "");
  const safeStem = rawTitle
    .replace(/[\\/:*?"<>|\u0000-\u001f]+/g, "_")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 60) || (task && task.kind === "music" ? "music" : "media");
  return `${safeStem}.${ext}`;
}

function formatDuration(seconds) {
  const num = Number(seconds);
  if (!Number.isFinite(num) || num <= 0) return "";
  const total = Math.round(num);
  const mins = Math.floor(total / 60);
  const secs = total % 60;
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

export function createMediaView(options = {}) {
  const root = options.root;
  const onNeedReconnect = typeof options.onNeedReconnect === "function" ? options.onNeedReconnect : () => {};
  const onActivity = typeof options.onActivity === "function" ? options.onActivity : () => {};
  const onShowToast = typeof options.onShowToast === "function" ? options.onShowToast : () => {};

  const state = {
    active: false,
    signedIn: false,
    connected: false,
    online: false,
    deviceId: "",
    directory: "",
    offlineMessage: "",
    tasks: [],
    loading: false,
    loadedOnce: false,
    pollTimer: null,
    fetchAbort: null,
    previewAbort: null,
    actionTaskIds: new Set(),
    exportKeys: new Set(),
    blobCache: new Map(),
    blobPending: new Map(),
  };

  let mounted = false;
  const els = {};

  function cacheKey(relPath) {
    return `${state.deviceId}::${normalizeRelPath(relPath)}`;
  }

  function revokeAllObjectUrls() {
    for (const entry of state.blobCache.values()) {
      if (entry && entry.url) {
        try {
          URL.revokeObjectURL(entry.url);
        } catch {
          // ignore revoke failures
        }
      }
    }
    state.blobCache.clear();
    state.blobPending.clear();
  }

  function stopPolling() {
    if (state.pollTimer !== null) {
      window.clearTimeout(state.pollTimer);
      state.pollTimer = null;
    }
  }

  function abortInFlight() {
    if (state.fetchAbort) {
      state.fetchAbort.abort();
      state.fetchAbort = null;
    }
    if (state.previewAbort) {
      state.previewAbort.abort();
      state.previewAbort = null;
    }
    state.blobPending.clear();
  }

  function canFetch() {
    return state.signedIn && state.connected && state.online && Boolean(state.directory);
  }

  function hasActiveTasks() {
    return state.tasks.some((task) => activeTaskStates.has(getTaskState(task)));
  }

  function shouldPoll() {
    return state.active
      && document.visibilityState === "visible"
      && canFetch()
      && hasActiveTasks();
  }

  function syncPolling() {
    stopPolling();
    if (!shouldPoll()) return;
    state.pollTimer = window.setTimeout(async () => {
      state.pollTimer = null;
      if (!shouldPoll()) return;
      await refreshTasks({ silent: true, syncStatus: true });
      syncPolling();
    }, mediaPollIntervalMs);
  }

  function ensureMounted() {
    if (mounted || !root) return;
    mounted = true;

    const container = document.createElement("div");
    container.className = "viewContainer";

    const offlineBanner = document.createElement("div");
    offlineBanner.className = "offlineBanner";
    offlineBanner.setAttribute("role", "status");
    offlineBanner.hidden = true;

    const offlineBody = document.createElement("div");
    offlineBody.className = "offlineBannerBody";

    const offlineTitle = document.createElement("strong");
    offlineTitle.className = "offlineBannerTitle";
    offlineTitle.textContent = "电脑当前离线或未连接";

    const offlineText = document.createElement("p");
    offlineText.className = "offlineBannerText";

    offlineBody.appendChild(offlineTitle);
    offlineBody.appendChild(offlineText);

    const offlineActions = document.createElement("div");
    offlineActions.className = "offlineBannerActions";

    const connectBtn = document.createElement("button");
    connectBtn.type = "button";
    connectBtn.className = "btn btnPrimary";
    connectBtn.textContent = "前往连接";
    connectBtn.addEventListener("click", () => onNeedReconnect("offline"));
    offlineActions.appendChild(connectBtn);

    offlineBanner.appendChild(offlineBody);
    offlineBanner.appendChild(offlineActions);

    const toolbar = document.createElement("div");
    toolbar.className = "mediaToolbar";

    const titleWrap = document.createElement("div");
    titleWrap.className = "mediaToolbarTitle";

    const heading = document.createElement("h2");
    heading.textContent = "媒体任务";
    const subHint = document.createElement("p");
    subHint.className = "fieldHint";
    subHint.textContent = "查看与导出当前电脑 Coda 工作区的图片、视频与音乐任务";
    titleWrap.appendChild(heading);
    titleWrap.appendChild(subHint);

    const refreshBtn = document.createElement("button");
    refreshBtn.type = "button";
    refreshBtn.className = "btn";
    refreshBtn.textContent = "刷新";
    refreshBtn.setAttribute("aria-label", "刷新媒体任务列表");
    refreshBtn.addEventListener("click", () => {
      refreshTasks({ silent: false, syncStatus: true });
    });

    toolbar.appendChild(titleWrap);
    toolbar.appendChild(refreshBtn);

    const notice = document.createElement("p");
    notice.className = "notice hidden";
    notice.setAttribute("role", "status");
    notice.setAttribute("aria-live", "polite");

    const listEl = document.createElement("ul");
    listEl.className = "mediaList";

    const emptyEl = document.createElement("p");
    emptyEl.className = "muted listEmpty hidden";

    container.appendChild(offlineBanner);
    container.appendChild(toolbar);
    container.appendChild(notice);
    container.appendChild(listEl);
    container.appendChild(emptyEl);

    root.replaceChildren(container);

    els.offlineBanner = offlineBanner;
    els.offlineTitle = offlineTitle;
    els.offlineText = offlineText;
    els.refreshBtn = refreshBtn;
    els.notice = notice;
    els.listEl = listEl;
    els.emptyEl = emptyEl;
  }

  function setNotice(text, isError = false) {
    if (!mounted) return;
    els.notice.textContent = text || "";
    if (!text) {
      els.notice.className = "notice hidden";
    } else {
      els.notice.className = isError ? "notice noticeError" : "notice";
    }
  }

  function updateHeaderState() {
    if (!mounted) return;
    if (!state.signedIn) {
      els.offlineBanner.hidden = false;
      els.offlineTitle.textContent = "尚未登录账号";
      els.offlineText.textContent = "请先登录账号并连接在线电脑，再查看媒体任务。";
      els.refreshBtn.disabled = true;
      return;
    }
    if (!state.connected) {
      els.offlineBanner.hidden = false;
      els.offlineTitle.textContent = "尚未连接电脑";
      els.offlineText.textContent = "请先在「连接」页选择在线电脑。";
      els.refreshBtn.disabled = true;
      return;
    }
    if (!state.online) {
      els.offlineBanner.hidden = false;
      els.offlineTitle.textContent = "电脑当前离线或不可达";
      els.offlineText.textContent = state.offlineMessage || "电脑暂时离线，恢复连接后可继续刷新或导出产物。";
      els.refreshBtn.disabled = false;
      return;
    }
    if (!state.directory) {
      els.offlineBanner.hidden = false;
      els.offlineTitle.textContent = "尚未获取工作区路径";
      els.offlineText.textContent = "请稍候或重新连接电脑以读取 Coda 工作区目录。";
      els.refreshBtn.disabled = true;
      return;
    }
    els.offlineBanner.hidden = true;
    if (!state.loading) {
      els.refreshBtn.disabled = false;
    }
  }

  async function loadAssetBlob(relPath, mimeTypeHint) {
    if (!canFetch()) {
      throw new ApiError("电脑当前离线或未连接", { status: 503, isOffline: true });
    }
    const key = cacheKey(relPath);
    const cached = state.blobCache.get(key);
    if (cached) return cached;

    const existing = state.blobPending.get(key);
    if (existing) return existing;

    if (!state.previewAbort) {
      state.previewAbort = new AbortController();
    }
    const controller = state.previewAbort;
    const expectedDeviceId = state.deviceId;
    const directory = state.directory;

    const taskPromise = (async () => {
      const rawBlob = await readWorkspaceBlob(directory, relPath, { signal: controller.signal });
      const blob = (!rawBlob.type && mimeTypeHint)
        ? new Blob([rawBlob], { type: mimeTypeHint })
        : rawBlob;
      if (state.deviceId !== expectedDeviceId || controller.signal.aborted) {
        const abortErr = new Error("Aborted");
        abortErr.name = "AbortError";
        throw abortErr;
      }
      const url = URL.createObjectURL(blob);
      const entry = { url, blob, mimeType: blob.type || mimeTypeHint || "application/octet-stream" };
      state.blobCache.set(key, entry);
      onActivity();
      return entry;
    })();

    state.blobPending.set(key, taskPromise);
    try {
      return await taskPromise;
    } finally {
      if (state.blobPending.get(key) === taskPromise) {
        state.blobPending.delete(key);
      }
    }
  }

  async function handleExportAsset(asset, task, triggerBtn) {
    const key = cacheKey(asset.path);
    if (state.exportKeys.has(key)) return;
    if (!canFetch() && !state.blobCache.has(key)) {
      onShowToast("电脑当前离线，无法读取完整文件", true);
      return;
    }

    state.exportKeys.add(key);
    setButtonBusy(triggerBtn, true);
    const prevLabel = triggerBtn.textContent;
    triggerBtn.textContent = "导出中…";

    try {
      let blob;
      let mimeType = asset.mimeType || "application/octet-stream";
      const cached = state.blobCache.get(key);
      if (cached && cached.blob) {
        blob = cached.blob;
        mimeType = cached.mimeType || mimeType;
      } else {
        const rawBlob = await readWorkspaceBlob(state.directory, asset.path);
        blob = (!rawBlob.type && asset.mimeType)
          ? new Blob([rawBlob], { type: asset.mimeType })
          : rawBlob;
        mimeType = blob.type || mimeType;
      }

      const fileName = buildExportFileName(asset, task);
      let shared = false;
      if (typeof navigator.share === "function" && typeof File === "function") {
        const file = new File([blob], fileName, { type: mimeType });
        if (typeof navigator.canShare === "function" && navigator.canShare({ files: [file] })) {
          try {
            await navigator.share({ files: [file], title: fileName });
            shared = true;
          } catch (shareErr) {
            if (shareErr && shareErr.name === "AbortError") {
              return;
            }
            throw shareErr;
          }
        }
      }

      if (!shared) {
        const tmpUrl = URL.createObjectURL(blob);
        const anchor = document.createElement("a");
        anchor.href = tmpUrl;
        anchor.download = fileName;
        anchor.rel = "noopener";
        anchor.style.display = "none";
        document.body.appendChild(anchor);
        anchor.click();
        anchor.remove();
        window.setTimeout(() => {
          try {
            URL.revokeObjectURL(tmpUrl);
          } catch {
            // ignore
          }
        }, 60000);
        onShowToast(`已开始导出「${fileName}」`);
      }
    } catch (err) {
      if (err && err.name === "AbortError") return;
      if (err instanceof ApiError && err.isAuthError) {
        onNeedReconnect("auth");
        return;
      }
      if (err instanceof ApiError && err.isOffline) {
        onNeedReconnect("offline-detected", err.message);
        onShowToast(err.message, true);
        return;
      }
      onShowToast(`导出失败：${err && err.message ? err.message : "无法导出文件"}`, true);
    } finally {
      state.exportKeys.delete(key);
      setButtonBusy(triggerBtn, false);
      triggerBtn.textContent = prevLabel;
    }
  }

  async function handleCancelTask(task, triggerBtn) {
    const taskId = getTaskId(task);
    if (!taskId || state.actionTaskIds.has(taskId) || !canFetch()) return;
    state.actionTaskIds.add(taskId);
    setButtonBusy(triggerBtn, true);
    try {
      await cancelMediaTasks(state.directory, [taskId]);
      onShowToast("已请求取消任务");
      await refreshTasks({ silent: true, syncStatus: false });
    } catch (err) {
      if (err instanceof ApiError && err.isAuthError) {
        onNeedReconnect("auth");
        return;
      }
      if (err instanceof ApiError && err.isOffline) {
        onNeedReconnect("offline-detected", err.message);
      }
      onShowToast(`取消任务失败：${err && err.message ? err.message : "请求失败"}`, true);
    } finally {
      state.actionTaskIds.delete(taskId);
      setButtonBusy(triggerBtn, false);
    }
  }

  async function handleRecoverTask(task, triggerBtn) {
    const taskId = getTaskId(task);
    if (!taskId || state.actionTaskIds.has(taskId) || !canFetch()) return;
    state.actionTaskIds.add(taskId);
    setButtonBusy(triggerBtn, true);
    try {
      await recoverMediaTask(state.directory, taskId);
      onShowToast("已发起音乐任务恢复");
      await refreshTasks({ silent: true, syncStatus: false });
    } catch (err) {
      if (err instanceof ApiError && err.isAuthError) {
        onNeedReconnect("auth");
        return;
      }
      if (err instanceof ApiError && err.isOffline) {
        onNeedReconnect("offline-detected", err.message);
      }
      onShowToast(`恢复任务失败：${err && err.message ? err.message : "请求失败"}`, true);
    } finally {
      state.actionTaskIds.delete(taskId);
      setButtonBusy(triggerBtn, false);
    }
  }

  function mountMediaPreviewElement(slot, kind, entry, altText) {
    slot.replaceChildren();
    if (kind === "image") {
      const img = document.createElement("img");
      img.className = "mediaPreviewImg";
      img.src = entry.url;
      img.alt = altText;
      img.loading = "lazy";
      slot.appendChild(img);
      return;
    }
    if (kind === "video") {
      const video = document.createElement("video");
      video.className = "mediaPreviewVideo";
      video.src = entry.url;
      video.controls = true;
      video.playsInline = true;
      video.setAttribute("playsinline", "");
      video.preload = "metadata";
      slot.appendChild(video);
      return;
    }
    if (kind === "audio") {
      const audio = document.createElement("audio");
      audio.className = "mediaPreviewAudio";
      audio.src = entry.url;
      audio.controls = true;
      audio.preload = "metadata";
      slot.appendChild(audio);
    }
  }

  function renderAssetCard(asset, task) {
    const card = document.createElement("div");
    card.className = "mediaAssetCard";

    const kind = resolveAssetKind(asset, task);
    const key = cacheKey(asset.path);
    const cached = state.blobCache.get(key);
    const titleText = (asset.music && typeof asset.music.title === "string" && asset.music.title.trim())
      || asset.path.split("/").pop()
      || asset.path;

    const previewSlot = document.createElement("div");
    previewSlot.className = "mediaAssetPreview";

    const mountLoadButton = (labelText) => {
      previewSlot.replaceChildren();
      const loadBtn = document.createElement("button");
      loadBtn.type = "button";
      loadBtn.className = "btn";
      loadBtn.textContent = labelText;
      loadBtn.disabled = !canFetch();
      loadBtn.addEventListener("click", async () => {
        setButtonBusy(loadBtn, true);
        loadBtn.textContent = "加载中…";
        try {
          const entry = await loadAssetBlob(asset.path, asset.mimeType);
          mountMediaPreviewElement(previewSlot, kind, entry, titleText);
        } catch (err) {
          if (err && err.name === "AbortError") return;
          if (err instanceof ApiError && err.isAuthError) {
            onNeedReconnect("auth");
            return;
          }
          if (err instanceof ApiError && err.isOffline) {
            onNeedReconnect("offline-detected", err.message);
          }
          mountLoadButton("预览加载失败，点击重试");
        }
      });
      previewSlot.appendChild(loadBtn);
    };

    if (kind === "image" || kind === "video" || kind === "audio") {
      if (cached) {
        mountMediaPreviewElement(previewSlot, kind, cached, titleText);
      } else if (kind === "image" && canFetch()) {
        const hint = document.createElement("span");
        hint.className = "attachmentThumbHint";
        hint.textContent = "正在加载图片预览…";
        previewSlot.appendChild(hint);
        loadAssetBlob(asset.path, asset.mimeType)
          .then((entry) => {
            if (!previewSlot.isConnected) return;
            mountMediaPreviewElement(previewSlot, "image", entry, titleText);
          })
          .catch((err) => {
            if (!previewSlot.isConnected || (err && err.name === "AbortError")) return;
            mountLoadButton("重新加载图片");
          });
      } else {
        const loadLabel = kind === "video"
          ? "加载视频预览"
          : kind === "audio"
            ? "加载音频预览"
            : "加载图片预览";
        mountLoadButton(loadLabel);
      }
      card.appendChild(previewSlot);
    }

    const footer = document.createElement("div");
    footer.className = "mediaAssetFooter";

    const meta = document.createElement("div");
    meta.className = "mediaAssetMeta";

    const titleEl = document.createElement("span");
    titleEl.className = "mediaAssetTitle";
    titleEl.textContent = titleText;
    meta.appendChild(titleEl);

    const subParts = [];
    if (asset.music && asset.music.duration) {
      const dur = formatDuration(asset.music.duration);
      if (dur) subParts.push(dur);
    }
    if (asset.mimeType) subParts.push(asset.mimeType);
    if (subParts.length > 0) {
      const subEl = document.createElement("span");
      subEl.className = "deviceSub";
      subEl.textContent = subParts.join(" · ");
      meta.appendChild(subEl);
    }

    const exportBtn = document.createElement("button");
    exportBtn.type = "button";
    exportBtn.className = "btn btnPrimary";
    exportBtn.textContent = "导出";
    exportBtn.setAttribute("aria-label", `导出 ${titleText}`);
    exportBtn.disabled = (!canFetch() && !cached) || state.exportKeys.has(key);
    exportBtn.addEventListener("click", () => handleExportAsset(asset, task, exportBtn));

    footer.appendChild(meta);
    footer.appendChild(exportBtn);
    card.appendChild(footer);

    return card;
  }

  function renderTaskList() {
    if (!mounted) return;
    updateHeaderState();
    els.listEl.replaceChildren();

    if (!state.signedIn || !state.connected) {
      els.emptyEl.classList.remove("hidden");
      els.emptyEl.textContent = !state.signedIn
        ? "请先登录账号并连接电脑。"
        : "尚未连接电脑，请前往「连接」页选择在线电脑。";
      return;
    }

    if (state.tasks.length === 0) {
      els.emptyEl.classList.remove("hidden");
      els.emptyEl.textContent = state.loading
        ? "正在加载媒体任务…"
        : state.loadedOnce
          ? "当前工作区暂无媒体任务。"
          : "点击「刷新」加载媒体任务。";
      return;
    }

    els.emptyEl.classList.add("hidden");

    for (const task of state.tasks) {
      const li = document.createElement("li");
      li.className = "mediaCard";

      const header = document.createElement("div");
      header.className = "mediaCardHeader";

      const badgeGroup = document.createElement("div");
      badgeGroup.className = "mediaBadgeGroup";

      const kindBadge = document.createElement("span");
      kindBadge.className = "badge";
      kindBadge.textContent = getTaskKindLabel(task);
      badgeGroup.appendChild(kindBadge);

      const taskState = getTaskState(task);
      const statusMeta = statusMetaMap[taskState] || statusMetaMap.unknown;
      const statusBadge = document.createElement("span");
      statusBadge.className = `badge ${statusMeta.cls}`;
      statusBadge.textContent = statusMeta.label;
      badgeGroup.appendChild(statusBadge);

      if (typeof task.modelId === "string" && task.modelId.trim()) {
        const modelBadge = document.createElement("span");
        modelBadge.className = "badge";
        modelBadge.textContent = task.modelId.trim();
        badgeGroup.appendChild(modelBadge);
      }

      const timeEl = document.createElement("span");
      timeEl.className = "mediaTime";
      timeEl.textContent = task.createdAt ? formatRelativeTime(task.createdAt) : "";

      header.appendChild(badgeGroup);
      header.appendChild(timeEl);
      li.appendChild(header);

      const promptText = typeof task.prompt === "string" ? task.prompt.trim() : "";
      if (promptText) {
        const promptEl = document.createElement("p");
        promptEl.className = "mediaPrompt";
        promptEl.textContent = promptText;
        li.appendChild(promptEl);
      }

      const errMsg = getTaskErrorMessage(task);
      if (errMsg) {
        const errEl = document.createElement("p");
        errEl.className = "mediaError";
        errEl.textContent = errMsg;
        li.appendChild(errEl);
      }

      const taskId = getTaskId(task);
      const canCancel = activeTaskStates.has(taskState);
      const canRecover = task.kind === "music" && (taskState === "unknown" || taskState === "failed");

      if (canCancel || canRecover) {
        const actions = document.createElement("div");
        actions.className = "mediaActions";

        if (canCancel) {
          const cancelBtn = document.createElement("button");
          cancelBtn.type = "button";
          cancelBtn.className = "btn btnDanger";
          cancelBtn.textContent = "取消任务";
          cancelBtn.disabled = !canFetch() || state.actionTaskIds.has(taskId);
          cancelBtn.addEventListener("click", () => handleCancelTask(task, cancelBtn));
          actions.appendChild(cancelBtn);
        }

        if (canRecover) {
          const recoverBtn = document.createElement("button");
          recoverBtn.type = "button";
          recoverBtn.className = "btn btnPrimary";
          recoverBtn.textContent = "恢复音乐任务";
          recoverBtn.disabled = !canFetch() || state.actionTaskIds.has(taskId);
          recoverBtn.addEventListener("click", () => handleRecoverTask(task, recoverBtn));
          actions.appendChild(recoverBtn);
        }

        li.appendChild(actions);
      }

      const { assets, texts } = extractTaskOutputs(task);
      if (assets.length > 0) {
        const assetsWrap = document.createElement("div");
        assetsWrap.className = "mediaAssets";
        for (const asset of assets) {
          assetsWrap.appendChild(renderAssetCard(asset, task));
        }
        li.appendChild(assetsWrap);
      }

      if (texts.length > 0) {
        const textsWrap = document.createElement("div");
        textsWrap.className = "mediaAssets";
        for (const item of texts) {
          const block = document.createElement("div");
          block.className = "mediaAssetCard";
          if (item.title) {
            const t = document.createElement("span");
            t.className = "mediaAssetTitle";
            t.textContent = item.title;
            block.appendChild(t);
          }
          const pre = document.createElement("pre");
          pre.className = "textPreviewContent";
          pre.textContent = item.text;
          block.appendChild(pre);
          textsWrap.appendChild(block);
        }
        li.appendChild(textsWrap);
      }

      els.listEl.appendChild(li);
    }
  }

  async function syncActiveTaskStatuses(signal) {
    if (!canFetch()) return;
    const generalIds = [];
    const musicIds = [];
    for (const task of state.tasks) {
      if (!activeTaskStates.has(getTaskState(task))) continue;
      const id = getTaskId(task);
      if (!id) continue;
      if (task.kind === "music") {
        musicIds.push(id);
      } else {
        generalIds.push(id);
      }
    }

    const calls = [];
    if (generalIds.length > 0) {
      calls.push(getMediaTaskStatus(state.directory, generalIds, { signal }));
    }
    if (musicIds.length > 0) {
      calls.push(getMediaTaskStatus(state.directory, musicIds, { kind: "music", signal }));
    }
    if (calls.length > 0) {
      await Promise.all(calls);
    }
  }

  async function refreshTasks(opts = {}) {
    ensureMounted();
    if (!canFetch()) {
      renderTaskList();
      return;
    }
    if (state.loading) return;

    if (state.fetchAbort) {
      state.fetchAbort.abort();
    }
    const controller = new AbortController();
    state.fetchAbort = controller;
    const expectedDeviceId = state.deviceId;
    state.loading = true;
    if (!opts.silent) {
      setButtonBusy(els.refreshBtn, true);
      setNotice("");
    }

    try {
      if (opts.syncStatus && state.tasks.length > 0) {
        await syncActiveTaskStatuses(controller.signal).catch((err) => {
          if (err && err.name === "AbortError") throw err;
        });
      }
      const list = await listMediaTasks(state.directory, {
        limit: defaultTaskLimit,
        offset: 0,
        signal: controller.signal,
      });
      if (controller.signal.aborted || state.deviceId !== expectedDeviceId) return;
      state.tasks = Array.isArray(list) ? list : [];
      state.loadedOnce = true;
      setNotice("");
      onActivity();
      renderTaskList();
    } catch (err) {
      if (err && err.name === "AbortError") return;
      if (err instanceof ApiError && err.isAuthError) {
        onNeedReconnect("auth");
        return;
      }
      if (err instanceof ApiError && err.isOffline) {
        onNeedReconnect("offline-detected", err.message);
        renderTaskList();
        return;
      }
      if (!opts.silent) {
        setNotice(`加载媒体任务失败：${err && err.message ? err.message : "请求失败"}`, true);
      }
      renderTaskList();
    } finally {
      if (state.fetchAbort === controller) {
        state.fetchAbort = null;
      }
      state.loading = false;
      if (!opts.silent) {
        setButtonBusy(els.refreshBtn, false);
      }
      syncPolling();
    }
  }

  function applyContext(params = {}) {
    const nextDeviceId = typeof params.deviceId === "string" ? params.deviceId : "";
    const deviceChanged = nextDeviceId !== state.deviceId;
    if (deviceChanged) {
      stopPolling();
      abortInFlight();
      revokeAllObjectUrls();
      state.tasks = [];
      state.loadedOnce = false;
      state.actionTaskIds.clear();
      state.exportKeys.clear();
    }

    state.signedIn = Boolean(params.signedIn);
    state.connected = Boolean(params.connected);
    state.online = Boolean(params.online);
    state.deviceId = nextDeviceId;
    state.directory = typeof params.directory === "string" ? params.directory : "";
    state.offlineMessage = typeof params.offlineMessage === "string" ? params.offlineMessage : "";

    if (!state.signedIn || !state.connected || !state.online) {
      stopPolling();
    }
  }

  async function open(params = {}) {
    ensureMounted();
    applyContext(params);
    state.active = true;
    renderTaskList();
    if (canFetch()) {
      await refreshTasks({ silent: false, syncStatus: state.loadedOnce });
    }
    syncPolling();
  }

  function setContext(params = {}) {
    applyContext(params);
    if (mounted && state.active) {
      renderTaskList();
      syncPolling();
    }
  }

  function close() {
    state.active = false;
    stopPolling();
    abortInFlight();
  }

  function reset() {
    state.active = false;
    stopPolling();
    abortInFlight();
    revokeAllObjectUrls();
    state.signedIn = false;
    state.connected = false;
    state.online = false;
    state.deviceId = "";
    state.directory = "";
    state.offlineMessage = "";
    state.tasks = [];
    state.loadedOnce = false;
    state.actionTaskIds.clear();
    state.exportKeys.clear();
    if (mounted) {
      setNotice("");
      renderTaskList();
    }
  }

  function handleForegroundResume() {
    if (document.visibilityState !== "visible") {
      stopPolling();
      abortInFlight();
      return;
    }
    if (!state.active || !canFetch()) return;
    refreshTasks({ silent: true, syncStatus: true });
    syncPolling();
  }

  return {
    open,
    setContext,
    close,
    reset,
    handleForegroundResume,
  };
}

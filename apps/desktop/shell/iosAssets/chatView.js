import {
  answerAgentQuestion,
  getAgentSession,
  readWorkspaceBlob,
  readWorkspaceTextSnapshot,
  saveBotModel,
  uploadChatAttachment,
} from "./api.js";
import {
  formatByteSize,
  formatRelativeTime,
  isImageAttachment,
  isTextPreviewable,
  renderSafeMarkdown,
} from "./format.js";
import {
  confirmPendingSend,
  loadPendingSends,
  reconcilePendingSends,
  recordPendingSend,
  removePendingSend,
} from "./pendingSends.js";
import { stopBotTurn, streamBotTurn } from "./stream.js";

const maxAttachmentBytes = 60 * 1024 * 1024;
const pollIntervalMs = 2000;
const maxArgsPreviewChars = 360;
const maxResultPreviewChars = 800;

function createUuid() {
  if (globalThis.crypto && typeof globalThis.crypto.randomUUID === "function") {
    return globalThis.crypto.randomUUID();
  }
  const bytes = new Uint8Array(16);
  if (globalThis.crypto && typeof globalThis.crypto.getRandomValues === "function") {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i += 1) {
      bytes[i] = Math.floor(Math.random() * 256);
    }
  }
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

function getModelId(model) {
  if (!model || typeof model !== "object") return "";
  if (typeof model.modelId === "string" && model.modelId) return model.modelId;
  if (typeof model.id === "string" && model.id) return model.id;
  return "";
}

function getModelLabel(model) {
  if (!model || typeof model !== "object") return "";
  return model.label || model.name || getModelId(model);
}

const legacyUuidSuffixPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

function isOfflineCustomModelId(modelId) {
  return typeof modelId === "string" && modelId.startsWith("custom:");
}

function parseLegacyUuidModelId(modelId) {
  if (typeof modelId !== "string" || !modelId.trim() || isOfflineCustomModelId(modelId)) return "";
  const trimmed = modelId.trim();
  const at = trimmed.lastIndexOf("@");
  if (at <= 0 || at === trimmed.length - 1) return "";
  return legacyUuidSuffixPattern.test(trimmed.slice(at + 1)) ? trimmed.slice(0, at) : "";
}

function resolveOnlineModelEntry(modelId, list) {
  if (!modelId || !Array.isArray(list) || list.length === 0) return null;
  const exact = list.find((item) => item.id === modelId);
  if (exact) return exact;
  const base = parseLegacyUuidModelId(modelId);
  if (!base) return null;
  return list.find((item) => item.isPrimary === true && (item.upstreamModelId === base || item.id === base))
    || list.find((item) => item.id === base)
    || null;
}

function filterOnlineModels(models) {
  if (!Array.isArray(models)) return [];
  const seen = new Set();
  const list = [];
  for (const item of models) {
    if (!item || typeof item !== "object") continue;
    if (item.customProviderId || item.offline) continue;
    const id = getModelId(item);
    if (!id || isOfflineCustomModelId(id) || seen.has(id)) continue;
    seen.add(id);
    list.push({
      id,
      label: getModelLabel(item),
      providerLabel: typeof item.providerLabel === "string" ? item.providerLabel : "",
      isPrimary: item.isPrimary === true,
      upstreamModelId: typeof item.upstreamModelId === "string" ? item.upstreamModelId : "",
    });
  }
  return list;
}

function truncateText(text, maxLen) {
  const str = String(text ?? "");
  if (str.length <= maxLen) return str;
  return `${str.slice(0, maxLen)}…`;
}

function formatCompactJson(value, maxLen) {
  if (value === undefined || value === null) return "";
  if (typeof value === "string") return truncateText(value, maxLen);
  try {
    return truncateText(JSON.stringify(value, null, 2), maxLen);
  } catch {
    return truncateText(String(value), maxLen);
  }
}

function toolStatusClass(status) {
  if (status === "running") return "toolStatus toolStatusRunning";
  if (status === "success" || status === "done") return "toolStatus toolStatusDone";
  return "toolStatus toolStatusError";
}

function toolStatusLabel(status) {
  if (status === "running") return "执行中";
  if (status === "success" || status === "done") return "已完成";
  if (status === "interrupted") return "已中断";
  return "失败";
}

function makeScopeKey(directory, botFile) {
  return `${directory || ""}\0${botFile || ""}`;
}

function extractReceiptSet(receipts) {
  const set = new Set();
  if (!Array.isArray(receipts)) return set;
  for (const item of receipts) {
    if (typeof item === "string" && item) {
      set.add(item);
    } else if (item && typeof item === "object" && typeof item.clientRequestId === "string") {
      set.add(item.clientRequestId);
    }
  }
  return set;
}

export function createChatView(options = {}) {
  const root = options.root;
  const onBack = typeof options.onBack === "function" ? options.onBack : () => {};
  const onNeedReconnect = typeof options.onNeedReconnect === "function" ? options.onNeedReconnect : () => {};
  const onSessionActivity = typeof options.onSessionActivity === "function" ? options.onSessionActivity : () => {};

  let viewSeq = 0;
  let refreshSeq = 0;
  let currentDirectory = "";
  let currentBot = null;
  let onlineModels = [];
  let gatewayUnavailable = false;
  let defaultModelId = "";
  let selectedModelId = "";
  let userPickedModel = false;
  let savingModel = false;

  let isOnline = true;
  let connectionMessage = "";
  let detached = false;
  let syncing = false;
  let sessionRunning = false;
  let messages = [];
  let requestReceipts = [];
  let pendingList = [];
  let lastSessionFingerprint = "";

  let streamAbortController = null;
  let streamActive = false;
  let liveTurn = null;
  let submitting = false;
  let stopping = false;
  let pollTimer = null;
  let pollInFlight = false;
  let imageLoadAbortController = null;

  const draftFiles = [];
  const imageUrlCache = new Map();
  const imageLoadInFlight = new Map();
  const textPreviewCache = new Map();
  const answeringCallIds = new Set();
  const questionDrafts = new Map();
  const pendingBusyIds = new Set();

  // DOM refs initialized when mounted
  let titleEl = null;
  let statusBadgeEl = null;
  let refreshBtnEl = null;
  let modelSelectEl = null;
  let modelNoticeEl = null;
  let bannerEl = null;
  let noticeEl = null;
  let messagesEl = null;
  let attachmentDraftEl = null;
  let fileInputEl = null;
  let attachBtnEl = null;
  let composerInputEl = null;
  let sendBtnEl = null;
  let stopBtnEl = null;

  function scopeKey() {
    return currentBot ? makeScopeKey(currentDirectory, currentBot.file) : "";
  }

  function revokeAllObjectUrls() {
    if (imageLoadAbortController) {
      imageLoadAbortController.abort();
      imageLoadAbortController = null;
    }
    for (const url of imageUrlCache.values()) {
      try {
        URL.revokeObjectURL(url);
      } catch {
        // ignore revoke failures
      }
    }
    imageUrlCache.clear();
    imageLoadInFlight.clear();
  }

  function stopPolling() {
    if (pollTimer !== null) {
      globalThis.clearTimeout(pollTimer);
      pollTimer = null;
    }
  }

  function abortStreamReader() {
    if (streamAbortController) {
      streamAbortController.abort();
      streamAbortController = null;
    }
    streamActive = false;
    liveTurn = null;
  }

  function setNotice(text, isError = false) {
    if (!noticeEl) return;
    noticeEl.textContent = text || "";
    noticeEl.className = isError ? "notice noticeError chatNotice" : "notice chatNotice";
  }

  function updateStatusUi() {
    if (!statusBadgeEl || !bannerEl || !sendBtnEl || !stopBtnEl || !attachBtnEl || !modelSelectEl) return;

    if (!isOnline) {
      statusBadgeEl.textContent = "离线";
      statusBadgeEl.className = "badge chatStatusBadge chatStatusOffline";
    } else if (detached || syncing) {
      statusBadgeEl.textContent = "同步中";
      statusBadgeEl.className = "badge chatStatusBadge chatStatusSyncing";
    } else if (sessionRunning || streamActive) {
      statusBadgeEl.textContent = "执行中";
      statusBadgeEl.className = "badge chatStatusBadge chatStatusRunning";
    } else {
      statusBadgeEl.textContent = "";
      statusBadgeEl.className = "badge chatStatusBadge hidden";
    }

    if (!isOnline) {
      bannerEl.textContent = connectionMessage
        ? `电脑目前离线，仅显示已同步历史（不降级为本机回答） · ${connectionMessage}`
        : "电脑目前离线，仅显示已同步历史（不降级为本机回答）";
      bannerEl.className = "chatBanner chatBannerOffline";
    } else if (detached) {
      bannerEl.textContent = "连接曾中断，正在核对电脑端最新进度…";
      bannerEl.className = "chatBanner chatBannerDetached";
    } else {
      bannerEl.textContent = "";
      bannerEl.className = "chatBanner hidden";
    }

    const resolvedSelected = resolveOnlineModelEntry(selectedModelId, onlineModels);
    const isModelOffline = Boolean(
      selectedModelId
      && !isOfflineCustomModelId(selectedModelId)
      && !gatewayUnavailable
      && onlineModels.length > 0
      && !resolvedSelected,
    );
    const canSend = Boolean(
      currentBot
      && isOnline
      && !submitting
      && selectedModelId
      && !isOfflineCustomModelId(selectedModelId)
      && !isModelOffline
      && (draftFiles.length > 0 || (composerInputEl && composerInputEl.value.trim().length > 0)),
    );
    sendBtnEl.disabled = !canSend;
    sendBtnEl.setAttribute("aria-busy", submitting ? "true" : "false");

    const showStop = Boolean(currentBot && (sessionRunning || streamActive));
    stopBtnEl.className = showStop ? "btn btnDanger stopBtn" : "btn btnDanger stopBtn hidden";
    stopBtnEl.disabled = !isOnline || stopping;
    stopBtnEl.setAttribute("aria-busy", stopping ? "true" : "false");

    attachBtnEl.disabled = !isOnline || submitting;
    modelSelectEl.disabled = !isOnline || savingModel || !currentBot;
    if (refreshBtnEl) {
      refreshBtnEl.disabled = !currentBot || syncing;
      refreshBtnEl.setAttribute("aria-busy", syncing ? "true" : "false");
    }
  }

  function renderModelSelect() {
    if (!modelSelectEl || !modelNoticeEl) return;
    modelSelectEl.replaceChildren();

    const placeholder = document.createElement("option");
    placeholder.value = "";
    placeholder.textContent = onlineModels.length > 0 ? "请选择账号模型" : "暂无可用账号模型";
    modelSelectEl.appendChild(placeholder);

    const resolvedSelected = resolveOnlineModelEntry(selectedModelId, onlineModels);
    const isModelOffline = Boolean(
      selectedModelId
      && !isOfflineCustomModelId(selectedModelId)
      && !gatewayUnavailable
      && onlineModels.length > 0
      && !resolvedSelected,
    );
    if (selectedModelId && !isOfflineCustomModelId(selectedModelId) && !resolvedSelected) {
      const preserved = document.createElement("option");
      preserved.value = selectedModelId;
      preserved.textContent = isModelOffline
        ? `${selectedModelId}（模型已下线，请重选）`
        : `${selectedModelId}（当前配置）`;
      modelSelectEl.appendChild(preserved);
    }

    for (const item of onlineModels) {
      const opt = document.createElement("option");
      opt.value = item.id;
      opt.textContent = item.providerLabel ? `${item.label} · ${item.providerLabel}` : item.label;
      modelSelectEl.appendChild(opt);
    }

    modelSelectEl.value = resolvedSelected
      ? resolvedSelected.id
      : (selectedModelId && !isOfflineCustomModelId(selectedModelId) ? selectedModelId : "");

    if (gatewayUnavailable) {
      modelNoticeEl.textContent = "模型网关暂不可用，无法刷新账号模型列表（保持当前配置，不会自动切换模型）。";
      modelNoticeEl.className = "notice noticeError chatModelNotice";
    } else if (isModelOffline) {
      modelNoticeEl.textContent = "当前配置的模型已下线，请重新选择可用模型。";
      modelNoticeEl.className = "notice noticeError chatModelNotice";
    } else if (currentBot && isOfflineCustomModelId(currentBot.modelId) && !selectedModelId) {
      modelNoticeEl.textContent = "此 Coda 当前配置为离线自定义模型，接力对话请先选择线上账号模型。";
      modelNoticeEl.className = "notice chatModelNotice";
    } else {
      modelNoticeEl.textContent = "";
      modelNoticeEl.className = "notice chatModelNotice hidden";
    }

    updateStatusUi();
  }

  function renderDraftAttachments() {
    if (!attachmentDraftEl) return;
    attachmentDraftEl.replaceChildren();
    if (draftFiles.length === 0) {
      attachmentDraftEl.className = "attachmentDraftList hidden";
      updateStatusUi();
      return;
    }
    attachmentDraftEl.className = "attachmentDraftList";
    draftFiles.forEach((file, index) => {
      const chip = document.createElement("div");
      chip.className = "attachmentDraftItem";

      const label = document.createElement("span");
      label.className = "attachmentDraftName";
      label.textContent = `${file.name} (${formatByteSize(file.size)})`;

      const removeBtn = document.createElement("button");
      removeBtn.type = "button";
      removeBtn.className = "attachmentDraftRemove";
      removeBtn.setAttribute("aria-label", `移除附件 ${file.name}`);
      removeBtn.textContent = "×";
      removeBtn.disabled = submitting;
      removeBtn.addEventListener("click", () => {
        draftFiles.splice(index, 1);
        renderDraftAttachments();
      });

      chip.appendChild(label);
      chip.appendChild(removeBtn);
      attachmentDraftEl.appendChild(chip);
    });
    updateStatusUi();
  }

  function isNearBottom(el) {
    if (!el) return true;
    return el.scrollHeight - el.scrollTop - el.clientHeight < 96;
  }

  function scrollToBottom(el) {
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }

  function requestImageThumbnail(relPath, imgEl, fallbackEl) {
    if (!currentDirectory || !relPath) return;
    const cacheKey = `${currentDirectory}\0${relPath}`;
    const cachedUrl = imageUrlCache.get(cacheKey);
    if (cachedUrl) {
      imgEl.src = cachedUrl;
      imgEl.className = "attachmentThumbImg";
      fallbackEl.className = "attachmentThumbHint hidden";
      return;
    }
    const activeSeq = viewSeq;
    const activeDir = currentDirectory;
    let loadPromise = imageLoadInFlight.get(cacheKey);
    if (!loadPromise) {
      if (!imageLoadAbortController) {
        imageLoadAbortController = new AbortController();
      }
      const { signal } = imageLoadAbortController;
      loadPromise = readWorkspaceBlob(activeDir, relPath, { signal })
        .then((blob) => {
          if (activeSeq !== viewSeq || signal.aborted) return null;
          const existing = imageUrlCache.get(cacheKey);
          if (existing) return existing;
          const url = URL.createObjectURL(blob);
          if (activeSeq !== viewSeq || signal.aborted) {
            try {
              URL.revokeObjectURL(url);
            } catch {
              // ignore revoke failures
            }
            return null;
          }
          imageUrlCache.set(cacheKey, url);
          return url;
        })
        .finally(() => {
          if (imageLoadInFlight.get(cacheKey) === loadPromise) {
            imageLoadInFlight.delete(cacheKey);
          }
        });
      imageLoadInFlight.set(cacheKey, loadPromise);
    }

    loadPromise
      .then((url) => {
        if (!url || activeSeq !== viewSeq) return;
        if (imgEl.isConnected) {
          imgEl.src = url;
          imgEl.className = "attachmentThumbImg";
          fallbackEl.className = "attachmentThumbHint hidden";
        }
      })
      .catch((err) => {
        if (activeSeq !== viewSeq || (err && err.name === "AbortError")) return;
        if (err && err.isAuthError) {
          onNeedReconnect("auth");
          return;
        }
        if (fallbackEl.isConnected) {
          fallbackEl.textContent = "图片加载失败";
          fallbackEl.className = "attachmentThumbHint";
        }
      });
  }

  function renderAttachmentList(attachments) {
    const listEl = document.createElement("div");
    listEl.className = "messageAttachments";

    for (const att of attachments) {
      if (!att || typeof att !== "object") continue;
      const name = att.name || att.path || "附件";
      const relPath = att.path || "";
      const mimeType = att.mimeType || "";

      if (relPath && isImageAttachment(mimeType, name)) {
        const card = document.createElement("div");
        card.className = "attachmentThumbCard";

        const img = document.createElement("img");
        img.className = "attachmentThumbImg hidden";
        img.alt = name;

        const hint = document.createElement("span");
        hint.className = "attachmentThumbHint";
        hint.textContent = `加载图片：${name}`;

        const caption = document.createElement("span");
        caption.className = "attachmentThumbCaption";
        caption.textContent = name;

        card.appendChild(img);
        card.appendChild(hint);
        card.appendChild(caption);
        listEl.appendChild(card);

        requestImageThumbnail(relPath, img, hint);
      } else if (relPath && isTextPreviewable(mimeType, name)) {
        const card = document.createElement("div");
        card.className = "attachmentFileCard";

        const row = document.createElement("div");
        row.className = "attachmentFileRow";

        const nameEl = document.createElement("span");
        nameEl.className = "attachmentFileName";
        nameEl.textContent = name;

        const cacheKey = `${currentDirectory}\0${relPath}`;
        const cached = textPreviewCache.get(cacheKey);

        const previewBtn = document.createElement("button");
        previewBtn.type = "button";
        previewBtn.className = "btn attachmentPreviewBtn";
        previewBtn.textContent = cached && cached.open ? "收起预览" : cached && cached.loading ? "读取中…" : "预览内容";
        previewBtn.disabled = Boolean(cached && cached.loading) || (!cached && !isOnline);
        previewBtn.setAttribute("aria-busy", cached && cached.loading ? "true" : "false");

        previewBtn.addEventListener("click", async () => {
          const existing = textPreviewCache.get(cacheKey);
          if (existing && existing.loaded) {
            existing.open = !existing.open;
            renderMessages(false);
            return;
          }
          const activeSeq = viewSeq;
          textPreviewCache.set(cacheKey, { loading: true, loaded: false, open: true, text: "", error: "" });
          renderMessages(false);
          try {
            const snapshot = await readWorkspaceTextSnapshot(currentDirectory, relPath);
            if (activeSeq !== viewSeq) return;
            const text = snapshot && typeof snapshot.text === "string"
              ? snapshot.text
              : typeof snapshot === "string"
                ? snapshot
                : "";
            textPreviewCache.set(cacheKey, { loading: false, loaded: true, open: true, text, error: "" });
          } catch (err) {
            if (activeSeq !== viewSeq) return;
            if (err && err.isAuthError) {
              onNeedReconnect("auth");
              return;
            }
            textPreviewCache.set(cacheKey, {
              loading: false,
              loaded: false,
              open: true,
              text: "",
              error: (err && err.message) || "无法预览文件内容",
            });
          }
          renderMessages(false);
        });

        row.appendChild(nameEl);
        row.appendChild(previewBtn);
        card.appendChild(row);

        if (cached && cached.open) {
          if (cached.error) {
            const errEl = document.createElement("p");
            errEl.className = "notice noticeError";
            errEl.textContent = cached.error;
            card.appendChild(errEl);
          } else if (cached.loaded) {
            const pre = document.createElement("pre");
            pre.className = "textPreviewContent";
            pre.textContent = cached.text;
            card.appendChild(pre);
          }
        }
        listEl.appendChild(card);
      } else {
        const badge = document.createElement("span");
        badge.className = "badge attachmentPlainBadge";
        badge.textContent = name;
        listEl.appendChild(badge);
      }
    }
    return listEl;
  }

  async function submitQuestionResponse(callId, payload, triggerBtn) {
    if (!currentDirectory || !callId || answeringCallIds.has(callId) || !isOnline) return;
    answeringCallIds.add(callId);
    if (triggerBtn) {
      triggerBtn.disabled = true;
      triggerBtn.setAttribute("aria-busy", "true");
    }
    renderMessages(false);
    const activeSeq = viewSeq;
    try {
      await answerAgentQuestion({
        directory: currentDirectory,
        callId,
        ...payload,
      });
      if (activeSeq !== viewSeq) return;
      questionDrafts.delete(callId);
      setNotice("");
      await refreshSession({ silent: true });
      syncPolling();
    } catch (err) {
      if (activeSeq !== viewSeq) return;
      if (err && err.isAuthError) {
        onNeedReconnect("auth");
        return;
      }
      setNotice((err && err.message) || "提交回答失败", true);
    } finally {
      answeringCallIds.delete(callId);
      if (activeSeq === viewSeq) {
        renderMessages(false);
      }
    }
  }

  function renderQuestionCard(question) {
    const callId = question.callId;
    const isBusy = answeringCallIds.has(callId);
    const disabled = !isOnline || isBusy;

    const card = document.createElement("div");
    card.className = "questionCard";

    if (question.title) {
      const heading = document.createElement("div");
      heading.className = "questionTitle";
      heading.textContent = question.title;
      card.appendChild(heading);
    }

    if (question.question) {
      const body = document.createElement("p");
      body.className = "questionText";
      body.textContent = question.question;
      card.appendChild(body);
    }

    if (question.toolArgs && typeof question.toolArgs === "object") {
      const argsPre = document.createElement("pre");
      argsPre.className = "questionToolArgs";
      argsPre.textContent = formatCompactJson(question.toolArgs, maxArgsPreviewChars);
      card.appendChild(argsPre);
    }

    let draft = questionDrafts.get(callId);
    if (!draft) {
      draft = {
        selected: Array.isArray(question.defaultValue) ? [...question.defaultValue] : [],
        values: {},
        freeText: "",
      };
      if (Array.isArray(question.fields)) {
        for (const field of question.fields) {
          if (field && field.field && field.defaultValue !== undefined) {
            draft.values[field.field] = Array.isArray(field.defaultValue)
              ? [...field.defaultValue]
              : field.defaultValue;
          }
        }
      }
      questionDrafts.set(callId, draft);
    }

    if (Array.isArray(question.fields) && question.fields.length > 0) {
      const form = document.createElement("form");
      form.className = "questionForm";
      for (const field of question.fields) {
        if (!field || !field.field) continue;
        const fieldWrap = document.createElement("div");
        fieldWrap.className = "questionField";

        const label = document.createElement("label");
        label.className = "fieldLabel";
        label.textContent = field.required ? `${field.title || field.field} *` : (field.title || field.field);
        fieldWrap.appendChild(label);

        const currentVal = draft.values[field.field];
        if (field.type === "textarea") {
          const area = document.createElement("textarea");
          area.className = "questionInput";
          area.rows = 3;
          area.placeholder = field.placeholder || "";
          area.value = typeof currentVal === "string" ? currentVal : "";
          area.disabled = disabled;
          area.addEventListener("input", () => {
            draft.values[field.field] = area.value;
          });
          fieldWrap.appendChild(area);
        } else if (field.type === "select" && Array.isArray(field.options)) {
          const sel = document.createElement("select");
          sel.className = "select";
          sel.disabled = disabled;
          const emptyOpt = document.createElement("option");
          emptyOpt.value = "";
          emptyOpt.textContent = "请选择";
          sel.appendChild(emptyOpt);
          for (const optVal of field.options) {
            const opt = document.createElement("option");
            opt.value = optVal;
            opt.textContent = optVal;
            sel.appendChild(opt);
          }
          sel.value = typeof currentVal === "string" ? currentVal : "";
          sel.addEventListener("change", () => {
            draft.values[field.field] = sel.value;
          });
          fieldWrap.appendChild(sel);
        } else if (field.type === "radio" && Array.isArray(field.options)) {
          const group = document.createElement("div");
          group.className = "questionChoiceGroup";
          for (const optVal of field.options) {
            const optLabel = document.createElement("label");
            optLabel.className = "questionChoiceLabel";
            const radio = document.createElement("input");
            radio.type = "radio";
            radio.name = `${callId}:${field.field}`;
            radio.value = optVal;
            radio.checked = currentVal === optVal;
            radio.disabled = disabled;
            radio.addEventListener("change", () => {
              if (radio.checked) draft.values[field.field] = optVal;
            });
            const span = document.createElement("span");
            span.textContent = optVal;
            optLabel.appendChild(radio);
            optLabel.appendChild(span);
            group.appendChild(optLabel);
          }
          fieldWrap.appendChild(group);
        } else if (field.type === "checkbox" && Array.isArray(field.options)) {
          const group = document.createElement("div");
          group.className = "questionChoiceGroup";
          const picked = Array.isArray(currentVal) ? new Set(currentVal) : new Set();
          for (const optVal of field.options) {
            const optLabel = document.createElement("label");
            optLabel.className = "questionChoiceLabel";
            const box = document.createElement("input");
            box.type = "checkbox";
            box.checked = picked.has(optVal);
            box.disabled = disabled;
            box.addEventListener("change", () => {
              if (box.checked) picked.add(optVal);
              else picked.delete(optVal);
              draft.values[field.field] = [...picked];
            });
            const span = document.createElement("span");
            span.textContent = optVal;
            optLabel.appendChild(box);
            optLabel.appendChild(span);
            group.appendChild(optLabel);
          }
          fieldWrap.appendChild(group);
        } else if (field.type === "switch") {
          const switchLabel = document.createElement("label");
          switchLabel.className = "questionChoiceLabel";
          const toggle = document.createElement("input");
          toggle.type = "checkbox";
          toggle.checked = Boolean(currentVal);
          toggle.disabled = disabled;
          const span = document.createElement("span");
          span.textContent = toggle.checked ? "开启" : "关闭";
          toggle.addEventListener("change", () => {
            draft.values[field.field] = toggle.checked;
            span.textContent = toggle.checked ? "开启" : "关闭";
          });
          switchLabel.appendChild(toggle);
          switchLabel.appendChild(span);
          fieldWrap.appendChild(switchLabel);
        } else {
          const input = document.createElement("input");
          input.className = "questionInput";
          input.type = field.type === "inputNumber" ? "number" : "text";
          input.placeholder = field.placeholder || "";
          input.value = currentVal !== undefined && currentVal !== null ? String(currentVal) : "";
          input.disabled = disabled;
          input.addEventListener("input", () => {
            if (field.type === "inputNumber") {
              draft.values[field.field] = input.value === "" ? null : Number(input.value);
            } else {
              draft.values[field.field] = input.value;
            }
          });
          fieldWrap.appendChild(input);
        }
        form.appendChild(fieldWrap);
      }

      const actions = document.createElement("div");
      actions.className = "questionActions";

      const submitBtn = document.createElement("button");
      submitBtn.type = "submit";
      submitBtn.className = "btn btnPrimary";
      submitBtn.textContent = isBusy ? "提交中…" : "提交";
      submitBtn.disabled = disabled;
      submitBtn.setAttribute("aria-busy", isBusy ? "true" : "false");

      const skipBtn = document.createElement("button");
      skipBtn.type = "button";
      skipBtn.className = "btn";
      skipBtn.textContent = question.permission ? "拒绝" : "略过";
      skipBtn.disabled = disabled;
      skipBtn.setAttribute("aria-busy", isBusy ? "true" : "false");
      skipBtn.addEventListener("click", () => {
        submitQuestionResponse(callId, question.permission ? { cancelled: true } : { skipped: true }, skipBtn);
      });

      actions.appendChild(submitBtn);
      actions.appendChild(skipBtn);
      form.appendChild(actions);

      form.addEventListener("submit", (event) => {
        event.preventDefault();
        for (const field of question.fields) {
          if (!field || !field.required) continue;
          const val = draft.values[field.field];
          const empty = val === undefined || val === null || val === "" || (Array.isArray(val) && val.length === 0);
          if (empty) {
            setNotice(`请填写必填项：${field.title || field.field}`, true);
            return;
          }
        }
        submitQuestionResponse(callId, { values: { ...draft.values } }, submitBtn);
      });

      card.appendChild(form);
    } else if (Array.isArray(question.options) && question.options.length > 0) {
      const optionsWrap = document.createElement("div");
      optionsWrap.className = "questionOptions";

      if (question.multiple) {
        const selectedSet = new Set(draft.selected);
        for (const opt of question.options) {
          const optBtn = document.createElement("button");
          optBtn.type = "button";
          const isSelected = selectedSet.has(opt);
          optBtn.className = isSelected ? "btn btnPrimary questionOptionBtn" : "btn questionOptionBtn";
          optBtn.textContent = opt;
          optBtn.disabled = disabled;
          optBtn.setAttribute("aria-pressed", isSelected ? "true" : "false");
          optBtn.addEventListener("click", () => {
            if (selectedSet.has(opt)) selectedSet.delete(opt);
            else selectedSet.add(opt);
            draft.selected = [...selectedSet];
            renderMessages(false);
          });
          optionsWrap.appendChild(optBtn);
        }
        card.appendChild(optionsWrap);

        const actions = document.createElement("div");
        actions.className = "questionActions";

        const submitBtn = document.createElement("button");
        submitBtn.type = "button";
        submitBtn.className = "btn btnPrimary";
        submitBtn.textContent = isBusy ? "提交中…" : "提交选择";
        submitBtn.disabled = disabled || draft.selected.length === 0;
        submitBtn.setAttribute("aria-busy", isBusy ? "true" : "false");
        submitBtn.addEventListener("click", () => {
          submitQuestionResponse(callId, { answer: draft.selected.join("、") }, submitBtn);
        });

        const skipBtn = document.createElement("button");
        skipBtn.type = "button";
        skipBtn.className = "btn";
        skipBtn.textContent = question.permission ? "拒绝" : "略过";
        skipBtn.disabled = disabled;
        skipBtn.setAttribute("aria-busy", isBusy ? "true" : "false");
        skipBtn.addEventListener("click", () => {
          submitQuestionResponse(callId, question.permission ? { cancelled: true } : { skipped: true }, skipBtn);
        });

        actions.appendChild(submitBtn);
        actions.appendChild(skipBtn);
        card.appendChild(actions);
      } else {
        for (const opt of question.options) {
          const optBtn = document.createElement("button");
          optBtn.type = "button";
          optBtn.className = "btn btnPrimary questionOptionBtn";
          optBtn.textContent = opt;
          optBtn.disabled = disabled;
          optBtn.setAttribute("aria-busy", isBusy ? "true" : "false");
          optBtn.addEventListener("click", () => {
            submitQuestionResponse(callId, { answer: opt }, optBtn);
          });
          optionsWrap.appendChild(optBtn);
        }
        const skipBtn = document.createElement("button");
        skipBtn.type = "button";
        skipBtn.className = "btn questionOptionBtn";
        skipBtn.textContent = question.permission ? "拒绝" : "略过";
        skipBtn.disabled = disabled;
        skipBtn.setAttribute("aria-busy", isBusy ? "true" : "false");
        skipBtn.addEventListener("click", () => {
          submitQuestionResponse(callId, question.permission ? { cancelled: true } : { skipped: true }, skipBtn);
        });
        optionsWrap.appendChild(skipBtn);
        card.appendChild(optionsWrap);
      }
    } else if (Array.isArray(question.botChoice) && question.botChoice.length > 0) {
      const optionsWrap = document.createElement("div");
      optionsWrap.className = "questionOptions";
      for (const item of question.botChoice) {
        const label = item.label || item.name || item.file;
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "btn btnPrimary questionOptionBtn";
        btn.textContent = label;
        btn.disabled = disabled;
        btn.setAttribute("aria-busy", isBusy ? "true" : "false");
        btn.addEventListener("click", () => {
          submitQuestionResponse(callId, { answer: label }, btn);
        });
        optionsWrap.appendChild(btn);
      }
      const skipBtn = document.createElement("button");
      skipBtn.type = "button";
      skipBtn.className = "btn questionOptionBtn";
      skipBtn.textContent = "略过";
      skipBtn.disabled = disabled;
      skipBtn.addEventListener("click", () => {
        submitQuestionResponse(callId, { skipped: true }, skipBtn);
      });
      optionsWrap.appendChild(skipBtn);
      card.appendChild(optionsWrap);
    } else {
      const input = document.createElement("input");
      input.type = "text";
      input.className = "questionInput";
      input.placeholder = "输入回复…";
      input.value = draft.freeText || "";
      input.disabled = disabled;
      input.addEventListener("input", () => {
        draft.freeText = input.value;
      });
      card.appendChild(input);

      const actions = document.createElement("div");
      actions.className = "questionActions";

      const submitBtn = document.createElement("button");
      submitBtn.type = "button";
      submitBtn.className = "btn btnPrimary";
      submitBtn.textContent = isBusy ? "提交中…" : "提交";
      submitBtn.disabled = disabled;
      submitBtn.setAttribute("aria-busy", isBusy ? "true" : "false");
      submitBtn.addEventListener("click", () => {
        const text = (draft.freeText || "").trim();
        if (!text) {
          setNotice("请输入回复内容", true);
          return;
        }
        submitQuestionResponse(callId, { answer: text }, submitBtn);
      });

      const skipBtn = document.createElement("button");
      skipBtn.type = "button";
      skipBtn.className = "btn";
      skipBtn.textContent = question.permission ? "拒绝" : "略过";
      skipBtn.disabled = disabled;
      skipBtn.addEventListener("click", () => {
        submitQuestionResponse(callId, question.permission ? { cancelled: true } : { skipped: true }, skipBtn);
      });

      actions.appendChild(submitBtn);
      actions.appendChild(skipBtn);
      card.appendChild(actions);
    }

    return card;
  }

  function renderToolPart(tool) {
    const card = document.createElement("div");
    card.className = "toolCard";

    const header = document.createElement("div");
    header.className = "toolHeader";

    const nameEl = document.createElement("span");
    nameEl.className = "toolName";
    nameEl.textContent = tool.name || "工具调用";

    const statusEl = document.createElement("span");
    statusEl.className = toolStatusClass(tool.status);
    statusEl.textContent = toolStatusLabel(tool.status);

    header.appendChild(nameEl);
    header.appendChild(statusEl);
    card.appendChild(header);

    if (tool.args && typeof tool.args === "object" && Object.keys(tool.args).length > 0) {
      const argsText = formatCompactJson(tool.args, maxArgsPreviewChars);
      if (argsText) {
        const argsPre = document.createElement("pre");
        argsPre.className = "toolArgsPreview";
        argsPre.textContent = argsText;
        card.appendChild(argsPre);
      }
    }

    if (tool.result) {
      const resultText = truncateText(tool.result, maxResultPreviewChars);
      const details = document.createElement("details");
      details.className = "toolResultBlock";
      const summary = document.createElement("summary");
      summary.textContent = "执行结果";
      const pre = document.createElement("pre");
      pre.className = "toolResultText";
      pre.textContent = resultText;
      details.appendChild(summary);
      details.appendChild(pre);
      card.appendChild(details);
    }

    if (tool.status === "running" && tool.question && !tool.question.answered && tool.question.callId) {
      card.appendChild(renderQuestionCard(tool.question));
    }

    return card;
  }

  function renderAssistantParts(container, parts, fallbackContent) {
    if (Array.isArray(parts) && parts.length > 0) {
      for (const part of parts) {
        if (!part || typeof part !== "object") continue;
        if (part.type === "thinking") {
          const text = part.content || part.text || "";
          if (!text) continue;
          const details = document.createElement("details");
          details.className = "thinkingBlock";
          const summary = document.createElement("summary");
          summary.textContent = "思考过程";
          const body = document.createElement("div");
          body.className = "thinkingBody";
          body.textContent = text;
          details.appendChild(summary);
          details.appendChild(body);
          container.appendChild(details);
        } else if (part.type === "text") {
          const text = part.content || part.text || "";
          if (!text) continue;
          const md = document.createElement("div");
          md.className = "markdownBody";
          md.appendChild(renderSafeMarkdown(document, text));
          container.appendChild(md);
        } else if (part.type === "tool" && part.tool) {
          container.appendChild(renderToolPart(part.tool));
        }
      }
      return;
    }

    if (fallbackContent) {
      const md = document.createElement("div");
      md.className = "markdownBody";
      md.appendChild(renderSafeMarkdown(document, fallbackContent));
      container.appendChild(md);
    }
  }

  function renderMessageBubble(message) {
    const isUser = message.role === "user";
    const article = document.createElement("article");
    article.className = isUser ? "messageItem messageUser" : "messageItem messageAssistant";

    const meta = document.createElement("div");
    meta.className = "messageMeta";
    const roleLabel = document.createElement("span");
    roleLabel.className = "messageRole";
    roleLabel.textContent = isUser
      ? (message.queued ? "我 · 排队中" : "我")
      : (currentBot && currentBot.name ? currentBot.name : "Coda");
    meta.appendChild(roleLabel);

    if (message.at) {
      const timeLabel = document.createElement("span");
      timeLabel.className = "messageTime";
      timeLabel.textContent = formatRelativeTime(message.at);
      meta.appendChild(timeLabel);
    }
    article.appendChild(meta);

    const body = document.createElement("div");
    body.className = "messageBody";

    if (isUser) {
      let text = typeof message.content === "string" ? message.content : "";
      if (!text && Array.isArray(message.parts)) {
        text = message.parts
          .filter((p) => p && p.type === "text")
          .map((p) => p.content || p.text || "")
          .join("\n");
      }
      if (text) {
        const p = document.createElement("div");
        p.className = "userMessageText";
        p.textContent = text;
        body.appendChild(p);
      }
      if (Array.isArray(message.attachments) && message.attachments.length > 0) {
        body.appendChild(renderAttachmentList(message.attachments));
      }
    } else {
      renderAssistantParts(body, message.parts, message.content);
      if (message.error) {
        const errEl = document.createElement("p");
        errEl.className = "messageError";
        errEl.textContent = message.error;
        body.appendChild(errEl);
      }
      if (message.cancelled) {
        const cancelEl = document.createElement("p");
        cancelEl.className = "muted";
        cancelEl.textContent = "已停止回复";
        body.appendChild(cancelEl);
      }
    }

    article.appendChild(body);
    return article;
  }

  function renderPendingCard(entry) {
    const isBusy = pendingBusyIds.has(entry.clientRequestId);
    const card = document.createElement("div");
    card.className = "pendingSendCard";

    const header = document.createElement("div");
    header.className = "pendingSendHeader";
    const badge = document.createElement("span");
    badge.className = "badge pendingSendBadge";
    badge.textContent = entry.confirmed ? "已送达，等待历史同步" : "待确认是否送达";
    header.appendChild(badge);
    if (entry.createdAt) {
      const time = document.createElement("span");
      time.className = "messageTime";
      time.textContent = formatRelativeTime(entry.createdAt);
      header.appendChild(time);
    }
    card.appendChild(header);

    if (entry.prompt) {
      const text = document.createElement("div");
      text.className = "pendingSendText";
      text.textContent = truncateText(entry.prompt, 240);
      card.appendChild(text);
    }

    if (Array.isArray(entry.attachments) && entry.attachments.length > 0) {
      const attMeta = document.createElement("div");
      attMeta.className = "muted";
      attMeta.textContent = `附件 ${entry.attachments.length} 个：${entry.attachments.map((a) => a.name).join("、")}`;
      card.appendChild(attMeta);
    }

    const actions = document.createElement("div");
    actions.className = "pendingSendActions";

    const checkBtn = document.createElement("button");
    checkBtn.type = "button";
    checkBtn.className = "btn";
    checkBtn.textContent = "立即核对";
    checkBtn.disabled = !isOnline || isBusy || syncing;
    checkBtn.addEventListener("click", async () => {
      await refreshSession({ manual: true });
      syncPolling();
    });

    const resendBtn = document.createElement("button");
    resendBtn.type = "button";
    resendBtn.className = "btn btnPrimary";
    resendBtn.textContent = isBusy ? "核对中…" : "确认未送达，手动重送";
    resendBtn.disabled = !isOnline || isBusy || submitting;
    resendBtn.setAttribute("aria-busy", isBusy ? "true" : "false");
    resendBtn.addEventListener("click", async () => {
      await manualResendPending(entry);
    });

    const discardBtn = document.createElement("button");
    discardBtn.type = "button";
    discardBtn.className = "btn";
    discardBtn.textContent = "舍弃";
    discardBtn.disabled = isBusy;
    discardBtn.addEventListener("click", () => {
      pendingList = removePendingSend(scopeKey(), entry.clientRequestId);
      renderMessages(false);
      syncPolling();
    });

    actions.appendChild(checkBtn);
    actions.appendChild(resendBtn);
    actions.appendChild(discardBtn);
    card.appendChild(actions);

    return card;
  }

  function renderMessages(forceScroll = false) {
    if (!messagesEl) return;
    const shouldScroll = forceScroll || isNearBottom(messagesEl);
    messagesEl.replaceChildren();

    const activeLiveId = liveTurn ? liveTurn.clientRequestId : "";
    const receiptSet = extractReceiptSet(requestReceipts);
    const visiblePending = pendingList.filter((entry) => entry.clientRequestId !== activeLiveId);

    if (messages.length === 0 && !liveTurn && visiblePending.length === 0) {
      const empty = document.createElement("p");
      empty.className = "muted chatEmpty";
      empty.textContent = "暂无历史消息，发送一条消息开始对话。";
      messagesEl.appendChild(empty);
      return;
    }

    for (const msg of messages) {
      messagesEl.appendChild(renderMessageBubble(msg));
    }

    if (liveTurn) {
      if (!receiptSet.has(liveTurn.clientRequestId)) {
        messagesEl.appendChild(renderMessageBubble({
          role: "user",
          content: liveTurn.prompt,
          attachments: liveTurn.attachments,
          queued: liveTurn.append,
        }));
      }
      if (liveTurn.parts.length > 0 || liveTurn.error || liveTurn.cancelled || streamActive) {
        const liveMsg = {
          role: "assistant",
          parts: liveTurn.parts,
          content: "",
          error: liveTurn.error,
          cancelled: liveTurn.cancelled,
        };
        const bubble = renderMessageBubble(liveMsg);
        if (streamActive && liveTurn.parts.length === 0 && !liveTurn.error) {
          const loading = document.createElement("p");
          loading.className = "muted";
          loading.textContent = "正在思考…";
          bubble.querySelector(".messageBody").appendChild(loading);
        }
        messagesEl.appendChild(bubble);
      }
    }

    for (const entry of visiblePending) {
      messagesEl.appendChild(renderPendingCard(entry));
    }

    if (shouldScroll) {
      scrollToBottom(messagesEl);
    }
  }

  function shouldPoll() {
    if (!currentBot || !currentDirectory) return false;
    if (document.hidden) return false;
    if (streamActive) return false;
    if (!isOnline && !detached) return false;
    return sessionRunning || detached || pendingList.length > 0;
  }

  function syncPolling() {
    stopPolling();
    if (!shouldPoll()) return;
    pollTimer = globalThis.setTimeout(async () => {
      pollTimer = null;
      if (!shouldPoll()) return;
      if (!pollInFlight) {
        pollInFlight = true;
        try {
          await refreshSession({ silent: true });
        } finally {
          pollInFlight = false;
        }
      }
      syncPolling();
    }, pollIntervalMs);
  }

  async function refreshSession(opts = {}) {
    if (!currentBot || !currentDirectory) return null;
    const activeViewSeq = viewSeq;
    const myRefreshSeq = ++refreshSeq;
    const showSyncing = Boolean(opts.manual || opts.fromResume);
    if (showSyncing) {
      syncing = true;
      updateStatusUi();
    }

    try {
      const session = await getAgentSession(currentDirectory, currentBot.file);
      if (activeViewSeq !== viewSeq || myRefreshSeq !== refreshSeq) return null;

      const prevRunning = sessionRunning;
      const nextMessages = Array.isArray(session && session.messages) ? session.messages : [];
      const nextReceipts = Array.isArray(session && session.requestReceipts) ? session.requestReceipts : [];
      const nextRunning = Boolean(session && session.running);

      requestReceipts = nextReceipts;
      pendingList = reconcilePendingSends(scopeKey(), nextReceipts);
      sessionRunning = nextRunning;
      if (detached) {
        detached = false;
      }

      if (!userPickedModel && session && typeof session.modelId === "string" && session.modelId && !isOfflineCustomModelId(session.modelId)) {
        selectedModelId = session.modelId;
        renderModelSelect();
      }

      const fingerprint = JSON.stringify({
        messages: nextMessages,
        pending: pendingList,
        running: nextRunning,
        online: isOnline,
      });
      messages = nextMessages;
      if (fingerprint !== lastSessionFingerprint || opts.forceRender) {
        lastSessionFingerprint = fingerprint;
        renderMessages(Boolean(opts.scrollToEnd));
      }

      if (prevRunning !== nextRunning || opts.notifyActivity) {
        onSessionActivity();
      }
      if (opts.manual) {
        setNotice("已同步最新对话进度。");
      }
      return session;
    } catch (err) {
      if (activeViewSeq !== viewSeq || myRefreshSeq !== refreshSeq) return null;
      if (err && err.isAuthError) {
        stopPolling();
        onNeedReconnect("auth");
        return null;
      }
      if (err && err.isOffline) {
        detached = true;
        if (opts.manual) {
          setNotice(err.message || "电脑暂时离线，稍后重试", true);
        }
      } else if (opts.manual) {
        setNotice((err && err.message) || "刷新对话失败", true);
      }
      return null;
    } finally {
      if (activeViewSeq === viewSeq) {
        syncing = false;
        updateStatusUi();
      }
    }
  }

  function applyStreamEvent(evt, clientRequestId) {
    if (!evt || typeof evt !== "object") return;
    if (evt.type === "userMessage" || evt.type === "accepted") {
      pendingList = confirmPendingSend(scopeKey(), clientRequestId);
      onSessionActivity();
      renderMessages(false);
      return;
    }
    if (!liveTurn) return;

    if (evt.type === "text" || evt.type === "thinking") {
      const blockId = evt.blockId || `${evt.type}:${liveTurn.parts.length}`;
      let part = liveTurn.parts.find((item) => item.id === blockId && item.type === evt.type);
      if (!part) {
        part = { id: blockId, type: evt.type, content: "" };
        liveTurn.parts.push(part);
      }
      if (typeof evt.content === "string") {
        part.content = evt.content;
      } else if (typeof evt.delta === "string") {
        part.content += evt.delta;
      }
      renderMessages(false);
      return;
    }

    if (evt.type === "tool" && evt.tool) {
      const blockId = evt.blockId || evt.tool.id || `tool:${liveTurn.parts.length}`;
      const existingIdx = liveTurn.parts.findIndex(
        (item) => item.type === "tool" && (item.id === blockId || (item.tool && item.tool.id === evt.tool.id)),
      );
      if (existingIdx >= 0) {
        const prevQuestion = liveTurn.parts[existingIdx].tool && liveTurn.parts[existingIdx].tool.question;
        liveTurn.parts[existingIdx] = {
          id: blockId,
          type: "tool",
          tool: {
            ...evt.tool,
            question: evt.tool.question !== undefined ? evt.tool.question : prevQuestion,
          },
        };
      } else {
        liveTurn.parts.push({ id: blockId, type: "tool", tool: evt.tool });
      }
      renderMessages(false);
      return;
    }

    if (evt.type === "question") {
      const toolCallId = evt.toolCallId;
      const questionData = { ...evt };
      delete questionData.type;
      delete questionData.toolCallId;
      const target = liveTurn.parts.find(
        (item) => item.type === "tool" && item.tool && item.tool.id === toolCallId,
      );
      if (target) {
        target.tool = { ...target.tool, question: questionData };
      } else {
        liveTurn.parts.push({
          id: toolCallId || `question:${liveTurn.parts.length}`,
          type: "tool",
          tool: {
            id: toolCallId || createUuid(),
            name: questionData.title || "待确认操作",
            status: "running",
            question: questionData,
          },
        });
      }
      renderMessages(false);
      return;
    }

    if (evt.type === "error") {
      liveTurn.errorCode = typeof evt.code === "string" ? evt.code : null;
      const baseMsg = evt.message || "执行失败";
      liveTurn.error = evt.noCharge === true && !baseMsg.includes("未扣费")
        ? `${baseMsg}（本次未扣费，可重试）`
        : baseMsg;
      renderMessages(false);
      return;
    }

    if (evt.type === "done") {
      liveTurn.cancelled = Boolean(evt.cancelled);
      renderMessages(false);
    }
  }

  async function sendPreparedTurn({ prompt, attachments, modelId, append, retriedEnded = false }) {
    if (!currentBot || !currentDirectory || !isOnline) return;
    const activeViewSeq = viewSeq;
    const activeScope = scopeKey();
    const clientRequestId = createUuid();

    pendingList = recordPendingSend(activeScope, {
      clientRequestId,
      prompt,
      attachments,
      modelId,
      append: Boolean(append),
    });

    stopPolling();
    abortStreamReader();

    const controller = new AbortController();
    streamAbortController = controller;
    streamActive = true;
    liveTurn = {
      clientRequestId,
      prompt,
      attachments,
      append: Boolean(append),
      parts: [],
      error: null,
      errorCode: null,
      cancelled: false,
    };

    setNotice("");
    updateStatusUi();
    renderMessages(true);
    onSessionActivity();

    const payload = {
      sessionFile: currentBot.file,
      prompt,
      modelId,
      clientRequestId,
      ...(attachments.length > 0 ? { attachments } : {}),
      ...(append ? { append: true } : {}),
    };

    const result = await streamBotTurn({
      payload,
      signal: controller.signal,
      onEvent: (evt) => {
        if (activeViewSeq !== viewSeq) return;
        applyStreamEvent(evt, clientRequestId);
      },
    });

    if (activeViewSeq !== viewSeq) return;

    const endedErrorCode = liveTurn ? liveTurn.errorCode : null;
    streamAbortController = null;
    streamActive = false;

    if (result.status === 401) {
      liveTurn = null;
      onNeedReconnect("auth");
      updateStatusUi();
      return;
    }

    if (append && endedErrorCode === "ENDED" && !result.receivedReceipt && !retriedEnded) {
      pendingList = removePendingSend(activeScope, clientRequestId);
      liveTurn = null;
      await sendPreparedTurn({
        prompt,
        attachments,
        modelId,
        append: false,
        retriedEnded: true,
      });
      return;
    }

    if (result.outcome === "done") {
      detached = false;
      liveTurn = null;
      await refreshSession({ forceRender: true, notifyActivity: true });
      syncPolling();
      return;
    }

    if (result.outcome === "detached") {
      detached = true;
      liveTurn = null;
      pendingList = loadPendingSends(activeScope);
      updateStatusUi();
      renderMessages(false);
      await refreshSession({ silent: true, forceRender: true });
      syncPolling();
      return;
    }

    if (result.outcome === "error") {
      if (!result.receivedReceipt) {
        pendingList = removePendingSend(activeScope, clientRequestId);
      }
      liveTurn = null;
      setNotice(result.message || "发送失败，请稍后重试", true);
      await refreshSession({ forceRender: true });
      syncPolling();
      return;
    }

    // outcome === "aborted"
    liveTurn = null;
    updateStatusUi();
  }

  async function manualResendPending(entry) {
    if (!currentBot || !currentDirectory || !isOnline || pendingBusyIds.has(entry.clientRequestId)) return;
    const activeViewSeq = viewSeq;
    const activeScope = scopeKey();
    pendingBusyIds.add(entry.clientRequestId);
    renderMessages(false);
    try {
      const session = await refreshSession({ forceRender: true });
      if (activeViewSeq !== viewSeq) return;
      if (!session) {
        setNotice("无法核对电脑端状态，已阻止重送以免重复执行。", true);
        return;
      }
      const receiptSet = extractReceiptSet(session.requestReceipts);
      if (receiptSet.has(entry.clientRequestId)) {
        pendingList = reconcilePendingSends(activeScope, session.requestReceipts);
        setNotice("电脑端已收到该消息，无需重送。");
        renderMessages(false);
        return;
      }
      const useModelId = entry.modelId && !isOfflineCustomModelId(entry.modelId)
        ? entry.modelId
        : selectedModelId;
      if (!useModelId) {
        setNotice("请先选择线上账号模型后再重送。", true);
        return;
      }
      pendingList = removePendingSend(activeScope, entry.clientRequestId);
      renderMessages(false);
      await sendPreparedTurn({
        prompt: entry.prompt || "",
        attachments: Array.isArray(entry.attachments) ? entry.attachments : [],
        modelId: useModelId,
        append: Boolean(session.running),
      });
    } finally {
      pendingBusyIds.delete(entry.clientRequestId);
      if (activeViewSeq === viewSeq) {
        renderMessages(false);
      }
    }
  }

  async function handleSend() {
    if (!currentBot || !currentDirectory || !isOnline || submitting) return;
    const prompt = composerInputEl ? composerInputEl.value.trim() : "";
    if (!prompt && draftFiles.length === 0) return;
    if (!selectedModelId || isOfflineCustomModelId(selectedModelId)) {
      setNotice("请先选择可用的线上账号模型。", true);
      return;
    }

    const activeViewSeq = viewSeq;
    const filesToUpload = [...draftFiles];
    submitting = true;
    setNotice(filesToUpload.length > 0 ? "正在上传附件…" : "");
    updateStatusUi();

    const uploaded = [];
    try {
      if (filesToUpload.length > 0) {
        for (const file of filesToUpload) {
          if (activeViewSeq !== viewSeq) return;
          const item = await uploadChatAttachment(currentDirectory, file);
          uploaded.push(item);
        }
      }
    } catch (err) {
      if (activeViewSeq !== viewSeq) return;
      submitting = false;
      if (err && err.isAuthError) {
        onNeedReconnect("auth");
        return;
      }
      setNotice((err && err.message) || "附件上传失败", true);
      updateStatusUi();
      return;
    }

    if (activeViewSeq !== viewSeq) return;

    if (composerInputEl) composerInputEl.value = "";
    draftFiles.length = 0;
    renderDraftAttachments();
    submitting = false;
    updateStatusUi();

    await sendPreparedTurn({
      prompt,
      attachments: uploaded,
      modelId: selectedModelId,
      append: Boolean(sessionRunning || streamActive),
    });
  }

  async function handleStop() {
    if (!currentBot || !isOnline || stopping) return;
    const activeViewSeq = viewSeq;
    stopping = true;
    updateStatusUi();
    try {
      await stopBotTurn(currentBot.file);
      if (activeViewSeq !== viewSeq) return;
      setNotice("已发送停止指令。");
      await refreshSession({ forceRender: true, notifyActivity: true });
      syncPolling();
    } catch (err) {
      if (activeViewSeq !== viewSeq) return;
      if (err && err.isAuthError) {
        onNeedReconnect("auth");
        return;
      }
      setNotice((err && err.message) || "停止失败", true);
    } finally {
      if (activeViewSeq === viewSeq) {
        stopping = false;
        updateStatusUi();
      }
    }
  }

  async function handleModelChange() {
    if (!currentBot || !modelSelectEl || savingModel) return;
    const nextModelId = modelSelectEl.value;
    if (!nextModelId || nextModelId === selectedModelId) return;
    const prevModelId = selectedModelId;
    const activeViewSeq = viewSeq;

    selectedModelId = nextModelId;
    userPickedModel = true;
    savingModel = true;
    updateStatusUi();

    try {
      await saveBotModel({ file: currentBot.file, modelId: nextModelId });
      if (activeViewSeq !== viewSeq) return;
      currentBot = { ...currentBot, modelId: nextModelId };
      setNotice("已更新模型配置。");
    } catch (err) {
      if (activeViewSeq !== viewSeq) return;
      selectedModelId = prevModelId;
      renderModelSelect();
      if (err && err.isAuthError) {
        onNeedReconnect("auth");
        return;
      }
      setNotice((err && err.message) || "保存模型失败", true);
    } finally {
      if (activeViewSeq === viewSeq) {
        savingModel = false;
        updateStatusUi();
      }
    }
  }

  function mountDom() {
    if (!root) return;
    root.replaceChildren();

    const view = document.createElement("section");
    view.className = "chatView";

    const header = document.createElement("header");
    header.className = "chatHeader";

    const headerMain = document.createElement("div");
    headerMain.className = "chatHeaderMain";

    const backBtn = document.createElement("button");
    backBtn.type = "button";
    backBtn.className = "btn chatBackBtn";
    backBtn.setAttribute("aria-label", "返回列表");
    backBtn.textContent = "返回";
    backBtn.addEventListener("click", () => {
      onBack();
    });

    const titleGroup = document.createElement("div");
    titleGroup.className = "chatTitleGroup";

    titleEl = document.createElement("h2");
    titleEl.className = "chatTitle";

    statusBadgeEl = document.createElement("span");
    statusBadgeEl.className = "badge chatStatusBadge hidden";

    titleGroup.appendChild(titleEl);
    titleGroup.appendChild(statusBadgeEl);

    refreshBtnEl = document.createElement("button");
    refreshBtnEl.type = "button";
    refreshBtnEl.className = "btn chatRefreshBtn";
    refreshBtnEl.setAttribute("aria-label", "刷新对话");
    refreshBtnEl.textContent = "刷新";
    refreshBtnEl.addEventListener("click", async () => {
      await refreshSession({ manual: true, forceRender: true });
      syncPolling();
    });

    headerMain.appendChild(backBtn);
    headerMain.appendChild(titleGroup);
    headerMain.appendChild(refreshBtnEl);

    const modelBar = document.createElement("div");
    modelBar.className = "chatModelBar";

    modelSelectEl = document.createElement("select");
    modelSelectEl.className = "select chatModelSelect";
    modelSelectEl.setAttribute("aria-label", "选择模型");
    modelSelectEl.addEventListener("change", handleModelChange);

    modelNoticeEl = document.createElement("p");
    modelNoticeEl.className = "notice chatModelNotice hidden";

    modelBar.appendChild(modelSelectEl);
    modelBar.appendChild(modelNoticeEl);

    header.appendChild(headerMain);
    header.appendChild(modelBar);

    bannerEl = document.createElement("div");
    bannerEl.className = "chatBanner hidden";
    bannerEl.setAttribute("role", "status");

    noticeEl = document.createElement("p");
    noticeEl.className = "notice chatNotice";
    noticeEl.setAttribute("role", "status");

    messagesEl = document.createElement("div");
    messagesEl.className = "chatMessages";

    const composer = document.createElement("div");
    composer.className = "chatComposer";

    attachmentDraftEl = document.createElement("div");
    attachmentDraftEl.className = "attachmentDraftList hidden";

    const composerRow = document.createElement("div");
    composerRow.className = "composerRow";

    fileInputEl = document.createElement("input");
    fileInputEl.type = "file";
    fileInputEl.multiple = true;
    fileInputEl.className = "hidden";
    fileInputEl.addEventListener("change", () => {
      const files = fileInputEl.files ? Array.from(fileInputEl.files) : [];
      fileInputEl.value = "";
      if (files.length === 0) return;
      const rejected = [];
      for (const file of files) {
        if (file.size > maxAttachmentBytes) {
          rejected.push(file.name || "未命名文件");
          continue;
        }
        draftFiles.push(file);
      }
      if (rejected.length > 0) {
        setNotice(`以下附件超过 60 MB 限制，已拒绝：${rejected.join("、")}`, true);
      } else {
        setNotice("");
      }
      renderDraftAttachments();
    });

    attachBtnEl = document.createElement("button");
    attachBtnEl.type = "button";
    attachBtnEl.className = "btn attachBtn";
    attachBtnEl.setAttribute("aria-label", "添加附件");
    attachBtnEl.textContent = "附件";
    attachBtnEl.addEventListener("click", () => {
      if (fileInputEl && !attachBtnEl.disabled) fileInputEl.click();
    });

    composerInputEl = document.createElement("textarea");
    composerInputEl.className = "composerInput";
    composerInputEl.rows = 2;
    composerInputEl.placeholder = "输入消息…";
    composerInputEl.setAttribute("aria-label", "输入消息");
    composerInputEl.addEventListener("input", () => {
      updateStatusUi();
    });

    sendBtnEl = document.createElement("button");
    sendBtnEl.type = "button";
    sendBtnEl.className = "btn btnPrimary sendBtn";
    sendBtnEl.textContent = "发送";
    sendBtnEl.addEventListener("click", handleSend);

    stopBtnEl = document.createElement("button");
    stopBtnEl.type = "button";
    stopBtnEl.className = "btn btnDanger stopBtn hidden";
    stopBtnEl.setAttribute("aria-label", "停止当前回复");
    stopBtnEl.textContent = "停止";
    stopBtnEl.addEventListener("click", handleStop);

    composerRow.appendChild(fileInputEl);
    composerRow.appendChild(attachBtnEl);
    composerRow.appendChild(composerInputEl);
    composerRow.appendChild(sendBtnEl);
    composerRow.appendChild(stopBtnEl);

    composer.appendChild(attachmentDraftEl);
    composer.appendChild(composerRow);

    view.appendChild(header);
    view.appendChild(bannerEl);
    view.appendChild(noticeEl);
    view.appendChild(messagesEl);
    view.appendChild(composer);

    root.appendChild(view);
  }

  function applyModels({ models, gatewayUnavailable: nextGatewayUnavailable, defaultModelId: nextDefaultModelId }) {
    onlineModels = filterOnlineModels(models);
    gatewayUnavailable = Boolean(nextGatewayUnavailable);
    if (typeof nextDefaultModelId === "string") {
      defaultModelId = isOfflineCustomModelId(nextDefaultModelId) ? "" : nextDefaultModelId;
    }
    if (!selectedModelId && !gatewayUnavailable) {
      const resolvedDefault = defaultModelId ? resolveOnlineModelEntry(defaultModelId, onlineModels) : null;
      if (resolvedDefault) {
        selectedModelId = resolvedDefault.id;
      } else if (onlineModels.length > 0) {
        selectedModelId = onlineModels[0].id;
      }
    }
    renderModelSelect();
  }

  async function open(params = {}) {
    viewSeq += 1;
    refreshSeq += 1;
    stopPolling();
    abortStreamReader();
    revokeAllObjectUrls();
    textPreviewCache.clear();
    answeringCallIds.clear();
    questionDrafts.clear();
    pendingBusyIds.clear();
    draftFiles.length = 0;

    currentDirectory = typeof params.directory === "string" ? params.directory : "";
    currentBot = params.bot ? { ...params.bot } : null;
    isOnline = params.online !== false;
    connectionMessage = "";
    detached = false;
    syncing = false;
    sessionRunning = false;
    submitting = false;
    stopping = false;
    savingModel = false;
    userPickedModel = false;
    messages = [];
    requestReceipts = [];
    lastSessionFingerprint = "";

    const botModelId = currentBot && typeof currentBot.modelId === "string" ? currentBot.modelId : "";
    selectedModelId = botModelId && !isOfflineCustomModelId(botModelId) ? botModelId : "";
    defaultModelId = typeof params.defaultModelId === "string" && !isOfflineCustomModelId(params.defaultModelId)
      ? params.defaultModelId
      : "";

    mountDom();

    if (titleEl && currentBot) {
      titleEl.textContent = currentBot.name || currentBot.file || "Coda";
    }
    applyModels({
      models: params.models,
      gatewayUnavailable: params.gatewayUnavailable,
      defaultModelId,
    });

    pendingList = currentBot ? loadPendingSends(scopeKey()) : [];
    renderDraftAttachments();
    renderMessages(true);
    updateStatusUi();

    if (!currentBot || !currentDirectory) return;

    await refreshSession({ forceRender: true, scrollToEnd: true });
    syncPolling();
  }

  function setModels(params = {}) {
    applyModels(params);
  }

  function setConnectionState(params = {}) {
    const prevOnline = isOnline;
    isOnline = params.online !== false;
    connectionMessage = typeof params.message === "string" ? params.message : "";
    updateStatusUi();
    renderMessages(false);
    if (!isOnline) {
      stopPolling();
    } else if (!prevOnline && currentBot) {
      handleForegroundResume();
    }
  }

  async function handleForegroundResume() {
    if (!currentBot || !currentDirectory) return;
    await refreshSession({ fromResume: true, forceRender: true });
    syncPolling();
  }

  function close() {
    viewSeq += 1;
    refreshSeq += 1;
    stopPolling();
    abortStreamReader();
    revokeAllObjectUrls();
    textPreviewCache.clear();
    answeringCallIds.clear();
    questionDrafts.clear();
    pendingBusyIds.clear();
    draftFiles.length = 0;
    currentBot = null;
    currentDirectory = "";
    messages = [];
    requestReceipts = [];
    pendingList = [];
    sessionRunning = false;
    detached = false;
    syncing = false;
    submitting = false;
    stopping = false;
    lastSessionFingerprint = "";
  }

  function getCurrentBotFile() {
    return currentBot && typeof currentBot.file === "string" ? currentBot.file : null;
  }

  return {
    open,
    setModels,
    setConnectionState,
    handleForegroundResume,
    close,
    getCurrentBotFile,
  };
}

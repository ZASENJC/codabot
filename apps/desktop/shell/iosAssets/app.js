import {
  ApiError,
  cancelAccountLogin,
  connectDevice,
  createBot,
  disconnectDevice,
  getAccountStatus,
  getBotState,
  getConnection,
  getSettings,
  listAiModels,
  listBots,
  listDevices,
  logoutAccount,
  pollAccountLogin,
  saveSettings,
  startAccountLogin,
} from "./api.js";
import { createChatView } from "./chatView.js";
import { formatRelativeTime } from "./format.js";
import { createMediaView } from "./mediaView.js";

const loginPollIntervalMs = 1200;
const botsPollIntervalMs = 5000;
const toastDurationMs = 2800;

const validPermissionModes = new Set(["auto", "ask", "full"]);

const els = {
  appShell: document.getElementById("appShell"),
  connectionPill: document.getElementById("connectionPill"),
  connectionPillText: document.getElementById("connectionPillText"),
  navListBtn: document.getElementById("navListBtn"),
  navMediaBtn: document.getElementById("navMediaBtn"),
  navConnectBtn: document.getElementById("navConnectBtn"),
  navSettingsBtn: document.getElementById("navSettingsBtn"),

  connectView: document.getElementById("connectView"),
  listView: document.getElementById("listView"),
  chatView: document.getElementById("chatView"),
  mediaView: document.getElementById("mediaView"),
  settingsView: document.getElementById("settingsView"),

  accountTenantBadge: document.getElementById("accountTenantBadge"),
  accountSummary: document.getElementById("accountSummary"),
  accountNotice: document.getElementById("accountNotice"),
  loginPanel: document.getElementById("loginPanel"),
  signedInPanel: document.getElementById("signedInPanel"),
  tenantSelect: document.getElementById("tenantSelect"),
  loginBtn: document.getElementById("loginBtn"),
  cancelLoginBtn: document.getElementById("cancelLoginBtn"),
  refreshStatusBtn: document.getElementById("refreshStatusBtn"),
  logoutBtn: document.getElementById("logoutBtn"),

  connectionSummary: document.getElementById("connectionSummary"),
  refreshDevicesBtn: document.getElementById("refreshDevicesBtn"),
  disconnectBtn: document.getElementById("disconnectBtn"),
  deviceList: document.getElementById("deviceList"),

  listOfflineBanner: document.getElementById("listOfflineBanner"),
  listOfflineText: document.getElementById("listOfflineText"),
  listReconnectBtn: document.getElementById("listReconnectBtn"),
  listSwitchDeviceBtn: document.getElementById("listSwitchDeviceBtn"),
  botSearchInput: document.getElementById("botSearchInput"),
  refreshBotsBtn: document.getElementById("refreshBotsBtn"),
  openCreateBotBtn: document.getElementById("openCreateBotBtn"),
  botList: document.getElementById("botList"),
  botListEmpty: document.getElementById("botListEmpty"),

  settingsOfflineBanner: document.getElementById("settingsOfflineBanner"),
  settingsOfflineText: document.getElementById("settingsOfflineText"),
  settingsSwitchDeviceBtn: document.getElementById("settingsSwitchDeviceBtn"),
  reloadSettingsBtn: document.getElementById("reloadSettingsBtn"),
  settingsForm: document.getElementById("settingsForm"),
  permissionModeSelect: document.getElementById("permissionModeSelect"),
  defaultModelSelect: document.getElementById("defaultModelSelect"),
  settingsModelNotice: document.getElementById("settingsModelNotice"),
  saveSettingsBtn: document.getElementById("saveSettingsBtn"),
  settingsRelayMode: document.getElementById("settingsRelayMode"),
  settingsRelayDevice: document.getElementById("settingsRelayDevice"),
  settingsRelayAccount: document.getElementById("settingsRelayAccount"),

  createBotDialog: document.getElementById("createBotDialog"),
  createBotForm: document.getElementById("createBotForm"),
  createBotNameInput: document.getElementById("createBotNameInput"),
  createBotPersonaInput: document.getElementById("createBotPersonaInput"),
  createBotModelSelect: document.getElementById("createBotModelSelect"),
  createBotError: document.getElementById("createBotError"),
  cancelCreateBotBtn: document.getElementById("cancelCreateBotBtn"),
  submitCreateBotBtn: document.getElementById("submitCreateBotBtn"),

  toastBar: document.getElementById("toastBar"),
};

const state = {
  activeView: "connect",
  account: {
    signedIn: false,
    tenant: "",
    subject: "",
    displayName: "",
    username: "",
    email: "",
    keychainUnavailable: false,
  },
  connection: {
    mode: "local",
    deviceId: "",
    name: "",
  },
  devices: [],
  botDirectory: "",
  bots: [],
  searchQuery: "",
  models: [],
  gatewayUnavailable: false,
  settings: {},
  relayOnline: false,
  offlineMessage: "",
  loginFlowId: null,
  loginPollTimer: null,
  loginPollInFlight: false,
  botsPollTimer: null,
  botsRefreshing: false,
  workspaceLoading: false,
  authChecking: false,
  toastTimer: null,
};

function isDeviceConnected() {
  return state.connection.mode === "remote" && Boolean(state.connection.deviceId);
}

function isOfflineCustomModelId(modelId) {
  return typeof modelId === "string" && modelId.startsWith("custom:");
}

function getModelId(model) {
  if (!model || typeof model !== "object") return "";
  if (typeof model.id === "string" && model.id) return model.id;
  if (typeof model.modelId === "string" && model.modelId) return model.modelId;
  return "";
}

function getModelLabel(model) {
  if (!model || typeof model !== "object") return "";
  if (typeof model.label === "string" && model.label.trim()) return model.label.trim();
  if (typeof model.name === "string" && model.name.trim()) return model.name.trim();
  if (typeof model.modelId === "string" && model.modelId.trim()) return model.modelId.trim();
  if (typeof model.id === "string" && model.id.trim()) return model.id.trim();
  return "";
}

function filterOnlineModels(rawModels) {
  if (!Array.isArray(rawModels)) return [];
  const result = [];
  const seen = new Set();
  for (const item of rawModels) {
    const id = getModelId(item);
    if (!id || isOfflineCustomModelId(id) || seen.has(id)) continue;
    if (item && (item.offline || item.isCustom || item.customProviderId)) continue;
    seen.add(id);
    result.push({
      id,
      label: getModelLabel(item),
      isPrimary: item && item.isPrimary === true,
      upstreamModelId: item && typeof item.upstreamModelId === "string" ? item.upstreamModelId : "",
    });
  }
  return result;
}

function extractDefaultModelId(settingsObj) {
  if (!settingsObj || typeof settingsObj !== "object") return "";
  const pick = settingsObj.botLastModel;
  if (typeof pick === "string" && !isOfflineCustomModelId(pick)) return pick;
  if (pick && typeof pick === "object" && typeof pick.modelId === "string" && !isOfflineCustomModelId(pick.modelId)) {
    return pick.modelId;
  }
  return "";
}

function extractPermissionMode(settingsObj) {
  const raw = settingsObj && typeof settingsObj === "object" ? settingsObj.botPermissionMode : "";
  return validPermissionModes.has(raw) ? raw : "auto";
}

function formatAccountLabel(account) {
  if (!account || !account.signedIn) return "未登录";
  const label = account.displayName || account.username || account.email || account.subject || "已登录";
  return account.tenant ? `${label}（${account.tenant}）` : label;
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

function showToast(text, isError = false) {
  if (!els.toastBar) return;
  if (state.toastTimer !== null) {
    window.clearTimeout(state.toastTimer);
    state.toastTimer = null;
  }
  els.toastBar.textContent = text || "";
  els.toastBar.className = isError ? "toastBar toastBarError" : "toastBar";
  els.toastBar.hidden = !text;
  if (text) {
    state.toastTimer = window.setTimeout(() => {
      els.toastBar.hidden = true;
      state.toastTimer = null;
    }, toastDurationMs);
  }
}

function setAccountNotice(text, isError = false) {
  els.accountNotice.textContent = text || "";
  els.accountNotice.className = isError ? "notice noticeError" : "notice";
}

function stopLoginPolling() {
  if (state.loginPollTimer !== null) {
    window.clearInterval(state.loginPollTimer);
    state.loginPollTimer = null;
  }
  state.loginFlowId = null;
  els.cancelLoginBtn.classList.add("hidden");
  setButtonBusy(els.loginBtn, false);
}

function stopBotsPolling() {
  if (state.botsPollTimer !== null) {
    window.clearTimeout(state.botsPollTimer);
    state.botsPollTimer = null;
  }
}

function shouldPollBots() {
  if (state.activeView !== "list") return false;
  if (document.visibilityState !== "visible") return false;
  if (!state.account.signedIn || !isDeviceConnected() || !state.relayOnline) return false;
  return state.bots.some((bot) => Boolean(bot && bot.running));
}

function syncBotsPolling() {
  stopBotsPolling();
  if (!shouldPollBots()) return;
  state.botsPollTimer = window.setTimeout(async () => {
    state.botsPollTimer = null;
    if (!shouldPollBots()) return;
    await refreshBots({ silent: true });
    syncBotsPolling();
  }, botsPollIntervalMs);
}

const chatController = createChatView({
  root: els.chatView,
  onBack: () => {
    chatController.close();
    setActiveView("list");
    refreshBots({ silent: true });
  },
  onNeedReconnect: (reason) => {
    if (reason === "auth") {
      handleAuthFailure();
    } else {
      setActiveView("connect");
    }
  },
  onSessionActivity: () => {
    if (!state.relayOnline && isDeviceConnected()) {
      markRelayOnline();
    }
  },
});

const mediaController = createMediaView({
  root: els.mediaView,
  onNeedReconnect: (reason, message) => {
    if (reason === "auth") {
      handleAuthFailure();
    } else if (reason === "offline-detected") {
      markRelayOffline(message);
    } else {
      setActiveView("connect");
      if (state.account.signedIn) loadDevices();
    }
  },
  onActivity: () => {
    if (!state.relayOnline && isDeviceConnected()) {
      markRelayOnline();
    }
  },
  onShowToast: showToast,
});

function getMediaContext() {
  return {
    signedIn: state.account.signedIn,
    connected: isDeviceConnected(),
    online: isDeviceConnected() && state.relayOnline,
    deviceId: state.connection.deviceId,
    directory: state.botDirectory,
    offlineMessage: state.offlineMessage,
  };
}

function updateConnectionUi() {
  const connected = isDeviceConnected();
  const deviceLabel = state.connection.name || state.connection.deviceId || "电脑";

  if (!state.account.signedIn) {
    els.connectionPill.className = "connectionPill connectionPillDisconnected";
    els.connectionPillText.textContent = "未登录";
    els.connectionSummary.textContent = "请先登录账号以查看同账号电脑";
    els.disconnectBtn.classList.add("hidden");
  } else if (!connected) {
    els.connectionPill.className = "connectionPill connectionPillDisconnected";
    els.connectionPillText.textContent = "未连接电脑";
    els.connectionSummary.textContent = "未连接电脑（请选择同账号在线电脑）";
    els.disconnectBtn.classList.add("hidden");
  } else if (!state.relayOnline) {
    els.connectionPill.className = "connectionPill connectionPillOffline";
    els.connectionPillText.textContent = `${deviceLabel} · 离线`;
    els.connectionSummary.textContent = `已选择电脑：${deviceLabel}（当前离线或不可达）`;
    els.disconnectBtn.classList.remove("hidden");
  } else {
    els.connectionPill.className = "connectionPill connectionPillOnline";
    els.connectionPillText.textContent = deviceLabel;
    els.connectionSummary.textContent = `已连接电脑：${deviceLabel}`;
    els.disconnectBtn.classList.remove("hidden");
  }

  const showOffline = !connected || !state.relayOnline;
  els.listOfflineBanner.hidden = !showOffline;
  els.settingsOfflineBanner.hidden = !showOffline;
  if (showOffline) {
    const fallbackMsg = connected
      ? (state.offlineMessage || "电脑暂时离线或不可达，已保留已同步数据，请恢复连接后重试。")
      : "尚未连接电脑，请先在「连接」页选择在线电脑。";
    els.listOfflineText.textContent = fallbackMsg;
    els.settingsOfflineText.textContent = fallbackMsg;
  }

  els.openCreateBotBtn.disabled = !state.account.signedIn || !connected || !state.relayOnline;
  els.refreshBotsBtn.disabled = !state.account.signedIn || !connected;
  els.saveSettingsBtn.disabled = !state.account.signedIn || !connected || !state.relayOnline;
  els.reloadSettingsBtn.disabled = !state.account.signedIn || !connected;

  els.settingsRelayMode.textContent = "relay（云端接力）";
  els.settingsRelayDevice.textContent = connected
    ? `${deviceLabel}（${state.relayOnline ? "在线" : "离线"}）`
    : "未连接";
  els.settingsRelayAccount.textContent = formatAccountLabel(state.account);
}

function updateNavUi() {
  const tabs = [
    { key: "list", btn: els.navListBtn },
    { key: "media", btn: els.navMediaBtn },
    { key: "connect", btn: els.navConnectBtn },
    { key: "settings", btn: els.navSettingsBtn },
  ];
  const highlighted = state.activeView === "chat" ? "list" : state.activeView;
  for (const tab of tabs) {
    const active = tab.key === highlighted;
    tab.btn.classList.toggle("navTabActive", active);
    tab.btn.setAttribute("aria-selected", active ? "true" : "false");
  }
}

function setActiveView(view) {
  if (state.activeView === "chat" && view !== "chat") {
    chatController.close();
  }
  if (state.activeView === "media" && view !== "media") {
    mediaController.close();
  }
  state.activeView = view;
  els.connectView.hidden = view !== "connect";
  els.listView.hidden = view !== "list";
  els.chatView.hidden = view !== "chat";
  els.mediaView.hidden = view !== "media";
  els.settingsView.hidden = view !== "settings";
  els.appShell.classList.toggle("inChatView", view === "chat");

  updateNavUi();
  updateConnectionUi();
  syncBotsPolling();
}

function markRelayOffline(message) {
  state.relayOnline = false;
  state.offlineMessage = message || "电脑暂时离线或不可达，请稍后重试";
  updateConnectionUi();
  stopBotsPolling();
  if (state.activeView === "chat") {
    chatController.setConnectionState({ online: false, message: state.offlineMessage });
  }
  mediaController.setContext(getMediaContext());
}

function markRelayOnline() {
  const wasOffline = !state.relayOnline;
  state.relayOnline = true;
  state.offlineMessage = "";
  updateConnectionUi();
  if (wasOffline && state.activeView === "chat") {
    chatController.setConnectionState({ online: true, message: "" });
  }
  mediaController.setContext(getMediaContext());
  syncBotsPolling();
}

function clearWorkspaceMemory() {
  state.botDirectory = "";
  state.bots = [];
  state.models = [];
  state.gatewayUnavailable = false;
  state.settings = {};
  state.relayOnline = false;
  state.offlineMessage = "";
  mediaController.reset();
  renderBotList();
  renderModelSelectOptions();
  renderSettingsForm();
}

async function handleAuthFailure() {
  if (state.authChecking) return;
  state.authChecking = true;
  try {
    const status = await getAccountStatus();
    applyAccountStatus(status);
    if (!state.account.signedIn) {
      chatController.close();
      stopBotsPolling();
      stopLoginPolling();
      state.connection = { mode: "local", deviceId: "", name: "" };
      state.devices = [];
      clearWorkspaceMemory();
      renderDeviceList();
      setAccountNotice("登录状态已失效，请重新登录。", true);
      setActiveView("connect");
    }
  } catch (err) {
    if (err instanceof ApiError && err.isAuthError) {
      chatController.close();
      stopBotsPolling();
      stopLoginPolling();
      applyAccountStatus({ signedIn: false });
      state.connection = { mode: "local", deviceId: "", name: "" };
      state.devices = [];
      clearWorkspaceMemory();
      renderDeviceList();
      setAccountNotice("登录状态已失效，请重新登录。", true);
      setActiveView("connect");
    }
  } finally {
    state.authChecking = false;
  }
}

function handleRelayError(err, fallbackText) {
  if (err instanceof ApiError && err.isAuthError) {
    handleAuthFailure();
    return true;
  }
  if (err instanceof ApiError && err.isOffline) {
    markRelayOffline(err.message);
    return true;
  }
  if (fallbackText) {
    showToast(`${fallbackText}：${err && err.message ? err.message : "请求失败"}`, true);
  }
  return false;
}

function renderTenantSelect(sites) {
  if (!els.tenantSelect) return;
  const availableSites = Array.isArray(sites)
    ? sites.filter((item) => item && typeof item.id === "string" && item.id && item.available !== false)
    : [];
  const list = availableSites.length > 0
    ? availableSites
    : [{ id: "coda", label: "Coda 账号" }];
  const previous = els.tenantSelect.value || "coda";
  els.tenantSelect.replaceChildren();
  for (const item of list) {
    const opt = document.createElement("option");
    opt.value = item.id;
    const label = typeof item.label === "string" && item.label.trim() ? item.label.trim() : item.id;
    opt.textContent = `${label}（${item.id}）`;
    els.tenantSelect.appendChild(opt);
  }
  els.tenantSelect.value = list.some((item) => item.id === previous) ? previous : list[0].id;
}

function applyAccountStatus(data) {
  const info = data && typeof data === "object" ? data : {};
  renderTenantSelect(info.sites);
  state.account = {
    signedIn: Boolean(info.signedIn),
    tenant: typeof info.tenant === "string" ? info.tenant : "",
    subject: typeof info.subject === "string" ? info.subject : "",
    displayName: typeof info.displayName === "string" ? info.displayName : "",
    username: typeof info.username === "string" ? info.username : "",
    email: typeof info.email === "string" ? info.email : "",
    keychainUnavailable: Boolean(info.keychainUnavailable),
  };

  if (state.account.signedIn) {
    const label = state.account.displayName || state.account.username || state.account.email || state.account.subject || "已登录";
    els.accountSummary.textContent = `已登录：${label}（标识：${state.account.subject || "-"}）`;
    if (state.account.tenant) {
      els.accountTenantBadge.textContent = state.account.tenant;
      els.accountTenantBadge.classList.remove("hidden");
    } else {
      els.accountTenantBadge.classList.add("hidden");
    }
    els.loginPanel.classList.add("hidden");
    els.signedInPanel.classList.remove("hidden");
  } else {
    els.accountSummary.textContent = state.account.keychainUnavailable
      ? "系统钥匙串当前不可用（请解锁设备后重试）"
      : "未登录账号";
    els.accountTenantBadge.classList.add("hidden");
    els.loginPanel.classList.remove("hidden");
    els.signedInPanel.classList.add("hidden");
  }
  updateConnectionUi();
}

function applyConnection(data) {
  const info = data && typeof data === "object" ? data : {};
  state.connection = {
    mode: typeof info.mode === "string" ? info.mode : "local",
    deviceId: typeof info.deviceId === "string" ? info.deviceId : "",
    name: typeof info.name === "string" ? info.name : "",
  };
  if (!isDeviceConnected()) {
    state.relayOnline = false;
  }
  updateConnectionUi();
  mediaController.setContext(getMediaContext());
}

function renderDeviceList() {
  els.deviceList.replaceChildren();
  if (!state.account.signedIn) {
    const empty = document.createElement("li");
    empty.className = "muted";
    empty.textContent = "登录后可查看同账号下的在线电脑";
    els.deviceList.appendChild(empty);
    return;
  }
  if (state.devices.length === 0) {
    const empty = document.createElement("li");
    empty.className = "muted";
    empty.textContent = "当前账号下暂无可用电脑";
    els.deviceList.appendChild(empty);
    return;
  }

  for (const dev of state.devices) {
    const li = document.createElement("li");
    const isCurrent = isDeviceConnected() && state.connection.deviceId === dev.deviceId;
    li.className = isCurrent ? "deviceItem deviceItemActive" : "deviceItem";

    const meta = document.createElement("div");
    meta.className = "deviceMeta";

    const titleRow = document.createElement("div");
    titleRow.className = "deviceTitleRow";

    const nameEl = document.createElement("span");
    nameEl.className = "deviceName";
    nameEl.textContent = dev.name || dev.deviceId || "未命名电脑";
    titleRow.appendChild(nameEl);

    if (isCurrent) {
      const currentBadge = document.createElement("span");
      currentBadge.className = "badge badgeBrand";
      currentBadge.textContent = "当前已连";
      titleRow.appendChild(currentBadge);
    }

    const sub = document.createElement("span");
    sub.className = "deviceSub";
    const onlineLabel = dev.online ? "在线" : "离线";
    const relayLabel = dev.enabled ? "接力已开启" : "接力未开启";
    sub.textContent = `${onlineLabel} · ${relayLabel}`;

    meta.appendChild(titleRow);
    meta.appendChild(sub);

    const actionBtn = document.createElement("button");
    actionBtn.type = "button";
    if (isCurrent) {
      actionBtn.className = "btn btnDanger";
      actionBtn.textContent = "断开";
      actionBtn.addEventListener("click", () => handleDisconnectDevice());
    } else {
      actionBtn.className = "btn btnPrimary";
      actionBtn.textContent = "连接";
      actionBtn.disabled = !dev.online || !dev.enabled;
      actionBtn.addEventListener("click", () => handleConnectDevice(dev.deviceId, actionBtn));
    }

    li.appendChild(meta);
    li.appendChild(actionBtn);
    els.deviceList.appendChild(li);
  }
}

function renderBotList() {
  els.botList.replaceChildren();
  const query = state.searchQuery.trim().toLowerCase();
  const filtered = state.bots.filter((bot) => {
    if (!query) return true;
    const name = typeof bot.name === "string" ? bot.name.toLowerCase() : "";
    const preview = typeof bot.preview === "string" ? bot.preview.toLowerCase() : "";
    return name.includes(query) || preview.includes(query);
  });

  if (filtered.length === 0) {
    els.botListEmpty.classList.remove("hidden");
    if (!isDeviceConnected()) {
      els.botListEmpty.textContent = "尚未连接电脑，请前往「连接」页选择在线电脑。";
    } else if (query) {
      els.botListEmpty.textContent = "没有匹配的 Coda。";
    } else {
      els.botListEmpty.textContent = "暂无 Coda，点击「新建 Coda」开始对话。";
    }
    return;
  }

  els.botListEmpty.classList.add("hidden");
  for (const bot of filtered) {
    const li = document.createElement("li");
    li.className = "botListItem";

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "botCard";
    btn.addEventListener("click", () => {
      openBotChat(bot);
    });

    const header = document.createElement("div");
    header.className = "botCardHeader";

    const titleWrap = document.createElement("div");
    titleWrap.className = "botCardTitleWrap";

    const nameEl = document.createElement("span");
    nameEl.className = "botCardName";
    nameEl.textContent = bot.name || bot.file || "Coda";
    titleWrap.appendChild(nameEl);

    if (bot.running) {
      const runningBadge = document.createElement("span");
      runningBadge.className = "badge botRunningBadge";
      runningBadge.textContent = "回复中";
      titleWrap.appendChild(runningBadge);
    }

    const timeEl = document.createElement("span");
    timeEl.className = "botCardTime";
    timeEl.textContent = bot.modified ? formatRelativeTime(bot.modified) : "";

    header.appendChild(titleWrap);
    header.appendChild(timeEl);

    const previewEl = document.createElement("p");
    previewEl.className = "botCardPreview";
    previewEl.textContent = bot.preview || "暂无消息";

    btn.appendChild(header);
    btn.appendChild(previewEl);
    li.appendChild(btn);
    els.botList.appendChild(li);
  }
}

function populateModelSelect(selectEl, placeholderText, selectedId) {
  if (!selectEl) return;
  selectEl.replaceChildren();

  const defaultOpt = document.createElement("option");
  defaultOpt.value = "";
  defaultOpt.textContent = placeholderText;
  selectEl.appendChild(defaultOpt);

  let foundSelected = false;
  for (const model of state.models) {
    const opt = document.createElement("option");
    opt.value = model.id;
    opt.textContent = model.label;
    if (model.id === selectedId) {
      opt.selected = true;
      foundSelected = true;
    }
    selectEl.appendChild(opt);
  }

  if (selectedId && !foundSelected && !isOfflineCustomModelId(selectedId)) {
    const fallbackOpt = document.createElement("option");
    fallbackOpt.value = selectedId;
    fallbackOpt.textContent = `${selectedId}（已保存）`;
    fallbackOpt.selected = true;
    selectEl.appendChild(fallbackOpt);
  }
}

function renderModelSelectOptions() {
  const defaultModelId = extractDefaultModelId(state.settings);
  populateModelSelect(els.defaultModelSelect, "跟随系统默认", defaultModelId);
  populateModelSelect(els.createBotModelSelect, "沿用当前默认模型", "");

  if (state.gatewayUnavailable) {
    els.settingsModelNotice.textContent = "模型网关暂时不可用，当前无法刷新在线模型列表。";
    els.settingsModelNotice.className = "notice noticeError";
  } else if (state.models.length === 0 && isDeviceConnected() && state.relayOnline) {
    els.settingsModelNotice.textContent = "暂无可用的在线模型。";
    els.settingsModelNotice.className = "notice";
  } else {
    els.settingsModelNotice.textContent = "";
    els.settingsModelNotice.className = "notice hidden";
  }
}

function renderSettingsForm() {
  els.permissionModeSelect.value = extractPermissionMode(state.settings);
  renderModelSelectOptions();
}

async function loadDevices() {
  if (!state.account.signedIn) {
    state.devices = [];
    renderDeviceList();
    return;
  }
  setButtonBusy(els.refreshDevicesBtn, true);
  try {
    const data = await listDevices();
    state.devices = Array.isArray(data && data.devices)
      ? data.devices
      : Array.isArray(data)
        ? data
        : [];
    renderDeviceList();
  } catch (err) {
    if (err instanceof ApiError && err.isAuthError) {
      await handleAuthFailure();
      return;
    }
    setAccountNotice(`读取设备失败：${err.message}`, true);
  } finally {
    setButtonBusy(els.refreshDevicesBtn, false);
  }
}

async function refreshBots(options = {}) {
  if (state.botsRefreshing) return;
  if (!state.account.signedIn || !isDeviceConnected()) return;
  state.botsRefreshing = true;
  if (!options.silent) {
    setButtonBusy(els.refreshBotsBtn, true);
  }
  try {
    const data = await listBots();
    state.bots = Array.isArray(data && data.bots) ? data.bots : [];
    renderBotList();
    markRelayOnline();
  } catch (err) {
    handleRelayError(err, options.silent ? "" : "刷新列表失败");
  } finally {
    state.botsRefreshing = false;
    if (!options.silent) {
      setButtonBusy(els.refreshBotsBtn, false);
    }
    syncBotsPolling();
  }
}

async function loadWorkspaceData() {
  if (state.workspaceLoading) return;
  if (!state.account.signedIn || !isDeviceConnected()) return;
  state.workspaceLoading = true;
  try {
    const [botStateRes, botsRes, modelsRes, settingsRes] = await Promise.all([
      getBotState(),
      listBots(),
      listAiModels(),
      getSettings(),
    ]);

    state.botDirectory = botStateRes && typeof botStateRes.directory === "string"
      ? botStateRes.directory
      : "";
    state.bots = Array.isArray(botsRes && botsRes.bots) ? botsRes.bots : [];
    state.models = filterOnlineModels(modelsRes && modelsRes.models);
    state.gatewayUnavailable = Boolean(modelsRes && modelsRes.gatewayUnavailable);
    state.settings = settingsRes && typeof settingsRes === "object" ? settingsRes : {};

    renderBotList();
    renderSettingsForm();
    markRelayOnline();

    chatController.setModels({
      models: state.models,
      gatewayUnavailable: state.gatewayUnavailable,
      defaultModelId: extractDefaultModelId(state.settings),
    });
    mediaController.setContext(getMediaContext());
  } catch (err) {
    handleRelayError(err, "加载电脑数据失败");
  } finally {
    state.workspaceLoading = false;
    syncBotsPolling();
  }
}

async function openMediaView() {
  if (state.account.signedIn && isDeviceConnected() && !state.botDirectory) {
    try {
      const botStateRes = await getBotState();
      state.botDirectory = botStateRes && typeof botStateRes.directory === "string"
        ? botStateRes.directory
        : "";
      if (state.botDirectory) {
        markRelayOnline();
      }
    } catch (err) {
      handleRelayError(err, "读取工作区失败");
    }
  }
  setActiveView("media");
  await mediaController.open(getMediaContext());
}

async function openBotChat(bot) {
  if (!bot || !bot.file) return;
  if (!state.botDirectory && isDeviceConnected() && state.relayOnline) {
    try {
      const botStateRes = await getBotState();
      state.botDirectory = botStateRes && typeof botStateRes.directory === "string"
        ? botStateRes.directory
        : "";
    } catch (err) {
      handleRelayError(err, "读取工作区失败");
    }
  }
  setActiveView("chat");
  await chatController.open({
    directory: state.botDirectory,
    bot,
    models: state.models,
    gatewayUnavailable: state.gatewayUnavailable,
    defaultModelId: extractDefaultModelId(state.settings),
    online: isDeviceConnected() && state.relayOnline,
  });
}

async function pollLoginOnce() {
  if (state.loginPollInFlight || !state.loginFlowId) return;
  const flowId = state.loginFlowId;
  state.loginPollInFlight = true;
  try {
    const data = await pollAccountLogin(flowId);
    if (state.loginFlowId !== flowId) return;
    const pollState = data && typeof data.state === "string" ? data.state : "";
    if (pollState === "pending") {
      setAccountNotice("请在弹出的登录页完成登录…", false);
      return;
    }
    if (pollState === "authenticated" || pollState === "completed") {
      stopLoginPolling();
      setAccountNotice("登录成功，凭据已保存至 iOS 钥匙串。", false);
      showToast("登录成功");
      await refreshAccountAndConnection({ switchToListIfReady: true });
      return;
    }
    if (pollState === "cancelled") {
      stopLoginPolling();
      setAccountNotice("登录已取消。", false);
      return;
    }
    if (pollState === "expired") {
      stopLoginPolling();
      setAccountNotice("登录已超时，请重新发起。", true);
      return;
    }
    if (pollState === "failed" || pollState === "error") {
      stopLoginPolling();
      const suffix = data && data.code ? `（${data.code}）` : "";
      setAccountNotice(`${(data && data.message) || "登录失败"}${suffix}`, true);
    }
  } catch (err) {
    if (state.loginFlowId === flowId) {
      stopLoginPolling();
      setAccountNotice(err && err.message ? err.message : "轮询登录状态失败", true);
    }
  } finally {
    state.loginPollInFlight = false;
  }
}

async function handleStartLogin() {
  stopLoginPolling();
  setButtonBusy(els.loginBtn, true);
  setAccountNotice("正在打开系统登录页…", false);
  try {
    const res = await startAccountLogin(els.tenantSelect.value);
    state.loginFlowId = res && typeof res.flowId === "string" ? res.flowId : null;
    els.cancelLoginBtn.classList.remove("hidden");
    setAccountNotice("请在弹出的登录页完成登录…", false);
    state.loginPollTimer = window.setInterval(pollLoginOnce, loginPollIntervalMs);
  } catch (err) {
    setButtonBusy(els.loginBtn, false);
    setAccountNotice(err && err.message ? err.message : "发起登录失败", true);
  }
}

async function handleCancelLogin() {
  const flowId = state.loginFlowId;
  stopLoginPolling();
  try {
    await cancelAccountLogin(flowId);
  } catch {
    // ignore cancel errors
  }
  setAccountNotice("已取消本次登录。", false);
}

async function handleLogout() {
  setButtonBusy(els.logoutBtn, true);
  stopLoginPolling();
  stopBotsPolling();
  chatController.close();
  setAccountNotice("正在退出登录并清理钥匙串…", false);
  try {
    const res = await logoutAccount();
    state.connection = { mode: "local", deviceId: "", name: "" };
    state.devices = [];
    clearWorkspaceMemory();
    applyAccountStatus({ signedIn: false });
    renderDeviceList();
    setActiveView("connect");
    const msg = res && res.upstreamSignedOut
      ? "已退出登录并撤销远端会话。"
      : "已退出本地登录并清理钥匙串。";
    setAccountNotice(msg, false);
    showToast("已退出登录");
  } catch (err) {
    setAccountNotice(err && err.message ? err.message : "退出登录失败", true);
  } finally {
    setButtonBusy(els.logoutBtn, false);
  }
}

async function handleConnectDevice(deviceId, triggerBtn) {
  if (!deviceId) return;
  chatController.close();
  mediaController.reset();
  setButtonBusy(triggerBtn, true);
  setAccountNotice("正在连接电脑…", false);
  try {
    await connectDevice(deviceId);
    const connData = await getConnection();
    applyConnection(connData);
    renderDeviceList();
    setAccountNotice("已连接目标电脑。", false);
    showToast("已连接电脑");
    setActiveView("list");
    await loadWorkspaceData();
  } catch (err) {
    if (err instanceof ApiError && err.isAuthError) {
      await handleAuthFailure();
      return;
    }
    setAccountNotice(`连接失败：${err.message}`, true);
  } finally {
    setButtonBusy(triggerBtn, false);
  }
}

async function handleDisconnectDevice() {
  chatController.close();
  mediaController.reset();
  stopBotsPolling();
  setButtonBusy(els.disconnectBtn, true);
  try {
    await disconnectDevice();
    const connData = await getConnection();
    applyConnection(connData);
    state.relayOnline = false;
    state.offlineMessage = "已断开与电脑的连接，已保留本地已同步数据。";
    renderDeviceList();
    updateConnectionUi();
    setAccountNotice("已断开与电脑的连接。", false);
    showToast("已断开连接");
  } catch (err) {
    if (err instanceof ApiError && err.isAuthError) {
      await handleAuthFailure();
      return;
    }
    setAccountNotice(err && err.message ? err.message : "断开连接失败", true);
  } finally {
    setButtonBusy(els.disconnectBtn, false);
  }
}

async function handleReconnectFromBanner() {
  setButtonBusy(els.listReconnectBtn, true);
  try {
    const connData = await getConnection();
    applyConnection(connData);
    if (!isDeviceConnected()) {
      setActiveView("connect");
      await loadDevices();
      return;
    }
    await loadWorkspaceData();
    if (state.relayOnline) {
      showToast("已恢复电脑连接");
    }
  } catch (err) {
    handleRelayError(err, "重新连接失败");
  } finally {
    setButtonBusy(els.listReconnectBtn, false);
  }
}

function openCreateBotDialog() {
  els.createBotNameInput.value = "";
  els.createBotPersonaInput.value = "";
  populateModelSelect(els.createBotModelSelect, "沿用当前默认模型", "");
  els.createBotError.textContent = "";
  els.createBotError.classList.add("hidden");
  if (typeof els.createBotDialog.showModal === "function") {
    els.createBotDialog.showModal();
  } else {
    els.createBotDialog.setAttribute("open", "");
  }
  els.createBotNameInput.focus();
}

function closeCreateBotDialog() {
  if (typeof els.createBotDialog.close === "function" && els.createBotDialog.open) {
    els.createBotDialog.close();
  } else {
    els.createBotDialog.removeAttribute("open");
  }
}

async function handleCreateBotSubmit(evt) {
  evt.preventDefault();
  const name = els.createBotNameInput.value.trim();
  if (name.length < 1 || name.length > 40) {
    els.createBotError.textContent = "名称长度须为 1–40 个字符。";
    els.createBotError.classList.remove("hidden");
    els.createBotNameInput.focus();
    return;
  }

  const persona = els.createBotPersonaInput.value.trim();
  const modelId = els.createBotModelSelect.value;
  const payload = { name };
  if (persona) payload.persona = persona;
  if (modelId && !isOfflineCustomModelId(modelId)) payload.modelId = modelId;

  els.createBotError.textContent = "";
  els.createBotError.classList.add("hidden");
  setButtonBusy(els.submitCreateBotBtn, true);

  try {
    const created = await createBot(payload);
    closeCreateBotDialog();
    showToast(`已创建「${created.name || name}」`);
    await refreshBots({ silent: true });
    await openBotChat(created);
  } catch (err) {
    if (err instanceof ApiError && err.isAuthError) {
      closeCreateBotDialog();
      await handleAuthFailure();
      return;
    }
    if (err instanceof ApiError && err.isOffline) {
      closeCreateBotDialog();
      markRelayOffline(err.message);
      return;
    }
    els.createBotError.textContent = err && err.message ? err.message : "创建 Coda 失败";
    els.createBotError.classList.remove("hidden");
  } finally {
    setButtonBusy(els.submitCreateBotBtn, false);
  }
}

async function handleReloadSettings() {
  if (!state.account.signedIn || !isDeviceConnected()) return;
  setButtonBusy(els.reloadSettingsBtn, true);
  try {
    const [modelsRes, settingsRes] = await Promise.all([listAiModels(), getSettings()]);
    state.models = filterOnlineModels(modelsRes && modelsRes.models);
    state.gatewayUnavailable = Boolean(modelsRes && modelsRes.gatewayUnavailable);
    state.settings = settingsRes && typeof settingsRes === "object" ? settingsRes : {};
    renderSettingsForm();
    markRelayOnline();
    chatController.setModels({
      models: state.models,
      gatewayUnavailable: state.gatewayUnavailable,
      defaultModelId: extractDefaultModelId(state.settings),
    });
    showToast("已重新读取设置");
  } catch (err) {
    handleRelayError(err, "读取设置失败");
  } finally {
    setButtonBusy(els.reloadSettingsBtn, false);
  }
}

async function handleSaveSettings(evt) {
  evt.preventDefault();
  if (!state.account.signedIn || !isDeviceConnected()) return;

  const selectedMode = validPermissionModes.has(els.permissionModeSelect.value)
    ? els.permissionModeSelect.value
    : "auto";
  const selectedModelId = els.defaultModelSelect.value;

  setButtonBusy(els.saveSettingsBtn, true);
  try {
    const latest = await getSettings();
    if (!latest || typeof latest !== "object" || Array.isArray(latest)) {
      throw new Error("无法读取最新设置，已取消保存以防覆盖");
    }
    const merged = { ...latest };
    merged.botPermissionMode = selectedMode;
    if (selectedModelId && !isOfflineCustomModelId(selectedModelId)) {
      const prevPick = merged.botLastModel && typeof merged.botLastModel === "object"
        ? merged.botLastModel
        : {};
      const nextPick = { modelId: selectedModelId };
      if (typeof prevPick.thinkingLevel === "string" && prevPick.thinkingLevel) {
        nextPick.thinkingLevel = prevPick.thinkingLevel;
      }
      merged.botLastModel = nextPick;
    } else {
      delete merged.botLastModel;
    }

    await saveSettings(merged);
    state.settings = merged;
    renderSettingsForm();
    markRelayOnline();
    chatController.setModels({
      models: state.models,
      gatewayUnavailable: state.gatewayUnavailable,
      defaultModelId: extractDefaultModelId(state.settings),
    });
    showToast("设置已保存");
  } catch (err) {
    handleRelayError(err, "保存设置失败");
  } finally {
    setButtonBusy(els.saveSettingsBtn, false);
  }
}

async function refreshAccountAndConnection(options = {}) {
  try {
    const [accountData, connData] = await Promise.all([
      getAccountStatus(),
      getConnection().catch(() => ({ mode: "local", deviceId: "", name: "" })),
    ]);
    applyAccountStatus(accountData);
    applyConnection(connData);

    if (state.account.signedIn) {
      await loadDevices();
      if (isDeviceConnected()) {
        state.relayOnline = true;
        if (options.switchToListIfReady) {
          setActiveView("list");
        }
        await loadWorkspaceData();
        return;
      }
    } else {
      state.devices = [];
      clearWorkspaceMemory();
      renderDeviceList();
    }
    setActiveView("connect");
  } catch (err) {
    els.accountSummary.textContent = "无法读取账号状态";
    setAccountNotice(err && err.message ? err.message : "初始化失败", true);
    setActiveView("connect");
  }
}

function handleForegroundResume() {
  if (document.visibilityState !== "visible") {
    stopBotsPolling();
    mediaController.handleForegroundResume();
    return;
  }
  if (!state.account.signedIn || !isDeviceConnected()) return;
  if (state.activeView === "chat") {
    chatController.handleForegroundResume();
  } else if (state.activeView === "media") {
    mediaController.handleForegroundResume();
  } else if (state.activeView === "list") {
    refreshBots({ silent: true });
  }
  syncBotsPolling();
}

function bindEvents() {
  els.connectionPill.addEventListener("click", () => {
    setActiveView("connect");
    if (state.account.signedIn) loadDevices();
  });

  els.navListBtn.addEventListener("click", () => {
    setActiveView("list");
    if (state.account.signedIn && isDeviceConnected()) {
      refreshBots({ silent: true });
    }
  });

  els.navMediaBtn.addEventListener("click", () => {
    openMediaView();
  });

  els.navConnectBtn.addEventListener("click", () => {
    setActiveView("connect");
    if (state.account.signedIn) loadDevices();
  });

  els.navSettingsBtn.addEventListener("click", () => {
    setActiveView("settings");
    renderSettingsForm();
  });

  els.loginBtn.addEventListener("click", handleStartLogin);
  els.cancelLoginBtn.addEventListener("click", handleCancelLogin);
  els.refreshStatusBtn.addEventListener("click", () => refreshAccountAndConnection({ switchToListIfReady: false }));
  els.logoutBtn.addEventListener("click", handleLogout);
  els.refreshDevicesBtn.addEventListener("click", loadDevices);
  els.disconnectBtn.addEventListener("click", handleDisconnectDevice);

  els.listReconnectBtn.addEventListener("click", handleReconnectFromBanner);
  els.listSwitchDeviceBtn.addEventListener("click", () => {
    setActiveView("connect");
    if (state.account.signedIn) loadDevices();
  });
  els.settingsSwitchDeviceBtn.addEventListener("click", () => {
    setActiveView("connect");
    if (state.account.signedIn) loadDevices();
  });

  els.botSearchInput.addEventListener("input", () => {
    state.searchQuery = els.botSearchInput.value || "";
    renderBotList();
  });
  els.refreshBotsBtn.addEventListener("click", () => refreshBots({ silent: false }));
  els.openCreateBotBtn.addEventListener("click", openCreateBotDialog);

  els.cancelCreateBotBtn.addEventListener("click", closeCreateBotDialog);
  els.createBotForm.addEventListener("submit", handleCreateBotSubmit);
  els.createBotDialog.addEventListener("click", (evt) => {
    if (evt.target === els.createBotDialog) {
      closeCreateBotDialog();
    }
  });

  els.reloadSettingsBtn.addEventListener("click", handleReloadSettings);
  els.settingsForm.addEventListener("submit", handleSaveSettings);

  document.addEventListener("visibilitychange", handleForegroundResume);
  window.addEventListener("online", handleForegroundResume);
  window.addEventListener("beforeunload", () => {
    chatController.close();
    mediaController.reset();
  });
}

bindEvents();
refreshAccountAndConnection({ switchToListIfReady: true });

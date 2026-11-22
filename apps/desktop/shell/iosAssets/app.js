(function () {
  "use strict";

  const accountSummary = document.getElementById("accountSummary");
  const accountNotice = document.getElementById("accountNotice");
  const loginPanel = document.getElementById("loginPanel");
  const signedInPanel = document.getElementById("signedInPanel");
  const tenantSelect = document.getElementById("tenantSelect");
  const loginBtn = document.getElementById("loginBtn");
  const cancelLoginBtn = document.getElementById("cancelLoginBtn");
  const refreshStatusBtn = document.getElementById("refreshStatusBtn");
  const logoutBtn = document.getElementById("logoutBtn");
  const connectionSummary = document.getElementById("connectionSummary");
  const refreshDevicesBtn = document.getElementById("refreshDevicesBtn");
  const disconnectBtn = document.getElementById("disconnectBtn");
  const deviceList = document.getElementById("deviceList");

  let pollTimer = null;
  let signedIn = false;

  function setNotice(text, isError) {
    accountNotice.textContent = text || "";
    accountNotice.className = isError ? "notice noticeError" : "notice";
  }

  async function apiRequest(path, options) {
    const headers = Object.assign(
      { "x-coda-workspace": "1" },
      options && options.headers ? options.headers : {},
    );
    const res = await fetch(path, Object.assign({ credentials: "same-origin" }, options, { headers }));
    const payload = await res.json().catch(function () {
      return { code: res.status, message: "响应解析失败" };
    });
    if (!res.ok || (payload && payload.code && payload.code !== 200)) {
      const msg = (payload && payload.message) || ("请求失败（" + res.status + "）");
      const err = new Error(msg);
      err.status = res.status;
      throw err;
    }
    return payload && payload.data !== undefined ? payload.data : payload;
  }

  function stopPolling() {
    if (pollTimer !== null) {
      window.clearInterval(pollTimer);
      pollTimer = null;
    }
    cancelLoginBtn.classList.add("hidden");
    loginBtn.disabled = false;
  }

  async function loadAccountStatus() {
    try {
      const data = await apiRequest("/api/desktop/account/status", { method: "GET" });
      signedIn = Boolean(data.signedIn);
      if (signedIn) {
        const label = data.displayName || data.username || data.email || data.subject || "已登录";
        accountSummary.textContent = "已登录：" + label + "（租户：" + (data.tenant || "-") + "，标识：" + (data.subject || "-") + "）";
        loginPanel.classList.add("hidden");
        signedInPanel.classList.remove("hidden");
        stopPolling();
        await Promise.all([loadConnection(), loadDevices()]);
      } else {
        accountSummary.textContent = data.keychainUnavailable
          ? "系统钥匙串当前不可用（请解锁设备后重试）"
          : "未登录账号";
        loginPanel.classList.remove("hidden");
        signedInPanel.classList.add("hidden");
        connectionSummary.textContent = "未连接电脑";
        disconnectBtn.classList.add("hidden");
        deviceList.replaceChildren();
      }
    } catch (err) {
      accountSummary.textContent = "无法读取账号状态";
      setNotice(err.message, true);
    }
  }

  async function pollOnce() {
    try {
      const data = await apiRequest("/api/desktop/account/poll", { method: "POST" });
      if (data.state === "authenticated") {
        stopPolling();
        setNotice("登录成功，凭据已保存至 iOS 钥匙串。", false);
        await loadAccountStatus();
      } else if (data.state === "cancelled") {
        stopPolling();
        setNotice("登录已取消。", false);
      } else if (data.state === "expired") {
        stopPolling();
        setNotice("登录已超时，请重新发起。", true);
      } else if (data.state === "failed") {
        stopPolling();
        setNotice((data.message || "登录失败") + (data.code ? "（" + data.code + "）" : ""), true);
      }
    } catch (err) {
      stopPolling();
      setNotice(err.message, true);
    }
  }

  async function startLogin() {
    stopPolling();
    loginBtn.disabled = true;
    setNotice("正在打开系统登录页…", false);
    try {
      const siteId = tenantSelect.value;
      await apiRequest("/api/desktop/account/start", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ siteId: siteId }),
      });
      cancelLoginBtn.classList.remove("hidden");
      setNotice("请在弹出的登录页完成登录…", false);
      pollTimer = window.setInterval(pollOnce, 1200);
    } catch (err) {
      loginBtn.disabled = false;
      setNotice(err.message, true);
    }
  }

  async function cancelLogin() {
    try {
      await apiRequest("/api/desktop/account/cancel", { method: "POST" });
    } catch (_) {
      // ignore
    }
    stopPolling();
    setNotice("已取消本次登录。", false);
  }

  async function logout() {
    logoutBtn.disabled = true;
    setNotice("正在退出登录并清理钥匙串…", false);
    try {
      const res = await apiRequest("/api/desktop/account/logout", { method: "POST" });
      setNotice(res.upstreamSignedOut ? "已退出登录并撤销远端会话。" : "已退出本地登录并清理钥匙串。", false);
    } catch (err) {
      setNotice(err.message, true);
    } finally {
      logoutBtn.disabled = false;
    }
  }

  async function loadConnection() {
    try {
      const data = await apiRequest("/api/connection/connection", { method: "GET" });
      if (data.mode === "remote") {
        connectionSummary.textContent = "已连接电脑：" + (data.name || data.deviceId);
        disconnectBtn.classList.remove("hidden");
      } else {
        connectionSummary.textContent = "未连接电脑（云端接力待选择）";
        disconnectBtn.classList.add("hidden");
      }
    } catch (err) {
      connectionSummary.textContent = "读取连接状态失败：" + err.message;
    }
  }

  async function loadDevices() {
    if (!signedIn) {
      deviceList.replaceChildren();
      return;
    }
    refreshDevicesBtn.disabled = true;
    try {
      const data = await apiRequest("/api/connection/devices", { method: "GET" });
      const items = Array.isArray(data.devices) ? data.devices : [];
      deviceList.replaceChildren();
      if (items.length === 0) {
        const empty = document.createElement("li");
        empty.className = "muted";
        empty.textContent = "当前账号下暂无可用电脑";
        deviceList.appendChild(empty);
        return;
      }
      items.forEach(function (dev) {
        const li = document.createElement("li");
        li.className = "deviceItem";

        const meta = document.createElement("div");
        meta.className = "deviceMeta";
        const name = document.createElement("span");
        name.className = "deviceName";
        name.textContent = dev.name || dev.deviceId;
        const sub = document.createElement("span");
        sub.className = "deviceSub";
        sub.textContent = (dev.online ? "在线" : "离线") + (dev.enabled ? " · 接力已开启" : " · 接力未开启");
        meta.appendChild(name);
        meta.appendChild(sub);

        const connectBtn = document.createElement("button");
        connectBtn.type = "button";
        connectBtn.className = "btn btnPrimary";
        connectBtn.textContent = "连接";
        connectBtn.disabled = !dev.online || !dev.enabled;
        connectBtn.addEventListener("click", function () {
          connectDevice(dev.deviceId);
        });

        li.appendChild(meta);
        li.appendChild(connectBtn);
        deviceList.appendChild(li);
      });
    } catch (err) {
      setNotice("读取设备失败：" + err.message, true);
    } finally {
      refreshDevicesBtn.disabled = false;
    }
  }

  async function connectDevice(deviceId) {
    setNotice("正在连接电脑…", false);
    try {
      await apiRequest("/api/connection/connect", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ deviceId: deviceId }),
      });
      setNotice("已连接目标电脑。", false);
      await loadConnection();
    } catch (err) {
      setNotice("连接失败：" + err.message, true);
    }
  }

  async function disconnectDevice() {
    try {
      await apiRequest("/api/connection/disconnect", { method: "POST" });
      setNotice("已断开与电脑的连接。", false);
      await loadConnection();
    } catch (err) {
      setNotice(err.message, true);
    }
  }

  loginBtn.addEventListener("click", startLogin);
  cancelLoginBtn.addEventListener("click", cancelLogin);
  refreshStatusBtn.addEventListener("click", loadAccountStatus);
  logoutBtn.addEventListener("click", logout);
  refreshDevicesBtn.addEventListener("click", loadDevices);
  disconnectBtn.addEventListener("click", disconnectDevice);

  loadAccountStatus();
})();

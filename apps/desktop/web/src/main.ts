// 必须是入口的第一个导入：线上 Web 的会话层在模块求值时接管 fetch 与 axios 默认适配器。
import "@/lib/webSession";
import "@/lib/viewport";
import { createApp, h, nextTick, ref } from "vue";
import { ElButton, ElResult } from "element-plus";
import { createPinia } from "pinia";
import { createPersistedState } from "pinia-plugin-persistedstate";
import App from "./App.vue";
import "@/assets/main.scss";
import "element-plus/es/components/message-box/style/css";
import "element-plus/es/components/button/style/css";
import "element-plus/es/components/result/style/css";

import router from "@/router";
import { registerDesktopProtocol } from "@/lib/desktopProtocol";
import { registerDownloads } from "@/lib/saveFile";
import { isMobile, isDesktop, isRemoteConnection, isCloudRelay, isMacWindow, isWindowsWindow, hasInsetTitlebar } from "@/lib/platform";
import "@/lib/mobile";
import "@/lib/haptics";
import { getMissingBrowserFeatures } from "@/lib/browserCapabilities";
import { registerAnonymousData } from "@/lib/anonymousData";
import { registerFeedback } from "@/lib/feedback";
import { loadSettings, refreshAiModels, settingsStorage } from "@/stores/settings";
import { startDesktopUpdateAutoCheck } from "@/stores/desktopUpdate";
import { registerLanguage } from "@/lib/i18n";
import { locale, translate } from "@coda/i18n/vue";
import { isWeb } from "@/lib/host";
import { bootSession, saveFailureNotice, sessionUser, setIdentityMismatchHandler, setSignedOutHandler } from "@/lib/webSession";
import windowControls from "@/components/windowControls.vue";

// 桌面融合标题栏独立于业务 App 挂载：启动等待、设置加载失败与 WebView2 升级提示页均保留窗口拖动与右上角控制按钮。
if (hasInsetTitlebar) {
  document.documentElement.classList.toggle("macWindowInset", isMacWindow);
  document.documentElement.classList.toggle("winWindowInset", isWindowsWindow);
  const chromeHost = document.createElement("div");
  chromeHost.id = "windowChrome";
  document.body.appendChild(chromeHost);
  createApp({
    render: () => [
      h("div", { class: "windowDragRegion electrobun-webkit-app-region-drag", "aria-hidden": "true" }),
      isWindowsWindow ? h(windowControls) : null,
    ],
  }).mount(chromeHost);
}

// 不显示浏览器自带的右键菜单（返回、重新载入、检查元素等）；各处的业务右键菜单自行处理。
// 输入框与可编辑区域保留系统菜单，便于剪切、复制、粘贴。
document.addEventListener("contextmenu", event => {
  if (event.defaultPrevented) return;
  const target = event.target instanceof Element ? event.target : null;
  if (target?.closest("input, textarea, [contenteditable=''], [contenteditable='true'], .cm-editor, .monaco-editor")) return;
  event.preventDefault();
});

const app = createApp(App);
app.onUnmount(registerFeedback(app));
app.onUnmount(registerLanguage());
const requiresWebView2Update = isDesktop && /Windows/i.test(navigator.userAgent)
  && [Map.groupBy, URL.canParse, Promise.withResolvers].some(method => typeof method !== "function");
const requiresMobileWebViewUpdate = isMobile && getMissingBrowserFeatures().length > 0;
let isMounted = false;

async function notifyDesktopReady(failed = false) {
  if (!isDesktop) return;
  const response = await fetch("/api/desktop/ready", {
    method: "POST",
    headers: { "x-coda-desktop": "1", "Content-Type": "application/json", "Accept-Language": locale.value },
    body: JSON.stringify({ failed }),
  });
  if (!response.ok) throw new Error((await response.json()).message || `通知桌面就绪失败（${response.status}）`);
}

// Web 与浏览器接力先固定页面身份，再启动业务请求；接力会话失效时回到线上 Web 重新进入。
// 线上 Web 未登录也照常进入（与桌面端一样先分屏选模式），发起请求时再弹登录框；未登录时后台请求的 401 不处理。
async function bootWeb() {
  if (!isWeb && !isCloudRelay) return;
  const leaveSession = () => isCloudRelay ? location.assign("/api/cloud/relay/exit") : location.reload();
  setSignedOutHandler(() => {
    if (isWeb && !sessionUser()) return;
    saveFailureNotice("登录已失效，请重新登录");
    leaveSession();
  });
  setIdentityMismatchHandler(() => { saveFailureNotice("页面登录身份已变化，请重新登录"); leaveSession(); });
  if (await bootSession() || isWeb) return;
  leaveSession();
  // ACT: 接力退出通过整页跳转离开，主应用不再继续启动。
  await new Promise(() => {});
}

// ACT: 已安装客户端的自动更新不经过 NSIS；启动时阻止缺少所需 API 的旧 WebView2 进入业务页面。
(requiresWebView2Update
  ? Promise.reject(new Error("当前 Microsoft Edge WebView2 Runtime 版本过旧。请以管理员身份运行微软最新版安装器；若仍提示已安装，请修复 WebView2 或联系管理员检查更新服务。更新完成后，请完全退出 Coda Bot 再重新打开。"))
  : requiresMobileWebViewUpdate
  ? Promise.reject(new Error("当前移动端浏览器内核缺少 Coda Bot 所需能力。请更新 Coda Bot 和系统浏览器内核；部分系统需要通过系统更新升级。更新完成后，请完全退出并重新打开 Coda Bot。"))
  : bootWeb().then(loadSettings)).then(async () => {
  app.use(createPinia().use(createPersistedState({ storage: settingsStorage })));
  void refreshAiModels().catch(() => {});
  app.use(router);
  await router.isReady();
  app.onUnmount(registerAnonymousData());
  app.mount("#app");
  isMounted = true;
  app.onUnmount(registerDownloads());
  if (!isDesktop) return;
  if (!isRemoteConnection) app.onUnmount(registerDesktopProtocol());
  await nextTick();
  // ACT: 隐藏的 WebView 不依赖 requestAnimationFrame；等待首页挂载和页面资源就绪。
  if (document.readyState !== "complete") {
    await new Promise<void>((resolve) => window.addEventListener("load", () => resolve(), { once: true }));
  }
  await notifyDesktopReady();
  // ACT: 桌面启动后静默检查并开启运行期定时与聚焦复查；失败留待后续自动或手动重试，不阻塞启动或自动下载。
  if (!isRemoteConnection) app.onUnmount(startDesktopUpdateAutoCheck());
}).catch(async (error) => {
  console.error("页面初始化失败：", error);
  if (isMounted) app.unmount();
  const disconnecting = ref(false);
  const recoveryError = ref("");
  async function disconnectRemote() {
    if (disconnecting.value) return;
    disconnecting.value = true;
    recoveryError.value = "";
    try {
      const response = await fetch("/api/connection/disconnect", { method: "POST", headers: { "x-coda-workspace": "1" } });
      if (!response.ok) throw new Error((await response.json()).message || "切回本机失败，请重试");
      if ((await response.json()).restart === "mobile") window.location.href = "coda://restart";
    } catch (cause) {
      recoveryError.value = cause instanceof Error ? cause.message : "切回本机失败，请重试";
      disconnecting.value = false;
    }
  }
  createApp({
    render: () => h("div", { class: "startupErrorFallback" }, [
      h(ElResult, {
        icon: "error",
        title: requiresWebView2Update ? translate("需要更新 WebView2") : requiresMobileWebViewUpdate ? "需要更新系统浏览器内核" : translate("启动失败"),
        subTitle: error instanceof Error ? error.message : translate("无法加载应用，请重试。"),
      }, {
        extra: () => [h(ElButton, {
          type: "primary",
          disabled: disconnecting.value,
          onClick: () => requiresWebView2Update
            ? window.open("https://developer.microsoft.com/microsoft-edge/webview2/#download", "_blank")
            : window.location.reload(),
        }, () => requiresWebView2Update ? translate("前往微软官网更新") : translate("重试")),
        isRemoteConnection ? h(ElButton, { loading: disconnecting.value, onClick: disconnectRemote }, () => "断开并独立运行") : null,
        recoveryError.value ? h("p", { role: "alert" }, recoveryError.value) : null],
      }),
    ]),
  }).mount("#app");
  await nextTick();
  // ACT: 错误页也要结束启动动画，但不能消费尚未注册监听的安装请求。
  await notifyDesktopReady(true).catch((error) => console.error("显示启动错误页失败：", error));
});

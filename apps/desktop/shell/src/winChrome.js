(() => {
  if (window !== window.top || location.protocol !== "http:" || location.hostname !== "127.0.0.1"
      || location.pathname !== "/" || new URLSearchParams(location.search).get("desktop") !== "1") return;

  const actions = new Set(["minimize", "toggleMaximize", "close", "sync"]);
  // 必須發字串：wry 先註冊的 IPC 處理器讀非字串消息會失敗，WebView2 隨即不再呼叫後註冊的 codaWindow 處理器。
  // ACT: wry 會把這串字轉交 Tauri IPC，解析失敗只在頁面 console 留一條錯誤；要消除須改走受限的 Tauri 命令。
  const send = action => window.chrome.webview.postMessage(JSON.stringify(["codaWindow", action]));
  // 沿用已發行頁面的按鈕契約；不提供任意宿主消息，也不把舊引擎帶進新包。
  Object.defineProperty(window, "__electrobunSendToHost", {
    value: message => { if (message?.type === "windowControl" && actions.has(message.action)) send(message.action); },
  });

  document.addEventListener("DOMContentLoaded", () => {
    document.documentElement.classList.add("tauriWinFrame");
    const style = document.createElement("style");
    style.textContent = `
      .electrobun-webkit-app-region-drag { -webkit-app-region: drag; app-region: drag; }
      .windowControls, .windowControls *, .electrobun-webkit-app-region-no-drag,
      button, a, input, textarea, select, [role="button"], [contenteditable="true"] {
        -webkit-app-region: no-drag; app-region: no-drag;
      }
      .tauriWinFrame .windowTopResize { display: none; }
      .fallbackWindowControls {
        position: fixed; inset: 0 0 auto; display: flex; justify-content: flex-end; height: 36px; z-index: 2200;
        background: var(--uiBgCanvas, Canvas); color: var(--uiTextSecondary, CanvasText);
      }
      .fallbackWindowControls button {
        width: 46px; margin: 0; padding: 0; border: 0; border-radius: 0; background: transparent; color: inherit;
      }
      .fallbackWindowControls button:hover { background: var(--uiFillDefault, ButtonFace); color: var(--uiTextPrimary, ButtonText); }
      .fallbackWindowControls .closeButton:hover { background: var(--uiBrandFill, #86C5FA); color: var(--uiTextOnBrand, #0B233B); }
      html:has(.windowControls) .fallbackWindowControls { display: none; }
      @media (forced-colors: active) {
        .tauriWinFrame .windowControls button:focus-visible, .fallbackWindowControls button:focus-visible {
          outline: 2px solid Highlight !important; outline-offset: -3px;
        }
      }
    `;
    document.head.append(style);

    // 遠端斷線或入口腳本載入失敗時仍能操作；正式控制列遲到時由 CSS 即時接手。
    if (document.querySelector(".windowControls")) return;
    const bar = document.createElement("div");
    bar.className = "fallbackWindowControls electrobun-webkit-app-region-drag";
    bar.setAttribute("role", "group");
    bar.setAttribute("aria-label", "窗口控制");
    const button = (action, title, icon) => {
      const item = document.createElement("button");
      item.type = "button";
      if (action === "close") item.className = "closeButton";
      item.title = title;
      item.setAttribute("aria-label", title);
      item.textContent = icon;
      item.addEventListener("click", () => send(action));
      bar.append(item);
      return item;
    };
    button("minimize", "最小化", "−");
    const toggle = button("toggleMaximize", "最大化", "□");
    button("close", "关闭", "×");
    window.addEventListener("coda:window-state", ({ detail }) => {
      toggle.title = detail.maximized ? "向下还原" : "最大化";
      toggle.setAttribute("aria-label", toggle.title);
      toggle.textContent = detail.maximized ? "❐" : "□";
    });
    document.body.append(bar);
    send("sync");
  }, { once: true });
})();

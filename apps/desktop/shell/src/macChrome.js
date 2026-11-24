(() => {
  if (window !== window.top || location.protocol !== "http:" || location.hostname !== "127.0.0.1"
      || location.pathname !== "/" || new URLSearchParams(location.search).get("desktop") !== "1") return;

  const send = action => window.webkit?.messageHandlers?.codaWindow?.postMessage(action);
  const noDragSelector = ".electrobun-webkit-app-region-no-drag, button, a, input, textarea, select, label, summary, [role='button'], [role='link'], [role='menuitem'], [role='tab'], [role='checkbox'], [role='radio'], [role='switch'], [role='option'], [contenteditable=''], [contenteditable='true']";

  const isDragRegion = (target, clientY) => {
    if (!(target instanceof Element)) return false;
    if (target.closest(noDragSelector)) return false;
    if (target.closest(".electrobun-webkit-app-region-drag")) return true;
    // 頁面尚未掛載拖動條（如載入失敗或遠端離線頁）時，仍允許拖動頂部 40px 標題帶。
    return clientY <= 40 && !document.querySelector(".electrobun-webkit-app-region-drag");
  };

  let doubleClickStart = null;

  document.addEventListener("mousedown", event => {
    if (event.button !== 0 || event.ctrlKey || (event.detail !== 1 && event.detail !== 2)) {
      doubleClickStart = null;
      return;
    }
    if (!isDragRegion(event.target, event.clientY)) {
      doubleClickStart = null;
      return;
    }
    if (event.detail === 2) {
      doubleClickStart = { x: event.clientX, y: event.clientY };
      event.preventDefault();
      return;
    }
    doubleClickStart = null;
    event.preventDefault();
    send("startDragging");
  }, true);

  document.addEventListener("mouseup", event => {
    const start = doubleClickStart;
    doubleClickStart = null;
    if (!start || event.button !== 0 || event.detail !== 2) return;
    if (Math.abs(event.clientX - start.x) > 2 || Math.abs(event.clientY - start.y) > 2) return;
    if (!isDragRegion(event.target, event.clientY)) return;
    send("titlebarDoubleClick");
  }, true);

  window.addEventListener("blur", () => {
    doubleClickStart = null;
  });
})();

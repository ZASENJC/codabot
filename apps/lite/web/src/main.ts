import { createApp } from "vue";
import app from "./app.vue";
import "./style.scss";

createApp(app).mount("#app");

if (import.meta.env.PROD) {
  if (!("serviceWorker" in navigator)) {
    window.dispatchEvent(new CustomEvent("cloudOfflineStatus", { detail: "浏览器不支持离线启动，无法准备本机离线作品入口" }));
  } else {
    navigator.serviceWorker.register("/cloudServiceWorker.js").then(async registration => {
      const worker = registration.installing ?? registration.waiting ?? registration.active;
      if (!worker) throw new Error("离线资源尚未安装");
      await new Promise<void>((resolve, reject) => {
        const changed = () => {
          if (worker.state === "activated") { worker.removeEventListener("statechange", changed); resolve(); }
          else if (worker.state === "redundant") { worker.removeEventListener("statechange", changed); reject(new Error("离线资源安装失败")); }
        };
        worker.addEventListener("statechange", changed);
        changed();
      });
    }).then(() => window.dispatchEvent(new CustomEvent("cloudOfflineStatus", { detail: "离线资源已准备，可断网打开本机作品" })))
      .catch(() => window.dispatchEvent(new CustomEvent("cloudOfflineStatus", { detail: "离线资源准备失败，请联网刷新后重试" })));
  }
}

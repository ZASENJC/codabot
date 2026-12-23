// 虚拟屏上的窗口列表与底部横条，由外壳在独立窗口中打开，不加载主应用。
import { createApp, watchEffect } from "vue";
import "@coda/tokens/tokens.css";
import "@/assets/main.scss";
import { registerLanguage } from "@/lib/i18n";
import { darkTheme, loadSettings } from "@/stores/settings";
import surface from "./surface.vue";

registerLanguage();
watchEffect(() => {
  const root = document.documentElement;
  root.classList.toggle("dark", darkTheme.value);
  root.setAttribute("theme-mode", darkTheme.value ? "dark" : "light");
  root.style.colorScheme = darkTheme.value ? "dark" : "light";
});
// 设置只影响主题，读取失败不妨碍使用。
void loadSettings().catch(error => console.warn("读取主题设置失败", error));
createApp(surface).mount("#app");

import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import components from "unplugin-vue-components/vite";
import { appVersion } from "../../../appVersion";
import postcssConfig from "../../../postcss.config.ts";
import { i18nPlugin } from "@coda/i18n/vite";

const webRequire = createRequire(import.meta.url);
const vsmRequire = createRequire(webRequire.resolve("vue-stream-markdown/package.json"));
const katexCssPath = vsmRequire.resolve("katex/dist/katex.min.css");

const serverOrigin = `http://127.0.0.1:${process.env.CODA_SERVER_PORT || 3000}`;

// web 模式构建线上 Web 前端：宿主在构建时固定，产物与桌面前端分开存放，绝不包含 Coda for Work、Coda Harness 与 Coda for Science。
export default defineConfig(({ mode }) => {
  // 桌面客户端构建（shell 构建脚本设置 CODA_WEB_WORKBENCH=installed、CODA_WEB_HARNESS=installed、CODA_WEB_SCIENCE=installed）
  // 不打包工作台、Harness 与 Science：各自源码入口换成按需加载本机安装包；线上 Web 均不打包也不提供；独立 App 按 CODA_APP_PRODUCT 只内嵌自身前端。
  const isWebBuild = mode === "web";
  const rawProduct = process.env.CODA_APP_PRODUCT?.trim();
  const appProduct = isWebBuild ? "bot"
    : rawProduct === "work" || rawProduct === "harness" || rawProduct === "science" ? rawProduct
    : "bot";
  const workbenchMode = isWebBuild ? "disabled"
    : process.env.CODA_WEB_WORKBENCH === "installed" ? "installed"
    : process.env.CODA_WEB_WORKBENCH === "disabled" ? "disabled"
    : process.env.CODA_WEB_WORKBENCH === "bundled" ? "bundled"
    : appProduct === "harness" || appProduct === "science" ? "disabled"
    : "bundled";
  const harnessMode = isWebBuild ? "disabled"
    : process.env.CODA_WEB_HARNESS === "disabled" ? "disabled"
    : process.env.CODA_WEB_HARNESS === "installed" ? "installed"
    : process.env.CODA_WEB_HARNESS === "bundled" ? "bundled"
    : appProduct === "work" || appProduct === "science" ? "disabled"
    : "bundled";
  const scienceMode = isWebBuild ? "disabled"
    : process.env.CODA_WEB_SCIENCE === "disabled" ? "disabled"
    : process.env.CODA_WEB_SCIENCE === "installed" ? "installed"
    : process.env.CODA_WEB_SCIENCE === "bundled" ? "bundled"
    : appProduct === "work" || appProduct === "harness" ? "disabled"
    : "bundled";
  const newsMode = isWebBuild || appProduct !== "bot"
    ? "disabled"
    : process.env.CODA_WEB_NEWS === "disabled" ? "disabled" : "bundled";
  const installedWorkbench = workbenchMode === "installed";
  const disabledWorkbench = workbenchMode === "disabled";
  const installedHarness = harnessMode === "installed";
  const disabledHarness = harnessMode === "disabled";
  const installedScience = scienceMode === "installed";
  const disabledScience = scienceMode === "disabled";
  const disabledNews = newsMode === "disabled";
  return {
    css: { postcss: postcssConfig },
    define: {
      "import.meta.env.appVersion": JSON.stringify(appVersion),
      "import.meta.env.VITE_CODA_HOST": JSON.stringify(isWebBuild ? "web" : ""),
      "import.meta.env.VITE_CODA_PRODUCT": JSON.stringify(appProduct),
      "import.meta.env.VITE_CODA_RELAY_WEB_ORIGIN": JSON.stringify(
        isWebBuild ? "" : new URL(process.env.CODA_DESKTOP_WORKBENCH_ORIGIN?.trim() || "https://web.codabot.app").origin,
      ),
      "import.meta.env.VITE_CODA_WORKBENCH": JSON.stringify(workbenchMode),
      "import.meta.env.VITE_CODA_HARNESS": JSON.stringify(harnessMode),
      "import.meta.env.VITE_CODA_SCIENCE": JSON.stringify(scienceMode),
      "import.meta.env.VITE_CODA_NEWS": JSON.stringify(newsMode),
    },
    server: {
      // 独立前端可代理指定后台，嵌入式开发请求始终由 Rust 网关接收。
      proxy: mode !== "desktop" ? {
        "/mcp": { target: serverOrigin, changeOrigin: false },
        "/a2a": { target: serverOrigin, changeOrigin: false },
        "/api": {
          target: serverOrigin,
          changeOrigin: false,
          configure(proxy) {
            proxy.on("proxyReq", (request, incoming) => {
              request.setHeader("x-coda-local-client", ["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(incoming.socket.remoteAddress ?? "") ? "1" : "0");
            });
          },
        },
      } : undefined,
    },
    optimizeDeps: {
      // 预打包 @coda/doc-editors 等按需动态模块依赖，避免开发态首次打开文档时触发二次优化导致 vue 实例分叉。
      include: ["vue", "@tabler/icons-vue"],
    },
    resolve: {
      dedupe: ["vue", "@vue/runtime-core", "@vue/runtime-dom", "@vue/shared", "element-plus", "axios", "@form-create/element-ui"],
      alias: [
        ...(disabledWorkbench
          ? [{ find: /^@\/lib\/workbenchSource$/, replacement: fileURLToPath(new URL("./src/lib/workbenchUnavailable.ts", import.meta.url)) }]
          : installedWorkbench
          ? [{ find: /^@\/lib\/workbenchSource$/, replacement: fileURLToPath(new URL("./src/lib/workbenchInstalled.ts", import.meta.url)) }]
          : []),
        ...(disabledHarness
          ? [{ find: /^@\/lib\/harnessSource$/, replacement: fileURLToPath(new URL("./src/lib/harnessUnavailable.ts", import.meta.url)) }]
          : installedHarness
          ? [{ find: /^@\/lib\/harnessSource$/, replacement: fileURLToPath(new URL("./src/lib/harnessInstalled.ts", import.meta.url)) }]
          : []),
        ...(disabledScience
          ? [{ find: /^@\/lib\/scienceSource$/, replacement: fileURLToPath(new URL("./src/lib/scienceUnavailable.ts", import.meta.url)) }]
          : installedScience
          ? [{ find: /^@\/lib\/scienceSource$/, replacement: fileURLToPath(new URL("./src/lib/scienceInstalled.ts", import.meta.url)) }]
          : []),
        ...(disabledNews
          ? [{ find: /^@\/lib\/newsSource$/, replacement: fileURLToPath(new URL("./src/lib/newsUnavailable.ts", import.meta.url)) }]
          : []),
        ...(isWebBuild
          ? [{ find: /^@\/lib\/docEditorsSource$/, replacement: fileURLToPath(new URL("./src/lib/docEditorsUnavailable.ts", import.meta.url)) }]
          : []),
        { find: "@", replacement: fileURLToPath(new URL("./src", import.meta.url)) },
        { find: /^shiki$/, replacement: fileURLToPath(new URL("./src/lib/shiki.ts", import.meta.url)) },
        { find: /^katex\/dist\/katex\.min\.css$/, replacement: katexCssPath },
      ],
    },
    build: {
      // CODA_WEB_OUT_DIR：Android 构建输出到 build/mobile/web，与同时进行的桌面构建（build/web）互不覆盖。
      outDir: process.env.CODA_WEB_OUT_DIR?.trim() || (isWebBuild ? "../../../build/webWorkbench" : "../../../build/web"),
      emptyOutDir: true,
      // 设备屏幕页只在 Coda Bot 桌面端由外壳打开。
      rollupOptions: {
        input: isWebBuild || appProduct !== "bot" || process.env.CODA_WEB_OUT_DIR?.trim()
          ? ["index.html"]
          : ["index.html", "deviceScreen.html"],
      },
    },
    plugins: [
      i18nPlugin(),
      vue(),
      components({
        globsExclude: ["src/components/settings/panels/**/*Dialog.vue"],
        // 省略模块包或 web 构建时少用几个组件，不改写声明文件，避免每次构建都弄脏工作树。
        dts: isWebBuild || installedWorkbench || disabledWorkbench || installedHarness || disabledHarness || installedScience || disabledScience || disabledNews ? false : "src/types/components.d.ts",
        resolvers: [
          (name) => {
            if (name.startsWith("Icon")) return { name, from: "@tabler/icons-vue" };
          },
        ],
      }),
    ],
  };
});

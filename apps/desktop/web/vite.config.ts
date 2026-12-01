import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import components from "unplugin-vue-components/vite";
import { appVersion } from "../../../appVersion";
import postcssConfig from "../../../postcss.config.ts";
import { i18nPlugin } from "@coda/i18n/vite";

const serverOrigin = `http://127.0.0.1:${process.env.CODA_SERVER_PORT || 3000}`;

// web 模式构建线上 Web 工作台：宿主在构建时固定，产物与桌面前端分开存放，绝不包含 Coda Harness 与 Coda for Science。
export default defineConfig(({ mode }) => {
  // 桌面客户端构建（shell 构建脚本设置 CODA_WEB_WORKBENCH=installed、CODA_WEB_HARNESS=installed、CODA_WEB_SCIENCE=installed）
  // 不打包工作台、Harness 与 Science：各自源码入口换成按需加载本机安装包；线上 Web 不打包也不提供 Harness 与 Science。
  const isWebBuild = mode === "web";
  const installedWorkbench = !isWebBuild && process.env.CODA_WEB_WORKBENCH === "installed";
  const installedHarness = !isWebBuild && process.env.CODA_WEB_HARNESS === "installed";
  const installedScience = !isWebBuild && process.env.CODA_WEB_SCIENCE === "installed";
  return {
    css: { postcss: postcssConfig },
    define: {
      "import.meta.env.appVersion": JSON.stringify(appVersion),
      "import.meta.env.VITE_CODA_HOST": JSON.stringify(isWebBuild ? "web" : ""),
      "import.meta.env.VITE_CODA_WORKBENCH": JSON.stringify(installedWorkbench ? "installed" : "bundled"),
      "import.meta.env.VITE_CODA_HARNESS": JSON.stringify(isWebBuild ? "disabled" : installedHarness ? "installed" : "bundled"),
      "import.meta.env.VITE_CODA_SCIENCE": JSON.stringify(isWebBuild ? "disabled" : installedScience ? "installed" : "bundled"),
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
    resolve: {
      dedupe: ["vue", "@vue/runtime-core", "@vue/runtime-dom", "@vue/shared", "element-plus", "axios", "@form-create/element-ui"],
      alias: [
        ...(installedWorkbench ? [{ find: /^@\/lib\/workbenchSource$/, replacement: fileURLToPath(new URL("./src/lib/workbenchInstalled.ts", import.meta.url)) }] : []),
        ...(isWebBuild
          ? [{ find: /^@\/lib\/harnessSource$/, replacement: fileURLToPath(new URL("./src/lib/harnessUnavailable.ts", import.meta.url)) }]
          : installedHarness
          ? [{ find: /^@\/lib\/harnessSource$/, replacement: fileURLToPath(new URL("./src/lib/harnessInstalled.ts", import.meta.url)) }]
          : []),
        ...(isWebBuild
          ? [{ find: /^@\/lib\/scienceSource$/, replacement: fileURLToPath(new URL("./src/lib/scienceUnavailable.ts", import.meta.url)) }]
          : installedScience
          ? [{ find: /^@\/lib\/scienceSource$/, replacement: fileURLToPath(new URL("./src/lib/scienceInstalled.ts", import.meta.url)) }]
          : []),
        { find: "@", replacement: fileURLToPath(new URL("./src", import.meta.url)) },
        { find: /^shiki$/, replacement: fileURLToPath(new URL("./src/lib/shiki.ts", import.meta.url)) },
      ],
    },
    build: {
      outDir: isWebBuild ? "../../../build/webWorkbench" : "../../../build/web",
      emptyOutDir: true,
    },
    plugins: [
      i18nPlugin(),
      vue(),
      components({
        globsExclude: ["src/components/settings/panels/**/*Dialog.vue"],
        // 省略模块包或 web 构建时少用几个组件，不改写声明文件，避免每次构建都弄脏工作树。
        dts: isWebBuild || installedWorkbench || installedHarness || installedScience ? false : "src/types/components.d.ts",
        resolvers: [
          (name) => {
            if (name.startsWith("Icon")) return { name, from: "@tabler/icons-vue" };
          },
        ],
      }),
    ],
  };
});

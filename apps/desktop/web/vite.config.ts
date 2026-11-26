import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import components from "unplugin-vue-components/vite";
import { appVersion } from "../../../appVersion";
import postcssConfig from "../../../postcss.config.ts";
import { i18nPlugin } from "@coda/i18n/vite";

const serverOrigin = `http://127.0.0.1:${process.env.CODA_SERVER_PORT || 3000}`;

// web 模式构建线上 Web 工作台：宿主在构建时固定，产物与桌面前端分开存放。
export default defineConfig(({ mode }) => {
  // 桌面客户端构建（shell 构建脚本设置 CODA_WEB_WORKBENCH=installed）不打包工作台：lib/workbenchSource.ts 换成按需加载本机安装包的
  // lib/workbenchInstalled.ts。线上 Web、独立 Server 与开发模式仍直接打包 @coda/workbench。
  const installedWorkbench = mode !== "web" && process.env.CODA_WEB_WORKBENCH === "installed";
  return {
    css: { postcss: postcssConfig },
    define: {
      "import.meta.env.appVersion": JSON.stringify(appVersion),
      "import.meta.env.VITE_CODA_HOST": JSON.stringify(mode === "web" ? "web" : ""),
      "import.meta.env.VITE_CODA_WORKBENCH": JSON.stringify(installedWorkbench ? "installed" : "bundled"),
    },
    server: {
      // 只有线上工作台的 Vite 代理 Lite Server。桌面开发请求始终由 Rust 网关接收。
      proxy: mode === "web" ? {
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
        { find: "@", replacement: fileURLToPath(new URL("./src", import.meta.url)) },
        { find: /^shiki$/, replacement: fileURLToPath(new URL("./src/lib/shiki.ts", import.meta.url)) },
      ],
    },
    build: {
      outDir: mode === "web" ? "../../../build/webWorkbench" : "../../../build/web",
      emptyOutDir: true,
    },
    plugins: [
      i18nPlugin(),
      vue(),
      components({
        globsExclude: ["src/components/settings/panels/**/*Dialog.vue"],
        // 不打包工作台的桌面构建少用几个组件，不改写声明文件，避免每次构建都弄脏工作树。
        dts: installedWorkbench ? false : "src/types/components.d.ts",
        resolvers: [
          (name) => {
            if (name.startsWith("Icon")) return { name, from: "@tabler/icons-vue" };
          },
        ],
      }),
    ],
  };
});

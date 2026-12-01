import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import components from "unplugin-vue-components/vite";
import { ElementPlusResolver } from "unplugin-vue-components/resolvers";
import postcssConfig from "../../postcss.config.ts";

// 桌面端按需下载的 Coda Harness：打成一个 IIFE 脚本与一份样式（build/harness），由发布脚本签名上传。
// 必须与宿主共用同一实例的模块不打进包，运行时复用宿主设置的 window.codaWorkbenchHost（apps/desktop/web/src/lib/moduleBundleInstalled.ts）。
export const sharedModules = {
  vue: "codaWorkbenchHost.vue",
  "@vue/runtime-core": "codaWorkbenchHost.vue",
  "@vue/runtime-dom": "codaWorkbenchHost.vue",
  "vue-router": "codaWorkbenchHost.vueRouter",
  "element-plus": "codaWorkbenchHost.elementPlus",
  "element-plus/es": "codaWorkbenchHost.elementPlus",
  "element-plus/es/components/focus-trap/index": "codaWorkbenchHost.elementPlusFocusTrap",
  axios: "codaWorkbenchHost.axios",
  "@coda/i18n/vue": "codaWorkbenchHost.i18n",
  "@coda/model-icons": "codaWorkbenchHost.modelIcons",
};

export default defineConfig({
  css: { postcss: postcssConfig },
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  plugins: [
    vue(),
    components({
      dirs: [],
      dts: false,
      resolvers: [
        ElementPlusResolver({ importStyle: false }),
        name => name.startsWith("Icon") ? { name, from: "@tabler/icons-vue" } : undefined,
      ],
    }),
  ],
  build: {
    outDir: fileURLToPath(new URL("../../build/harness", import.meta.url)),
    emptyOutDir: true,
    cssCodeSplit: false,
    lib: {
      entry: fileURLToPath(new URL("./src/index.ts", import.meta.url)),
      name: "codaHarness",
      formats: ["iife"],
      fileName: () => "harness.js",
      cssFileName: "harness",
    },
    rolldownOptions: {
      external: Object.keys(sharedModules),
      output: { globals: sharedModules },
    },
  },
});

import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import components from "unplugin-vue-components/vite";
import { ElementPlusResolver } from "unplugin-vue-components/resolvers";
import postcssConfig from "../../postcss.config.ts";

// Coda News 前端模块包：打成一个 IIFE 脚本与一份样式（build/news），运行时从宿主设置的 window.codaNewsHost 取用共享实例。
export const sharedModules = {
  vue: "codaNewsHost.vue",
  "@vue/runtime-core": "codaNewsHost.vue",
  "@vue/runtime-dom": "codaNewsHost.vue",
  "vue-router": "codaNewsHost.vueRouter",
  "element-plus": "codaNewsHost.elementPlus",
  "element-plus/es": "codaNewsHost.elementPlus",
  "element-plus/es/components/focus-trap/index": "codaNewsHost.elementPlusFocusTrap",
  axios: "codaNewsHost.axios",
  "@coda/i18n/vue": "codaNewsHost.i18n",
  "@coda/model-icons": "codaNewsHost.modelIcons",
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
    outDir: fileURLToPath(new URL("../../build/news", import.meta.url)),
    emptyOutDir: true,
    cssCodeSplit: false,
    lib: {
      entry: fileURLToPath(new URL("./src/index.ts", import.meta.url)),
      name: "codaNews",
      formats: ["iife"],
      fileName: () => "news.js",
      cssFileName: "news",
    },
    rolldownOptions: {
      external: Object.keys(sharedModules),
      output: { globals: sharedModules },
    },
  },
});

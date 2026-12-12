import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import components from "unplugin-vue-components/vite";
import { ElementPlusResolver } from "unplugin-vue-components/resolvers";
import postcssConfig from "../../postcss.config.ts";

// 桌面端按需下载的 Coda for Science 模块：打成一个 IIFE 脚本与一份样式（build/science），由发布脚本签名上传。
// 必须与宿主共用同一实例的模块不打进包，运行时从宿主设置的 window.codaScienceHost 取用。
export const sharedModules = {
  vue: "codaScienceHost.vue",
  "@vue/runtime-core": "codaScienceHost.vue",
  "@vue/runtime-dom": "codaScienceHost.vue",
  "vue-router": "codaScienceHost.vueRouter",
  "element-plus": "codaScienceHost.elementPlus",
  "element-plus/es": "codaScienceHost.elementPlus",
  "element-plus/es/components/focus-trap/index": "codaScienceHost.elementPlusFocusTrap",
  axios: "codaScienceHost.axios",
  "@coda/i18n/vue": "codaScienceHost.i18n",
  "@coda/model-icons": "codaScienceHost.modelIcons",
  "@coda/doc-editors": "codaScienceHost.docEditors",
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
    outDir: fileURLToPath(new URL("../../build/science", import.meta.url)),
    emptyOutDir: true,
    cssCodeSplit: false,
    lib: {
      entry: fileURLToPath(new URL("./src/index.ts", import.meta.url)),
      name: "codaScience",
      formats: ["iife"],
      fileName: () => "science.js",
      cssFileName: "science",
    },
    rolldownOptions: {
      external: Object.keys(sharedModules),
      output: { globals: sharedModules },
    },
  },
});

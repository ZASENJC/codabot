import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import components from "unplugin-vue-components/vite";
import { ElementPlusResolver } from "unplugin-vue-components/resolvers";
import postcssConfig from "../../postcss.config.ts";

// 桌面端按需下载的工作台：打成一个 IIFE 脚本与一份样式（build/workbench），由发布脚本签名上传。
// 必须与宿主共用同一实例的模块不打进包，运行时从宿主设置的 window.codaWorkbenchHost 取用（apps/desktop/web/src/lib/workbenchInstalled.ts）。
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
  // 模型图标的 SVG 随宿主构建发布，工作台直接用宿主那份，不另带几百个图标文件。
  "@coda/model-icons": "codaWorkbenchHost.modelIcons",
  // 共享文档引擎基础包随桌面宿主提供，工作台不重复打包。
  "@coda/doc-editors": "codaWorkbenchHost.docEditors",
};

export default defineConfig({
  css: { postcss: postcssConfig },
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  plugins: [
    vue(),
    // 与宿主相同的标签自动解析；Element Plus 样式已由画布整体引入，不再逐个组件导入。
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
    outDir: fileURLToPath(new URL("../../build/workbench", import.meta.url)),
    emptyOutDir: true,
    cssCodeSplit: false,
    lib: {
      entry: fileURLToPath(new URL("./src/index.ts", import.meta.url)),
      name: "codaWorkbench",
      formats: ["iife"],
      fileName: () => "workbench.js",
      cssFileName: "workbench",
    },
    rolldownOptions: {
      external: Object.keys(sharedModules),
      output: { globals: sharedModules },
    },
  },
});

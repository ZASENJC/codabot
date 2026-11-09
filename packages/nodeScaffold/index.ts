import { copyFile, mkdir, readFile, rename, rm } from "@coda/file";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import type { Rule } from "@form-create/element-ui";
import { createPluginManifest, pluginHeader, pluginLimits, pluginNamePattern, type PluginEnvironment } from "@coda/contracts/pluginManifest";
import { z } from "zod";
import postcssConfig from "../../postcss.config.ts";

const tiptapGlobals = {
  "@tiptap/core": "codaTiptapHost.core",
  "@tiptap/vue-3": "codaTiptapHost.vue3",
  "@tiptap/starter-kit": "codaTiptapHost.starterKit",
  "@tiptap/markdown": "codaTiptapHost.markdown",
  "@tiptap/extension-find-and-replace": "codaTiptapHost.findAndReplace",
  "@tiptap/extension-highlight": "codaTiptapHost.highlight",
  "@tiptap/extension-image": "codaTiptapHost.image",
  "@tiptap/extension-list": "codaTiptapHost.list",
  "@tiptap/extension-subscript": "codaTiptapHost.subscript",
  "@tiptap/extension-superscript": "codaTiptapHost.superscript",
  "@tiptap/extension-table": "codaTiptapHost.table",
  "@tiptap/extension-text-align": "codaTiptapHost.textAlign",
  "@tiptap/pm/model": "codaTiptapHost.model",
  "@tiptap/pm/state": "codaTiptapHost.state",
  "@tiptap/pm/view": "codaTiptapHost.view",
  "marked": "codaTiptapHost.marked",
  "dompurify": "codaTiptapHost.dompurify",
};

export interface NodeConfig {
  name: string;
  displayName: string;
  description?: string;
  author?: string;
  repository?: string;
  environments?: PluginEnvironment[];
  configRules?: Rule[];
}

// version 与 license 取自插件 package.json，readme 取自 readme.md；构建时按公共清单规则严格校验。
export function createNodeConfig(config: NodeConfig, configUrl: string) {
  const { name: nodeName } = config;
  const configRules = z.array(z.record(z.string(), z.json())).max(100).parse(config.configRules ?? []);
  const root = fileURLToPath(new URL(".", configUrl));
  if (!nodeName || nodeName.length > pluginLimits.name || !pluginNamePattern.test(nodeName)) {
    throw new Error(`节点名必须使用小驼峰且不超过 ${pluginLimits.name} 个字符：${nodeName}`);
  }
  const fileName = `${nodeName}.umd.js`;
  const outDir = fileURLToPath(new URL("../../build/nodes", import.meta.url));
  const dataDir = fileURLToPath(new URL("../../data/nodes", import.meta.url));
  let syncToData = process.env.NODE_ENV === "dev";

  return defineConfig({
    root,
    css: { postcss: postcssConfig },
    plugins: [
      vue(),
      {
        name: "syncNodeFile",
        configResolved(resolvedConfig) {
          syncToData ||= Boolean(resolvedConfig.build.watch) || resolvedConfig.mode === "development";
        },
        async generateBundle(_options, bundle) {
          const chunk = bundle[fileName];
          if (!chunk || chunk.type !== "chunk") throw new Error(`未生成节点文件：${fileName}`);
          const packagePath = resolve(root, "package.json");
          this.addWatchFile(packagePath);
          const { version, license } = JSON.parse(await readFile(packagePath, "utf8"));
          if (typeof version !== "string") throw new Error(`节点 package.json 缺少有效的 version：${nodeName}`);
          const readmePath = resolve(root, "readme.md");
          this.addWatchFile(readmePath);
          const readme = await readFile(readmePath, "utf8").catch((error: NodeJS.ErrnoException) => {
            if (error.code === "ENOENT") return "";
            throw error;
          });
          const metadata = {
            ...createPluginManifest({
              type: "node",
              displayName: config.displayName,
              description: config.description,
              version,
              author: config.author,
              repository: config.repository,
              license: typeof license === "string" ? license : undefined,
              readme,
              environments: config.environments,
            }),
            configRules,
          };
          // 压缩后再写入，防止元数据注释被移除。
          chunk.code = `${pluginHeader("node", metadata)}\n${chunk.code}`;
        },
        async writeBundle() {
          if (!syncToData) return;
          await mkdir(dataDir, { recursive: true });
          const targetPath = resolve(dataDir, fileName);
          const tempPath = `${targetPath}.${crypto.randomUUID()}.tmp`;
          try {
            await copyFile(resolve(outDir, fileName), tempPath);
            await rename(tempPath, targetPath);
          } finally {
            await rm(tempPath, { force: true });
          }
        },
      },
    ],
    define: { "process.env.NODE_ENV": JSON.stringify("production") },
    build: {
      outDir,
      // ACT: 单包构建不清公共产物目录，由根 build:nodes 在批量构建前统一清理。
      emptyOutDir: false,
      cssCodeSplit: true,
      lib: {
        entry: resolve(root, "src/index.vue"),
        name: `codaNodes.${nodeName}`,
        formats: ["umd"],
        fileName: () => fileName,
      },
      rolldownOptions: {
        external: ["vue", "@vue/runtime-core", "@vue/runtime-dom", "@vue-flow/core", "element-plus", "three", "@coda/model-icons", "@earendil-works/pi-agent-core", "@earendil-works/pi-ai", ...Object.keys(tiptapGlobals)],
        output: {
          exports: "default",
          globals: {
            ...tiptapGlobals,
            vue: "codaNodeHost.vue",
            "@vue/runtime-core": "codaNodeHost.vue",
            "@vue/runtime-dom": "codaNodeHost.vue",
            "@vue-flow/core": "codaNodeHost.vueFlow",
            "element-plus": "codaNodeHost.elementPlus",
            three: "codaNodeHost.three",
            "@coda/model-icons": "codaNodeHost.modelIcons",
            "@earendil-works/pi-agent-core": "codaNodeHost.ai",
            "@earendil-works/pi-ai": "codaNodeHost.ai",
          },
        },
      },
    },
  });
}

import { copyFile, mkdir, readFile, rename, rm } from "@coda/file";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig, loadConfigFromFile } from "vite";
import vue from "@vitejs/plugin-vue";
import { z } from "zod";
import { createPluginManifest, pluginHeader } from "@coda/contracts/pluginManifest";
import { defineExt, type ExtDefinition } from "./src/runtime.ts";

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

const docEditorsGlobals = {
  "@coda/doc-editors": "codaDocEditorsHost",
};

export type ExtMetadata = Omit<ExtDefinition, "load">;

export function createExtConfig(config: ExtMetadata, configUrl: string) {
  defineExt({ ...config, load: async () => ({ default: {} }) });
  const root = fileURLToPath(new URL(".", configUrl));
  const fileName = `${config.id}.umd.js`;
  const outDir = fileURLToPath(new URL("../../build/ext", import.meta.url));
  const dataDir = fileURLToPath(new URL("../../data/ext", import.meta.url));
  let syncToData = process.env.NODE_ENV === "dev";

  return defineConfig({
    root,
    plugins: [
      vue(),
      {
        name: "extBundle",
        enforce: "post",
        configResolved(resolvedConfig) {
          syncToData ||= Boolean(resolvedConfig.build.watch) || resolvedConfig.mode === "development";
        },
        async generateBundle(_options, bundle) {
          const chunk = bundle[fileName];
          if (!chunk || chunk.type !== "chunk") throw new Error(`未生成扩展文件：${fileName}`);
          const packagePath = resolve(root, "package.json");
          const readmePath = resolve(root, "readme.md");
          const metadataPath = resolve(root, "src/metadata.ts");
          this.addWatchFile(metadataPath);
          const loaded = await loadConfigFromFile({ command: "build", mode: "production" }, metadataPath, root);
          if (!loaded) throw new Error(`扩展缺少声明文件：${metadataPath}`);
          for (const dependency of loaded.dependencies) this.addWatchFile(dependency);
          const { load: _load, description, author, repository, license: metadataLicense, environments, ...specific } = defineExt({ ...loaded.config as unknown as ExtMetadata, load: async () => ({ default: {} }) });
          if (specific.id !== config.id) throw new Error("修改扩展 ID 后请重新启动构建命令");
          const configRules = z.array(z.record(z.string(), z.json())).max(100).parse(specific.configRules ?? []);
          this.addWatchFile(packagePath);
          this.addWatchFile(readmePath);
          const packageInfo = JSON.parse(await readFile(packagePath, "utf8"));
          const version = typeof packageInfo.version === "string" ? packageInfo.version.trim() : "";
          if (!version) throw new Error(`扩展 package.json 缺少有效的 version：${config.id}`);
          const license = metadataLicense ?? (typeof packageInfo.license === "string" ? packageInfo.license : undefined);
          const readme = await readFile(readmePath, "utf8").catch((error: NodeJS.ErrnoException) => {
            if (error.code === "ENOENT") return "";
            throw error;
          });
          const manifest = createPluginManifest({
            type: "ext",
            displayName: specific.displayName,
            description,
            version,
            author,
            repository,
            license,
            readme,
            environments,
          });
          let css = "";
          for (const [name, asset] of Object.entries(bundle)) {
            if (asset.type !== "asset" || !name.endsWith(".css")) continue;
            css += typeof asset.source === "string" ? asset.source : new TextDecoder().decode(asset.source);
            delete bundle[name];
          }
          const styleId = JSON.stringify(`codaExt-${config.id}`);
          const injectStyle = css ? `if(typeof document!=="undefined"){let style=document.getElementById(${styleId});if(!style){style=document.createElement("style");style.id=${styleId};document.head.appendChild(style)}style.textContent=${JSON.stringify(css)}}\n` : "";
          const header = pluginHeader("ext", {
            ...manifest,
            id: specific.id,
            extensions: specific.extensions,
            resourceKind: specific.resourceKind,
            ...(specific.text !== undefined ? { text: specific.text } : {}),
            ...(specific.icon !== undefined ? { icon: specific.icon } : {}),
            configRules,
          });
          // 压缩完成后加入元数据和样式，单个 JS 即可供扩展加载器使用。
          chunk.code = `${header}\n${injectStyle}${chunk.code}`;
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
      // ACT: 多个扩展共享目录，构建单包时保留其他扩展产物。
      emptyOutDir: false,
      cssCodeSplit: false,
      lib: {
        entry: resolve(root, "src/index.ts"),
        name: `codaExts.${config.id}`,
        formats: ["umd"],
        fileName: () => fileName,
      },
      rolldownOptions: {
        external: [
          "vue",
          "@vue/runtime-core",
          "@vue/runtime-dom",
          "element-plus",
          "@coda/i18n/vue",
          ...Object.keys(tiptapGlobals),
          ...Object.keys(docEditorsGlobals),
        ],
        output: {
          exports: "default",
          codeSplitting: false,
          globals: {
            ...tiptapGlobals,
            ...docEditorsGlobals,
            vue: "codaExtHost.vue",
            "@vue/runtime-core": "codaExtHost.vue",
            "@vue/runtime-dom": "codaExtHost.vue",
            "element-plus": "codaExtHost.elementPlus",
            "@coda/i18n/vue": "codaExtHost.i18n",
          },
        },
      },
    },
  });
}

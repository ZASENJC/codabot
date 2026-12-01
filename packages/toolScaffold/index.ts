import { mkdir, readFile, writeAtomic } from "@coda/file";
import { isAbsolute, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "vite";
import vue from "@vitejs/plugin-vue";
import type { Rule } from "@form-create/element-ui";
import { createPluginManifest, pluginHeader, pluginManifestV2Schema, type PluginManifestV2 } from "@coda/contracts/pluginManifest";
import { bundleBackend } from "./src/backend";
import postcssConfig from "../../postcss.config.ts";
import { toolSpecificSchema } from "./src/runtime";

export type { ToolMetadata } from "./src/runtime";

export interface ToolConfig {
  name: string;
  displayName: string;
  description: string;
  prompt?: string;
  author?: string;
  repository?: string;
  configRules?: Rule[];
  components?: Record<string, string>;
  configComponent?: string;
  capabilities: PluginManifestV2["capabilities"];
  entry?: string;
  outDir?: string;
}

// version 与 license 取自插件 package.json，readme 取自 readme.md；构建时按公共清单规则严格校验。
export async function createToolConfig(config: ToolConfig, configUrl: string) {
  const { components, configComponent, capabilities, entry, outDir: customOutDir, ...toolConfig } = config;
  if (!capabilities) throw new Error("v2 工具插件必须声明 capabilities");
  if (configComponent !== undefined && (typeof configComponent !== "string" || !configComponent.trim())) throw new Error("工具配置组件入口无效");
  if (components && Object.hasOwn(components, "config")) throw new Error("config 是保留的配置组件名称");
  if (components !== undefined && (!components || Array.isArray(components) || typeof components !== "object" ||
    Object.entries(components).some(([name, entryPath]) => !name.trim() || typeof entryPath !== "string" || !entryPath.trim()))) {
    throw new Error("工具组件必须是工具名称到组件入口路径的映射");
  }
  const root = fileURLToPath(new URL(".", configUrl));
  const entryFile = entry ?? "src/v2.ts";
  if (typeof entryFile !== "string" || !entryFile.trim() || isAbsolute(entryFile)) throw new Error("工具入口路径无效");
  const entryPath = resolve(root, entryFile);
  const entryRel = relative(root, entryPath);
  if (!entryRel || entryRel.startsWith("..") || isAbsolute(entryRel)) throw new Error("工具入口必须位于插件目录内");
  const { version, license } = JSON.parse(await readFile(resolve(root, "package.json"), "utf8"));
  if (typeof version !== "string") throw new Error("工具 package.json 缺少 version");
  const readme = await readFile(resolve(root, "readme.md"), "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return "";
    throw error;
  });
  if (!config.description.trim()) throw new Error("工具 description 不能为空");
  const specific = toolSpecificSchema.parse({
    name: toolConfig.name,
    prompt: toolConfig.prompt?.trim() ?? "",
    components: components ? Object.keys(components) : [],
    configComponent: !!configComponent,
    configRules: toolConfig.configRules ?? [],
  });
  const common = {
    ...createPluginManifest({
      type: "tool",
      displayName: config.displayName,
      description: config.description,
      version,
      author: config.author,
      repository: config.repository,
      license: typeof license === "string" ? license : undefined,
      readme,
    }),
    ...specific,
  };
  const metadata = pluginManifestV2Schema.parse({
    ...common,
    schemaVersion: 2,
    apiVersion: 2,
    backend: "esm",
    capabilities,
    repository: common.repository || undefined,
  });
  const fileName = `${metadata.name}.tool.js`;
  const buildRoot = fileURLToPath(new URL("../../build", import.meta.url));
  let outDir = resolve(buildRoot, "toolsV2");
  if (customOutDir !== undefined) {
    if (typeof customOutDir !== "string" || !customOutDir.trim() || isAbsolute(customOutDir)) {
      throw new Error("工具输出目录无效");
    }
    outDir = resolve(root, customOutDir);
    const outRel = relative(buildRoot, outDir);
    if (!outRel || outRel.startsWith("..") || isAbsolute(outRel)) {
      throw new Error("工具输出目录必须位于仓库 build 目录内");
    }
  }
  let clientBanner = "";
  const componentEntries = Object.entries(components ?? {});
  if (configComponent) componentEntries.push(["config", configComponent]);
  if (componentEntries.length) {
    const entryId = "\0codaToolClient";
    const clientResult = await build({
      configFile: false,
      root,
      css: { postcss: postcssConfig },
      plugins: [vue(), {
        name: "toolClientEntry",
        resolveId(id) { return id === "virtual:codaToolClient" ? entryId : undefined; },
        load(id) {
          if (id !== entryId) return;
          const imports = componentEntries.map(([, entry], index) =>
            `import component${index} from ${JSON.stringify(resolve(root, entry).replaceAll("\\", "/"))};`);
          const entries = componentEntries.map(([name], index) => `[${JSON.stringify(name)}, component${index}]`);
          return `${imports.join("\n")}\nexport default Object.fromEntries([${entries.join(",")}]);`;
        },
      }],
      define: { "process.env.NODE_ENV": JSON.stringify("production") },
      build: {
        write: false,
        assetsInlineLimit: Number.MAX_SAFE_INTEGER,
        cssCodeSplit: false,
        lib: {
          entry: "virtual:codaToolClient",
          name: `codaToolViews.${metadata.name}`,
          formats: ["umd"],
          fileName: () => `${metadata.name}.client.js`,
        },
        rolldownOptions: {
          input: "virtual:codaToolClient",
          external: ["vue", "@vue/runtime-core", "@vue/runtime-dom", "element-plus", "axios", "@form-create/element-ui"],
          output: {
            exports: "default",
            globals: {
              vue: "codaToolHost.vue",
              "@vue/runtime-core": "codaToolHost.vue",
              "@vue/runtime-dom": "codaToolHost.vue",
              "element-plus": "codaToolHost.elementPlus",
              axios: "codaToolHost.axios",
              "@form-create/element-ui": "codaToolHost.formCreate",
            },
          },
        },
      },
    });
    const output = Array.isArray(clientResult) ? clientResult.flatMap(result => result.output) : "output" in clientResult ? clientResult.output : [];
    const chunks = output.filter(item => item.type === "chunk");
    if (chunks.length !== 1 || output.some(item => item.type === "asset" && !item.fileName.endsWith(".css"))) {
      throw new Error(`工具组件必须构建为单个脚本，且不能包含未内联的资源：${metadata.name}`);
    }
    const css = output.filter(item => item.type === "asset").map(item =>
      typeof item.source === "string" ? item.source : new TextDecoder().decode(item.source)).join("\n");
    const clientJson = JSON.stringify({ code: chunks[0]!.code, css }).replaceAll("/", "\\u002f");
    clientBanner = `/*! codaToolClient:${clientJson} */\n`;
  }
  const code = await bundleBackend(entryPath);
  await mkdir(outDir, { recursive: true });
  const builtPath = resolve(outDir, fileName);
  const bundledSource = `${pluginHeader("tool", metadata)}\n${clientBanner}${code}`;
  await writeAtomic(builtPath, bundledSource);
}

import { z } from "zod";
import type { ToolPlugin } from "@coda/tools-scaffold/runtime";
import { pluginBuilderRequestSchema } from "./runtime";

const configSchema = z.object({
  allowInstall: z.boolean().default(true),
}).strict();

const plugin: ToolPlugin = {
  validateConfig: config => configSchema.parse(config),
  createTools({ config, pluginBuilder }) {
    if (!pluginBuilder) return [];
    const { allowInstall } = configSchema.parse(config);
    return [{
      name: "pluginBuilder",
      label: "插件构建器",
      description: `Build and deliver Coda plugins: tool plugins (kind="tool", single-file .tool.js) or workflow skill packages (kind="skill", compliant SKILL.md and .skill.zip). inspect lists workspace plugins and locally installed tools/skills. build writes the full source to plugins/<name>/ in the workspace, strictly validates manifest, 7-chapter readme and config redaction, and packages the artifact${allowInstall ? " (install=true also installs and enables it in local Coda)" : " (direct install is disabled by config; only workspace source and package are produced)"}. install installs a built workspace artifact.`,
      promptSnippet: "Build a Coda tool plugin (.tool.js) or skill package (.skill.zip), optionally installing it, when the user wants a new plugin, tool or reusable workflow.",
      promptGuidelines: allowInstall
        ? []
        : ["Direct install is disabled (allowInstall=false): keep install=false on build, then give the user the generated package path in the workspace to install manually."],
      parameters: z.toJSONSchema(pluginBuilderRequestSchema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(id, params, signal, onUpdate, executionContext) {
        const request = pluginBuilderRequestSchema.parse(params);
        if (!allowInstall && (request.action === "install" || request.install === true)) {
          throw new Error("插件构建器当前已关闭直接安装权限，请将 install 设为 false，仅在工作区输出源码与安装包");
        }
        signal?.throwIfAborted();
        return pluginBuilder.execute(id, request, signal, onUpdate, executionContext);
      },
    }];
  },
};

export default plugin;

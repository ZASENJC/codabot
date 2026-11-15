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
      description: `按 Coda 插件规范构建并交付专属插件：支持工具插件（kind="tool"，编译单文件 .tool.js）与流程化技能包（kind="skill"，生成合规 SKILL.md 与 .skill.zip）。inspect 查看工作区已有插件与本机已安装工具/技能；build 在工作区 plugins/<name>/ 生成完整源码目录、严格校验清单/7章节文档/配置脱敏并打包产物${allowInstall ? "（传 install=true 可一并安装启用到本机 Coda）" : "（当前配置已关闭直接安装，仅输出工作区源码与安装包）"}；install 安装工作区已构建的产物。`,
      promptSnippet: "当用户想创建插件、封装专属工具能力或将某套操作流程化复用时，按 Coda 规范构建工具插件（.tool.js）或技能包（.skill.zip）并可选安装。",
      promptGuidelines: allowInstall
        ? []
        : ["插件构建器当前关闭了直接安装权限（allowInstall=false）：调用 build 时请保持 install=false，构建完成后将工作区生成的安装包路径交给用户手动安装。"],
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

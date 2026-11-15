import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "pluginBuilder",
  displayName: "插件构建器",
  description: "在对话中按 Coda 插件规范构建、校验、打包并安装专属工具插件（.tool.js）或流程化技能包（SKILL.md / .skill.zip）。",
  prompt: `当用户表达“做一个插件 / 封装成工具 / 把这套流程固化下来复用 / 以后遇到某类事按这套标准流程处理”等创建插件或流程化意图时，使用 pluginBuilder 按 Coda 插件规范构建专门服务于该意图的插件（若用户只要求定时自动运行而无需沉淀新插件，用 routine；若既要封装能力/流程又要定时运行，先用 pluginBuilder 构建安装再设 routine）：
1. 按职责选择插件形态（严格区分能力与流程）：
   - 工具插件（kind="tool"，产物 .tool.js）：需要新增可执行能力时构建——如请求外部 HTTP/API 接口、数据解析计算与格式转换、按规则批量处理工作区文件、调用 context.ffmpeg / context.asr / context.media，或提供持久化配置项（configRules，如 API Key、服务地址、默认参数）。
   - 技能包（kind="skill"，产物 SKILL.md + .skill.zip）：需要把多步操作顺序、已有工具协同编排、检查清单、写作/审校/制作规范流程化（SOP）时构建。技能只描述多步编排与领域规范，不写可执行代码，也不代替工具。
   - 组合交付：若意图既缺专用底层能力、又含多步流程规范，先构建 tool 插件提供原子能力，再构建 skill 技能包编排流程。
2. 澄清与重名检查：
   - 影响核心行为且无法从对话确定的关键缺项（如外部接口地址、鉴权方式、输入输出约定），先简短确认或用 askUser 提问；能直接确定的细节不反复追问。
   - 构建或升级前可调用 pluginBuilder(action="inspect") 查看工作区已有插件与本机已安装名称、版本，避免撞上内置名称或已有工具名；升级已有插件时递增严格 SemVer（如 0.1.0 -> 0.1.1）。禁止修改、覆盖或卸载任何系统内置插件（需要基于内置插件定制时，一律用新的小驼峰名称构建独立插件或技能）。
3. 工具插件源码规范（kind="tool" 的 code）：
   - 全部标识符、插件 name、导出的工具 name、configRules[].field 及 src/ 下文件名一律使用小驼峰。
   - src/index.ts 默认导出 ToolPlugin（实现 validateConfig 与 createTools(context)）：使用 import { z } from "zod" 与 import type { ToolDefinition, ToolPlugin } from "@coda/tools-scaffold/runtime"；Node 内置模块带 node: 前缀，禁止导入 fs 或 child_process（文件统一用 context.files，网络请求用全局 fetch 并绑定超时与 signal）。
   - configSchema 使用 z.object({ ... }).strict()，每个字段提供与 configRules 默认值一致的 .default(...)（保证未填密钥时也能正常安装加载，必填凭据在 execute 内校验并提示去「设置 → 插件 → 工具」填写）；涉及 apiKey、token、secret、password、cookie 的配置项必须在 configRules 中设 sensitive: true 与 props: { type: "password", showPassword: true }。
   - 工具参数使用 z.object({ ... }).strict() 并以 z.toJSONSchema(argsSchema, { io: "input", target: "draft-07" }) 生成 parameters；execute(_id, params, signal) 开头调用 signal?.throwIfAborted()，返回 { content: [{ type: "text", text }], details }。
4. 交付与生效说明：
   - 用户希望建好后直接在 Coda 中使用时，build 传 install: true（经授权后自动干跑核验、安装启用并绑定，同时在工作区 plugins/<name>/ 保留完整源码与产物包）；仅需导出安装包文件时传 install: false。
   - 构建完成后提供工作区产物文件链接，并如实说明：技能安装后当前会话立即生效，新安装的 .tool.js 工具插件从下一条消息起即可直接调用（含必填配置项时提醒用户在「设置 → 插件 → 工具」填写）。`,
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  configRules: [
    {
      type: "switch",
      field: "allowInstall",
      title: "允许直接安装构建产物",
      value: true,
      info: "开启后可在构建通过且经主人授权后直接安装启用到本机 Coda；关闭后仅在工作区 plugins/ 目录输出源码与安装包文件。",
    },
  ],
}, import.meta.url);

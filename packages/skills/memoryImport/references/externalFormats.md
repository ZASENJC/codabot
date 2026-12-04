# 外部记忆与规则文件解析参考

仅在导入以下特定工具格式时按需读取本文件。

## 1. Claude Code（`CLAUDE.md` 与 `~/.claude/`）

- **常见位置**：
  - 工作区内：`./CLAUDE.md`、`./.claude/CLAUDE.md`、`./.claude/rules/*.md`、`./CLAUDE.local.md`
  - 用户本机全局：`~/.claude/CLAUDE.md`（跨项目通用偏好 → 优先映射 `scope: "owner"`）
  - Claude Code 自动项目记忆：`~/.claude/projects/<encoded-path>/memory/MEMORY.md` 及其同目录下的专题 `.md` 文件（注意核对 `<encoded-path>` 是否对应当前工程：对应当前工程映射 `scope: "self"`，其他工程仅在用户明确要求迁移时才读取）。
- **提炼要点**：
  - `CLAUDE.md` 常混写“常用命令代码块”“目录树导览”与“编码禁令”：
    - 架构禁令、红线约束 → `tier: "explicit"` 或 `"durable"`，`kind: "rule"`；
    - 构建/测试/校验标准命令序列 → 压缩成单行或短列表存入 `tier: "durable", kind: "procedure"`；
    - 纯目录树罗列若超过 500 字，只提炼核心模块边界事实（`kind: "fact"`），不要把整棵文件树逐行塞入记忆库。
  - 若文件中使用 `@path/to/doc.md` 引用了子文档，仅在子文档位于已授权目录且确含规则时按需跟进读取，不递归抓取代码源文件。

## 2. Codex / 通用 `AGENTS.md` 与 `GEMINI.md`

- **常见位置**：
  - 工作区内：`./AGENTS.md`、子目录 `*/AGENTS.md`、`./GEMINI.md`
  - 用户本机全局：`~/.codex/AGENTS.md`、`~/.codex/instructions.md`、`~/.gemini/GEMINI.md`
- **提炼要点**：
  - 工作区根 `AGENTS.md` 若已被当前宿主直接作为仓库规则加载，重点询问或提炼其中**跨会话易遗漏的高频踩坑结论、模块职责边界与个人协作偏好**，避免把已每轮自动加载的整篇 `AGENTS.md` 逐字复制成几十条 `S` 级记忆造成双倍上下文开销。
  - 子目录 `AGENTS.md` 提炼时必须在 `content` 中保留所属子目录限定词（例如：“在 `apps/lite/server` 中必须遵循一个接口一个文件……”），防止局部规则被误当成全仓通用规则。

## 3. Cursor / Windsurf / Cline / GitHub Copilot 规则文件

- **常见位置**：
  - Cursor：`.cursor/rules/*.mdc`、`.cursor/rules/*.md`、遗留 `.cursorrules`
  - Windsurf：`.windsurfrules`、`.windsurf/rules/*.md`
  - Cline / Roo：`.clinerules`、`.clinerules/*.md`
  - Copilot：`.github/copilot-instructions.md`、`.github/instructions/*.instructions.md`
- **`.mdc` / `*.instructions.md` Frontmatter 解析**：
  - 检查 YAML 头中的 `description`、`globs`（或 `applyTo`）与 `alwaysApply`：
    - `alwaysApply: true` 且无特定目录限制的核心禁令 → 候选 `tier: "explicit"`（仍受单次 ≤ 8 条上限约束）或 `tier: "durable"`，`kind: "rule"`；
    - 带有 `globs` / `applyTo`（如 `**/*.vue`、`crates/**/*.rs`）的规则 → **必须在提炼后的 `content` 开头写明适用文件范围**（例如：“修改 `.vue` 组件时：顶层区块顺序固定为 `<template>` → `<script>` → `<style>`”），统一存为 `tier: "durable", kind: "rule"`。

## 4. ChatGPT / Claude 网页端导出的记忆文本或 JSON

- **常见形态**：
  - 用户直接粘贴或上传的导出了个人记忆的 `.txt` / `.md` 列表；
  - `memories.json` / `conversations.json` 等结构化导出文件（单文件体积较大时，不要整包 `read` 进上下文；若文件较大且有 `bash` 或分页 `read`，只提取记忆数组字段或分段读取）。
- **提炼要点**：
  - 网页端导出的个人记忆通常混合了长期事实（职业、技术栈、语言偏好）与早已过时的短期事件（如某次旅行、已结束的临时项目）：
    - 长期个人事实与偏好 → `scope: "owner"`（在隔离工作区则为 `"self"`），`tier: "durable"`，`kind: "fact"` 或 `"preference"`；
    - 明确带有旧年份且已完结的一次性琐事 → 在预览中归为“过期短期记录”默认跳过，不污染长期记忆库。
  - 同一主题的多条碎片记忆（例如 3 条都在描述回覆语言与简洁度偏好）先合并为 1 条精炼表述再写入。

## 5. Markdown / Obsidian 个人知识笔记

- 去除双链语法噪音（将 `[[Topic|别名]]` 还原为可读文本 `别名` 或 `Topic`，去掉纯视觉 Callout 装饰符与空白任务框 `- [ ]`）。
- 只抽取笔记中的**明确结论、研究假设、实验口径、个人约定**，不把文献原文摘抄大段写入记忆库（在 Coda for Science 中，大段文献摘录应提示用户使用 `scienceKnowledge` 沉淀为知识卡，而把核心研究假设、统计口径与结论边界写入 `memory`）。

# 内置技能目录（`packages/skills`）

本目录存放内置 Agent 技能资源：`apps/desktop/shell/scripts/stage.ts` 按构建档 `copySkills` 复制到安装包资源 `app/skills/`（Science 独立 App 不打包），外壳启动时经 `syncBundledDirectories` 同步到数据目录 `skills/`（开发构建的同步源为 `packages/skills`）。每个子目录通过 `SKILL.md` 与 `references/` 提供对应创作领域的分步规范（各子目录均无独立的 `readme.md`）。

| 子目录 | 技能名 | 职责 |
| --- | --- | --- |
| `canvas` | `canvas` | 工作台操作手册（`./canvas/SKILL.md`），规范通过工作台工具查询、增删改连节点、整理视口与调用节点函数的操作流程 |
| `episodeWorkflow` | `episodeWorkflow` | 分集制作流程（`./episodeWorkflow/SKILL.md`），融合编剧方法、12 类叙事技法与 11 种美术风格知识，维护剧本、资产与分集工作台 |
| `memoryImport` | `memoryImport` | 记忆文件导入（`./memoryImport/SKILL.md`），将本机或当前工作区内的 `CLAUDE.md`、`AGENTS.md`、Cursor/Windsurf/Copilot 规则、网页端导出记忆或笔记文件脱敏、拆解、预览并分级写入 Coda 分层记忆系统 |
| `workflow` | `workflow` | 视频制作工作流（`./workflow/SKILL.md`），将创意、小说或定稿剧本在当前工作台中制作成文本、图片资产和视频片段（含内嵌 Seedance 分段提示词规范） |

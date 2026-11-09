# Agent 团队子包目录（`packages/teams`）

本目录存放基于 [`@coda/teams-scaffold`](../teamScaffold/readme.md) 构建的多成员协作 Agent 团队子包，遵循 [`docs/pluginSpecification.md`](../../docs/pluginSpecification.md) 新格式清单规范（`schemaVersion: 1`、`type: "team"`、`apiVersion: 1`、严格 SemVer `version`、`repository`、`license`，固定仅在桌面后端运行），构建产物输出至 `build/agents/<name>/` 与 `build/agents/<name>.agent.zip`，供统一的 `runTeam` 工具（Coda、内置 Agent 与对外 MCP 共用）、Work 的 `subAgent` 工具或 A2A 服务调用。

| 子目录 (`name`) | 包名 | 版本 | 许可 | 职责 | 文档 |
| --- | --- | --- | --- | --- | --- |
| `storyboardTeam` | `@coda/team-storyboard` | `2.0.0` | `MIT` | 分镜创作团队示例，由 `director` 统筹、`writer` 编写、`reviewer` 审阅协同完成文字分镜整理 | [readme.md](./storyboardTeam/readme.md) |

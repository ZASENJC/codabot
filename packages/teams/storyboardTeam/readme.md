# 分镜创作团队（`@coda/team-storyboard`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"team"` |
| `name` | `"storyboardTeam"` |
| 包名 | `@coda/team-storyboard` |
| `displayName` | `"分镜创作团队"` |
| `version` | `"0.0.1"`（`team.json` 与 `package.json` 同步） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（团队不在 `team.json` 声明 `environments`，由公共清单固定为桌面后端） |
| `entry` | `"director"` |
| 构建产物与运行目录 | `build/agents/storyboardTeam/`、`build/agents/storyboardTeam.agent.zip` / `data/agents/storyboardTeam/` |

## 功能职责

由导演（`director`）统筹编写（`writer`）与审阅（`reviewer`）成员，根据工作区已有故事和约束协同整理可审阅的文字分镜方案。所有成员仅授予只读文件工具（`read`、`ls`），不执行消耗算力的媒体生成任务，也不自动改写工作区文件。

## 接口与能力

`team.json` 定义入口成员 `entry: "director"` 与 3 位协作成员（通过 `runTeam`、Work `subAgent` 或 A2A `/a2a/storyboardTeam` 调用）：

| 成员名 | 职责说明 (`description`) | 指令文件 (`instructions`) | 委派目标 (`delegates`) | 授权工具 (`tools`) | 私有技能 (`skills`) | 私有知识 (`knowledge`) |
| --- | --- | --- | --- | --- | --- | --- |
| `director` | 明确创作边界、分配编写与审阅任务，交付统一方案。 | `members/director.md` | `["writer", "reviewer"]` | `["read", "ls"]` | `["storyboard"]` | `["continuity.md"]` |
| `writer` | 根据明确的剧情、角色与时长约束编写文字分镜。 | `members/writer.md` | 无 | `["read", "ls"]` | `["storyboard"]` | `["continuity.md"]` |
| `reviewer` | 核查剧情覆盖、镜头可执行性和角色场景连续性。 | `members/reviewer.md` | 无 | `["read", "ls"]` | 无 | `["continuity.md"]` |

- 团队未声明私有 `tools` 插件（不捆绑 `.tool.js`）。
- A2A AgentCard（`createTeamAgentCard`）将 `repository` 映射至 `provider.url` 与 `documentationUrl`。

## 配置规则

- 团队插件无 `configRules` 表单配置；已安装团队可在插件管理中在线编辑 `team.json`、`members/*.md`、`skills/storyboard/SKILL.md` 与 `knowledge/continuity.md`。

## 运行环境与边界

- 仅在桌面后端运行；单文件、解包总大小与 `.agent.zip` 压缩包均不超过 `20 MiB`，条目不超过 `2000` 个。
- 非强制升级安装时，宿主核对 `.codaInstall.json` 的 SHA-256 `fingerprint` 与 `team.json` 的严格 SemVer `version`；存在本地修改或版本未提升时返回 HTTP `409`。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/teams/storyboardTeam typecheck
bun run --cwd packages/teams/storyboardTeam build
```

`NODE_ENV=dev` 下首次构建会安装到 `data/agents/storyboardTeam`（已存在时默认保留本地修改）；显式传入 `NODE_ENV=dev bun run --cwd packages/teams/storyboardTeam build --sync` 时使用 `sync: "replace"` 完整替换开发副本。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`

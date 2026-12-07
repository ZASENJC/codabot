# Coda for Work 协作空间 MCP 接入指南

本文面向需要在外部编程代理、终端自动化脚本、CI/CD 流水线或无桌面环境的主机中接入 **Coda for Work 协作空间（Workspace）** 的用户与运维团队，涵盖本机 Coda MCP 与自建 Cloudflare Worker 远端 `/mcp` 两条同构通道、令牌生成与最小权限边界、开箱即用的客户端配置示例、完整工具参数契约及常见排障方案。

完整架构与权限边界见 [`docs/workWorkspaceDesign.md`](./workWorkspaceDesign.md)（§4、§7、§8）；服务端源码分别位于 [`crates/codaWork/src/tools.rs`](../crates/codaWork/src/tools.rs)、[`crates/codaRuntime/src/builtinTools/workspace.rs`](../crates/codaRuntime/src/builtinTools/workspace.rs)、[`crates/codaRuntime/src/registry/mcpSource.rs`](../crates/codaRuntime/src/registry/mcpSource.rs) 与 [`apps/workspace/src/mcp.ts`](../apps/workspace/src/mcp.ts)。

---

## 1. 双通道架构与选型对照

Coda for Work 协作空间采用“**同一套工具协议、两套按场景分流的 MCP 接入通道**”：

| 对比维度 | 通道 A：本机 Coda 宿主 MCP（`/mcp` & `--coda-mcp-stdio`） | 通道 B：自建 Worker 远端 MCP（`POST <workerOrigin>/mcp`） |
| --- | --- | --- |
| **适用场景** | 运行了 Coda Bot 桌面端，希望本机 Claude Code / Cursor / Codex / Coda Harness 直接读写离线空间或已挂载在线空间 | 无桌面客户端的 Linux 服务器、跳板机、GitHub Actions、CI/CD 或异地团队成员直连在线协作空间 |
| **接入地址** | 本机回环服务 `http://127.0.0.1:<端口>/mcp` 或独立 MCP 端口（stdio 模式通过 `--coda-mcp-stdio` 启动） | 自建 Cloudflare Worker 公网地址 `https://<workerName>.<subdomain>.workers.dev/mcp`（或绑定的自定义域名） |
| **鉴权凭据** | 桌面「设置 → 插件与 MCP → 对外提供 MCP」开启时生成的 64 位十六进制本机 Bearer Token | 协作空间「空间设置 → MCP 与 Agent Token」签发的 **`coda_ws_agent_...`** 最小权限 Agent Token |
| **开放工具数** | **9 个**协作读写与检索工具（本机列举 + 8 个空间业务工具） | **8 个**受限空间业务工具（按 Token `scopes` 动态过滤） |
| **是否支持离线空间** | 支持（可读取与写入本地 SQLite 离线空间，也可操作本机已绑定的在线空间） | 仅在线（直连该 Cloudflare Worker 关联的 D1 数据库） |
| **是否需要 `workspaceId`** | 需传入 `workspaceId`（可先调用 `workspaceList` 查询；工具调用若经宿主包装时可省略） | 不需要（Agent Token 已物理绑定单一协作空间） |
| **暴露的 Skill 资源** | `coda://workspace/ops-kb-skill` | `coda://workspace/ops-kb-skill` |

### 为什么敏感管理与部署能力不通过 MCP 暴露？

以下能力受强安全边界约束，**在任何 MCP 通道（含本机 MCP 与远端 Worker `/mcp`）均硬性禁用**：

1. **Cloudflare 引导预检与一键部署（`workspaceCfPreflight` / `workspaceCfDeploy`）**：仅限本机桌面主人会话调用，且 API Token 必须经原生卡片 [`cfDeployCard.vue`](../apps/desktop/web/src/components/builtinTools/workspace/cfDeployCard.vue) 直接提交至本机 Rust 内存（用完即清，绝不经过模型上下文或外部 MCP）。
2. **界面导航（`openInWorkspace`）**：仅限本机开启了 Coda for Work 界面的主人会话（`Work` 模块 `Enabled` 态）使用；对外 MCP 仅能执行业务数据检索与草稿提交，不能接管 Cloudflare 部署或用户界面控制。
3. **高危管理操作**：知识库审稿箱发布/驳回（`kbReview`）、任意文档/空间/调研表删除、成员角色升降与邀请码签发、调研回收数据的原始 IP（`submitterIp`）导出、R2 管理员密钥轮换均物理禁止经 MCP 暴露。

> **本机 MCP 开放边界说明**：Coda 桌面端 `ToolCatalog` 共包含 12 个协作空间小驼峰工具；`Bot` 对话组在开启 `Work` 模块时可使用对应授权子集，而对外本机 `/mcp` 与 `--coda-mcp-stdio` 仅保留 `workspaceList`、`workspaceSearch`、`workspaceDocRead`、`workspaceKbSearch`、`workspaceKbPropose`、`workspaceTodoList`、`workspaceTodoUpsert`、`workspaceSurveySummary`、`workspaceDocDraft` 共 9 个数据工具（严禁暴露 `workspaceCfPreflight`、`workspaceCfDeploy`、`openInWorkspace`）。

---

## 2. 生成、作用域与吊销 `coda_ws_agent_...` 令牌

仅 `owner` 或 `admin` 角色的协作空间管理员可以管理远端 Agent Token：

1. 在桌面端打开 Coda for Work → 进入目标在线协作空间 → 点击左侧底部 **「空间设置」→「MCP 与 Agent Token」**。
2. 在 **「签发远端受限 Agent Token」** 中填写后点击「创建 Agent Token」：
   - **名称**：建议按接入方命名（如 `prod-jumphost-claude`、`github-actions-ops-kb`），该名称将自动写入每条 `kbProposals` 提案的 `sourceDetail` 溯源字段。
   - **最小权限范围（`scopes`）**：必须严格按需勾选，遵循最小权限原则：

| Scope | 说明 | 解锁的远端 MCP 工具 |
| --- | --- | --- |
| `kb:read` | 只读检索已发布的运维 Runbook 知识库与空间检索 | `workspaceKbSearch`、`workspaceSearch` |
| `kb:propose` | 向待审稿箱提交新建或修订提案（状态固定为 `pending`，**无法直发正式库**） | `workspaceKbPropose` |
| `doc:read` | 只读查询空间检索结果、阅读文档/词条全文、列举 TODO | `workspaceSearch`、`workspaceDocRead`、`workspaceTodoList` |
| `doc:draft` | 在指定分区新建普通文档或调研报告草稿（不可直接写入正式 Runbook） | `workspaceDocDraft` |
| `todo:write` | 查询与新建/乐观锁更新 TODO 便签（不含删除） | `workspaceTodoList`、`workspaceTodoUpsert` |
| `survey:summary` | 查看调研表结构与已物理剥离受访者 IP 的汇总统计 | `workspaceSurveySummary` |

3. **保存明文**：令牌以 `coda_ws_agent_` 开头（共 40+ 字符），**仅在创建瞬间展示一次**；服务端 D1 数据库仅存储其 SHA-256 哈希，丢失后无法找回，只能吊销重建。
4. **吊销**：同一设置页点击对应令牌的 **「吊销」**，Worker 立即拒绝该令牌的所有请求（返回 HTTP `401` / JSON-RPC `-32001`）。

---

## 3. 客户端配置示例（复制即用）

> 提示：远端 `/mcp` 实现标准 **MCP Streamable HTTP（`POST /mcp`）**；本机 MCP 可使用桌面端「设置 → 插件与 MCP → 对外提供 MCP」复制出的 HTTP 地址与 Bearer Token，或使用 `stdio` 模式。注意切勿将真实 `coda_ws_agent_...` 明文提交到 Git 仓库，建议统一放在本机环境变量或私有配置文件中。

### 3.1 Claude Code（`.mcp.json` 或 `~/.claude.json`）

```json
{
  "mcpServers": {
    "codaWorkspace": {
      "type": "http",
      "url": "https://<your-worker>.<your-subdomain>.workers.dev/mcp",
      "headers": {
        "Authorization": "Bearer ${CODA_WS_AGENT_TOKEN}"
      }
    }
  }
}
```

若使用命令行一键注册：

```sh
claude mcp add --transport http codaWorkspace \
  "https://<your-worker>.<your-subdomain>.workers.dev/mcp" \
  --header "Authorization: Bearer ${CODA_WS_AGENT_TOKEN}"
```

### 3.2 Cursor（`.cursor/mcp.json` 或全局 `~/.cursor/mcp.json`）

```json
{
  "mcpServers": {
    "codaWorkspace": {
      "url": "https://<your-worker>.<your-subdomain>.workers.dev/mcp",
      "headers": {
        "Authorization": "Bearer coda_ws_agent_REPLACE_ME"
      }
    }
  }
}
```

### 3.3 Codex CLI（`~/.codex/config.toml`）

```toml
[mcp_servers.codaWorkspace]
url = "https://<your-worker>.<your-subdomain>.workers.dev/mcp"
bearer_token_env_var = "CODA_WS_AGENT_TOKEN"
```

使用前导出环境变量：

```sh
export CODA_WS_AGENT_TOKEN="coda_ws_agent_REPLACE_ME"
```

### 3.4 Coda Harness / Coda Bot 本机接入

- **直接内置调用**：若已在 Coda Bot / Coda Harness 所在主机登录或绑定该协作空间，无需另配远端 MCP，直接由内置 `"workspace"` 折叠工具组提供（Bot 通过 `loadTools({ groups: ["workspace"] })` 展开）。
- **接入另一个协作空间或本机外部 MCP 客户端**：在「设置 → 插件与 MCP → MCP 服务」的「外部 MCP 服务」新增 HTTP 类型服务，URL 填 `https://<your-worker>.<your-subdomain>.workers.dev/mcp`，请求头填入 `Authorization: Bearer coda_ws_agent_...`；请求头随外部 MCP 配置保存在本机 `settings.json`（仅当前用户可读），连接报错时自动脱敏。

### 3.5 `curl` 直接验证 JSON-RPC 2.0 请求

**1) 握手与列举工具（`initialize` / `tools/list`）：**

```sh
curl -sS -X POST "https://<your-worker>.<your-subdomain>.workers.dev/mcp" \
  -H "Authorization: Bearer ${CODA_WS_AGENT_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/list",
    "params": {}
  }'
```

**2) 列出并读取运维规范资源（`resources/list` / `resources/read`）：**

```sh
curl -sS -X POST "https://<your-worker>.<your-subdomain>.workers.dev/mcp" \
  -H "Authorization: Bearer ${CODA_WS_AGENT_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "resources/read",
    "params": {
      "uri": "coda://workspace/ops-kb-skill"
    }
  }'
```

**3) 先检索再提交运维知识库提案（`tools/call`）：**

```sh
curl -sS -X POST "https://<your-worker>.<your-subdomain>.workers.dev/mcp" \
  -H "Authorization: Bearer ${CODA_WS_AGENT_TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 3,
    "method": "tools/call",
    "params": {
      "name": "workspaceKbSearch",
      "arguments": {
        "q": "D1 timeout",
        "serviceName": "gateway",
        "environment": "prod"
      }
    }
  }'
```

---

## 4. `coda://workspace/ops-kb-skill` 运维总结标准流程

所有外部 Agent 在提交运维故障总结前，建议先读取 `coda://workspace/ops-kb-skill` 资源并严格执行四步规约：

1. **写入前先检索防重**：调用 `workspaceKbPropose` 前**必须先调用 `workspaceKbSearch`**（按服务名、环境、标签或关键词检索）。若已有同类故障 Runbook，先通过 `workspaceDocRead` 获取 `docId` 与当前 `revision`，随后在 `workspaceKbPropose` 中传入 `targetDocId` 与 `baseRevision` 提交修订提案。
2. **统一六段正文结构**：
   - `## 现象`（告警表现、错误码、可观测指标异常）
   - `## 影响范围`（受影响服务、环境 `prod` / `staging`、用户或接口范围）
   - `## 排查命令`（只读诊断命令或查询条件，严禁夹带密钥）
   - `## 根因定位`（已确认的缺陷链路与关键证据）
   - `## 止血与修复`（紧急止血、回滚方式与永久修复）
   - `## 后续预防`（监控告警、自动化护栏与巡检建议）
3. **主动脱敏（Secret Hygiene）**：提交前将正文与排查命令中的所有 PEM 私钥、云厂商 AK/SK、API Key（`sk-...`、`AIza...`、`ghp_...`、`coda_ws_agent_...`）、JWT（`eyJ...`）、`Authorization` 头以及含密码的连接串统一替换为 `<REDACTED>`。
4. **审稿箱强制人工审核**：所有提案均以 `pending` 状态写入 `kbProposals`，不会直接覆盖正式运维知识库；服务端与客户端 Secret Scanner 命中任意高危模式后会写入 `secretScanFlags`，在桌面审稿箱标红展示。

---

## 5. 工具契约与参数参考

### 5.1 远端 Worker `/mcp`（8 个受限工具）与本机差异说明

> 重要对照：远端 `/mcp`（[`apps/workspace/src/mcp.ts`](../apps/workspace/src/mcp.ts)）面向单空间直连，参数中不含 `workspaceId`；本机 Coda 宿主 / 本机 `/mcp`（[`crates/codaWork/src/tools.rs`](../crates/codaWork/src/tools.rs)）面向多空间统一调度，除通用字段外额外接受可选 `workspaceId`（并在部分字段名上采用完整英文名，下表已明确标出）。

| 工具名 | 核心参数（远端 Worker `/mcp`） | 本机宿主 `/mcp` 差异字段 | 返回体关键字段 |
| --- | --- | --- | --- |
| `workspaceList` | *(不暴露于远端 `/mcp`)* | 无必填参数（`{}`） | `{ workspaces: WorkspaceSummary[] }`（含 `id`、`name`、`mode`、`role`、`workerOrigin`、`offlineCacheReady` 等，无凭据） |
| `workspaceSearch` | **`q`** (string, 必填), `spaceId?`, `limit?` (1..50) | 使用 **`query`** 替代 `q`，支持 `workspaceId?`, `docType?` (`"doc" \| "runbook" \| "report"`) | `{ docs, todos }`（FTS5 片段匹配） |
| `workspaceDocRead` | `docId` (string, 必填) | 额外支持 `workspaceId?` | `{ id, spaceId, docType, title, contentMd, revision, metaJson, updatedAt, ... }` |
| `workspaceKbSearch` | `q?`, `serviceName?`, `environment?`, `tag?`, `limit?` (1..50) | 使用 **`query?`** 替代 `q`，额外支持 `workspaceId?`, `service?` | `{ runbooks: ... }` |
| `workspaceKbPropose` | `spaceId?` (默认 `sp-ops`), `targetDocId?`, `baseRevision?`, `proposedTitle` (必填), `proposedMd` (必填), `metaJson?` | `spaceId` 必填（如 `sp-ops-kb`），支持 `workspaceId?`, `meta?`, `sourceKind?`, `sourceDetail?` | `{ proposalId, status: "pending", targetDocId, baseRevision, secretScanFlags }` |
| `workspaceTodoList` | `spaceId?`, `status?` (`todo\|doing\|done\|archived`), `assigneeId?`, `tag?`, `limit?` | 额外支持 `workspaceId?`（不含 `limit`） | `{ todos: TodoItem[] }` |
| `workspaceTodoUpsert` | `id?`, `spaceId?` (默认 `sp-general`), `title` (必填), `bodyMd?`, `status?`, `priority?`, `tags?`, `dueAt?` (Unix ms), `linkedDocId?`, `expectedRevision?` | 使用 **`todoId?`** 替代 `id`，额外支持 `workspaceId?`, `assigneeId?`, `sortOrder?`（`dueAt` 可传 ISO8601 或毫秒整数） | `{ id, revision, status, priority, ... }`（版本冲突返回 HTTP `409` / 冲突详情） |
| `workspaceSurveySummary` | `surveyId` (string, 必填) | 额外支持 `workspaceId?` | `{ survey, totalResponses, validResponses, fieldStats, sampleAnswers }`（**已剥离原始 IP**） |
| `workspaceDocDraft` | `spaceId` (必填), `docType?` (`doc\|report`), `title` (必填), `contentMd?`, `parentId?` | 额外支持 `workspaceId?`, `meta?`（`contentMd` 必填） | 新建文档对象（含 `id`、`revision: 1`） |

### 5.2 仅本机 Bot / 桌面宿主可见的高级工具（3 个，MCP 均不开放）

- `workspaceCfPreflight({ accountId? })`：唤起 [`cfDeployCard.vue`](../apps/desktop/web/src/components/builtinTools/workspace/cfDeployCard.vue) 在 Rust 内存中接收 Cloudflare API Token，返回脱敏预检 `CfPreflightResult`（含 `ok`、`sessionId`、`accountId`、`accountName`、`subdomain`、`subdomainReady`、`d1Available`、`r2Available`、`errorCode`、`message`）。非本机主人会话返回 `403`。
- `workspaceCfDeploy({ sessionId, workspaceName, workerName, enableR2?, ownerDisplayName?, d1DatabaseName?, r2BucketName? })`：经主人确认卡批准后创建 D1 与可选 R2、上传内置 Worker 脚本、写入密钥并执行幂等 `/api/bootstrap`，随后把 Owner Token 密封进 OS 钥匙串并清零内存中的 CF API Token。
- `openInWorkspace({ workspaceId, docId?, section? })`：仅在 Coda for Work 模块界面处于 `Enabled` 状态时渲染 [`openWorkspaceCard.vue`](../apps/desktop/web/src/components/builtinTools/workspace/openWorkspaceCard.vue) 跳转卡片并引导导航至 `/workspace/:id`。

---

## 6. 版本冲突、脱敏告警与排查清单

### 6.1 乐观锁 `409` 冲突处理

`workspaceTodoUpsert` 与审稿发布环节严格校对基线版本号：

- **TODO 更新冲突**：传入的 `expectedRevision` 小于远端最新 `revision` 时返回 `409 Conflict` 并附带最新对象（`conflict: true, latest`）。Agent 应先重新读取最新字段合并，再以新的 `revision` 重试提交，禁止盲目覆盖。
- **KB 修订过期**：若提案等待审核期间目标 Runbook 已被其他人更新，`kbReview` 批准时也会返回基线版本冲突，需由审核人或 Agent 基于新 `revision` 刷新提案内容。

### 6.2 常见故障排查

| 现象 / 错误 | 常见原因 | 排查与解决步骤 |
| --- | --- | --- |
| HTTP `401` / JSON-RPC `-32001` | 未携带 `Authorization: Bearer coda_ws_agent_...`、令牌前缀错误、或令牌已被管理员吊销 | 在桌面端「空间设置 → MCP 与 Agent Token」确认令牌状态未吊销；检查客户端配置中环境变量是否生效。 |
| JSON-RPC `-32003`（缺少权限） | 所选 Agent Token 的 `scopes` 未勾选对应工具所需权限 | 按第 2 节对照表签发含所需 scope（如 `kb:propose`、`todo:write`、`survey:summary`）的新令牌并吊销旧令牌。 |
| `CF_SUBDOMAIN_NOT_REGISTERED` | 首次使用 Cloudflare Workers 的账号尚未开通免费 `*.workers.dev` 子域 | 登录 Cloudflare 控制台 → Workers & Pages 注册子域后，在 `cfDeployCard.vue` 直接点击「重试预检」。 |
| 离线缓存只读提示 | 目标在线空间断网或 Worker 不可达，宿主回退至 `<dataRoot>/workspaceCache/<workspaceId>/cache.db` 只读副本 | 恢复网络连接并在桌面端进入空间或调用同步接口后，即可恢复写操作与修订提交。 |
| 审稿箱提示 `secretScanFlags` 标红 | `workspaceKbPropose` 正文疑似包含私钥、AK/SK、Token 或含密码连接串 | 在审稿箱使用「编辑后发布」手动删除或脱敏敏感内容后发布；外部 Agent 应遵循 `coda://workspace/ops-kb-skill` 提前脱敏。 |
| 本机 `/mcp` 找不到协作空间工具 | Coda for Work 模块尚未下载（`Workbench::Missing`），或在设置中停用了 `"workspace"` 内置工具组 | 在「设置 → 模块」下载 Coda for Work，并在工具设置中确认 `"workspace"` 未被停用。 |

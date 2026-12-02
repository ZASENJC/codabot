# 团队运维知识库自动总结规范

面向 Coda Bot、Work 浮窗 Agent、Coda Harness、本机 MCP 以及远端 `/mcp` 接入方：向团队运维知识库提交内容时，必须严格遵守以下流程与脱敏红线。

## 1. 写入前强制检索去重

1. 调用 `workspaceKbPropose` 前，**必须先调用 `workspaceKbSearch`**（按服务名、环境、标签或关键词检索已有 Runbook）。
2. 若已存在同一故障或服务的词条：
   - 携带该词条的 `targetDocId` 与当前 `baseRevision` 提交修订提案，避免重复堆砌孤立词条。
3. 若确属全新故障模式或新服务手册：
   - 不填 `targetDocId`，作为新建提案写入审稿箱。

## 2. 统一运维词条正文结构

请按以下六个标准章节组织 `proposedMd`（精炼、可执行、可复核）：

1. **现象**：告警名称、错误码、报错日志特征与可观测指标异常。
2. **影响范围**：受影响服务、环境（`prod` / `staging`）、接口或用户群体。
3. **排查命令**：可复制执行的只读诊断命令、SQL 或日志过滤条件（**禁止包含真实凭据**）。
4. **根因定位**：触发条件、代码或配置缺陷链路、关键证据摘要。
5. **止血与修复**：立即可用的应急止血步骤与根治方案（注明回滚方式）。
6. **后续预防**：监控告警补齐、自动化护栏与巡检周期建议。

## 3. 强脱敏红线（Secret Hygiene）

- **物理禁止直发正式知识库**：所有 AI 与 MCP 提案一律进入 `kbProposals`（状态 `pending`），必须经具备 `owner / admin / editor` 权限的成员人工审核后发布。
- 提交前必须主动将以下内容替换为 `<REDACTED>` 或占位符：
  - PEM 私钥块（`-----BEGIN ... PRIVATE KEY-----`）
  - 云厂商 AK/SK（`AKIA...`、`LTAI...`）
  - 模型与平台 API Token（`sk-...`、`sk-ant-...`、`AIza...`、`ghp_...`、`xox...`）
  - JWT Token（`eyJ...`）与 HTTP `Authorization: Bearer/Basic ...` 头
  - 含明文密码的数据库或中间件连接串（`postgres://user:pass@host`、`redis://...`）
- 即使未完全剥离，服务端与客户端 Secret Scanner 也会标红告警并在审稿箱强制二次确认。

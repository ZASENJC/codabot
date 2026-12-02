# 应用主目录（`apps`）

本目录存放仓库全部可独立运行或部署的应用工程，按四大核心与独立边缘 Cloudflare Worker 组织。全仓硬性约束见 [`AGENTS.md`](../AGENTS.md)，客户端宿主架构见 [`docs/developerWhitepaper.md`](../docs/developerWhitepaper.md)，云端身份与计费见 [`docs/cloudSso.md`](../docs/cloudSso.md)。

## 目录索引与边界

| 目录 | 定位 | 运行时与职责 | 说明文档 |
| --- | --- | --- | --- |
| `desktop/` | 客户端核心 | Tauri 2 单 Rust 桌面外壳、全端统一 Vue 3 前端、Android 进程内单 Rust 客户端与本地更新测试服 | [desktop/readme.md](./desktop/readme.md) |
| `sso/` | 身份与计费核心 | 三租户注册登录、2FA、OIDC 签发、积分账本与充值服务端及纯前端账户中心 | [sso/readme.md](./sso/readme.md) |
| `gateway/` | 模型与计费网关 | 独立进程 `/v1`、`/v1beta` 在线模型实时核验、路由与计费转发 | [gateway/readme.md](./gateway/readme.md) |
| `lite/` | 线上 Web 核心 | 线上 Web 后端（OIDC BFF + R2 24h 生成结果中继）及容器编排 | [lite/readme.md](./lite/readme.md) |
| `relay/` | 跨端接力中继 | Cloudflare Worker + Durable Object（仅依赖 SSO，不保存工程副本） | [relay/readme.md](./relay/readme.md) |
| `site/` | 官网与下载分发 | Cloudflare Worker（静态页、语言分流、只读 R2 更新包下载） | [site/readme.md](./site/readme.md) |
| `workspace/` | 自建协作空间模板 | 用户自部署 Cloudflare Worker（D1 + 可选 R2，零 `@coda/*` 依赖，提供 TODO/文档/知识库/调研与 `/mcp`） | [workspace/readme.md](./workspace/readme.md) |
| `feedback/` | 问题反馈收集 | Cloudflare Worker + D1，按错误同步私有仓库 Issue | [feedback/readme.md](./feedback/readme.md) |
| `telemetry/` | 匿名使用统计 | Cloudflare Worker + D1（可在隐私设置中关闭） | [telemetry/readme.md](./telemetry/readme.md) |

## 硬性边界摘要

- **禁止跨应用穿透导入**：`apps/*` 之间绝不直接导入彼此源码，共享类型放 [`packages/contracts`](../packages/contracts/readme.md)，路由生成与校验放 [`packages/serverKit`](../packages/serverKit/readme.md)，SSO 与网关共享数据层放 [`packages/ssoData`](../packages/ssoData/readme.md)。
- **桌面与服务端栈分工**：Tauri 桌面客户端后端统一写在 [`crates/*`](../crates/readme.md)（不携带 Bun）；云端服务端（`sso`、`gateway`、`lite`）与独立 Worker 继续使用 Bun / TypeScript。
- **修改规范**：变更任一应用前先阅读对应子目录 `readme.md` 与 [`docs/docMap.md`](../docs/docMap.md)，修改完成后实时同步更新对应文档。

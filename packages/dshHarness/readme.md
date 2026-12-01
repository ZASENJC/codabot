# DeepSeek Harness 接入模块（`@coda/dsh-harness`）

> 按产品系列 D11（2026-12-01），Coda Harness 不再兼容 DSH，本包将在 M2 删除（见 [`docs/productFamily.md`](../../docs/productFamily.md) 第 4.4、7.2 节）。下文描述删除前的现状。

`@coda/dsh-harness` 是桌面端 Coda Bot Work 的本机 DeepSeek Harness（DSH `0.2.x`）受管接入模块，负责探测与启动本机 DSH 子进程、写入运行时隔离补丁，并通过本机临时端口桥接 SSO `/v1` 模型网关、离线自定义供应商与 Coda Bot MCP 工具。

## 公开入口与构建产物

`package.json` 未声明 `exports` 子路径，模块通过构建脚本打包为单文件供桌面服务端动态加载：

| 文件 | 角色 | 职责 |
| --- | --- | --- |
| `./src/index.ts` | 模块源码入口 | 默认导出模块定义 `{ id: "deepseekHarness", label: "Coda Bot Work", create(host) }`，实现环境探测、子进程生命周期、按模型协议注入 `coda` / `coda-responses` 路由、本机 `/v1/chat/completions` 与 `/v1/responses` 代理及探测联动、MCP 挂载、WebSocket 实时状态同步与 `dispatch(action, input)` 动作分发 |
| `./build.ts` | 构建脚本 | 使用 `Bun.build` 将 `./src/index.ts` 打包输出至仓库根目录 `build/modules/deepseekHarness.module.js` |

## 职责与边界

- **内部依赖**：`@coda/file`（受管文件读写与原子写入）、`@coda/identity`（`@coda/identity/oidc` 的 `createSafeOutboundFetch` 与 `@coda/identity/types` 的 `tenantLabels`）。
- **使用方**：
  - `apps/desktop/shell/scripts/build.ts`：桌面构建时执行本包 `build` 脚本生成模块产物。
  - `apps/desktop/server/src/utils/modules/index.ts`：从数据目录或 `build/modules/` 加载 `deepseekHarness.module.js` 并注入 `Host` 上下文。
  - `packages/workbench`（`src/module/index.vue`、`src/codaWork.ts`）：经宿主 `/api/modules/*` 调用模块的 `scan`、`start`、`state`、`createWorkspace`、`createSession`、`selectModel`、`sendPrompt` 等动作。
- **明确不做**：
  - 不读取或导入用户原有 `DSH_HOME` 的供应商配置、`.credentials.yaml` 或 `.env`（调用 `importCredentials` 直接返回 403）。
  - 不将 SSO Access Token 或离线自定义供应商明文 API Key 写入 DSH 配置文件；DSH 仅持有 `127.0.0.1` 临时端口与单实例随机 `CODA_DSH_BRIDGE_KEY` / `mcpKey`。
  - 不允许使用未纳入当前 `coda` 目录的模型；账号或租户切换后立即使在途请求失效（返回 409）并要求刷新模块。
  - `sendPrompt` 强制校验已有 `sessionId` 与所选项目（`workspaceId` / `cwd`）的归属关系，跨项目混用会话直接拒绝（返回 409）。
  - 媒体生成工具固定写入按租户与用户隔离的 `data/deepseekHarness/media/<siteId>/<userId>` 素材工作区，不直接修改用户代码工作区。

## 常用命令

```sh
bun run --cwd packages/dshHarness typecheck
bun run --cwd packages/dshHarness build
```

## 相关文档

- [AGENTS.md · 三租户身份与 Cloud SSO](../../AGENTS.md#三租户身份与-cloud-sso详见-docscloudssomd)
- [双端模块边界 · 独立 Harness 模块（`docs/moduleBoundaries.md`）](../../docs/moduleBoundaries.md#独立-harness-模块)

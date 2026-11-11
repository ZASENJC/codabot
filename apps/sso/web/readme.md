# Cloud SSO 前端 (`@coda/cloud-sso-web`)

基于 Vue 3 的三租户统一身份与账户中心纯前端应用，提供登录注册、OIDC 授权同意与退出确认、账户总览、钱包充值、用量明细、安全设置及管理员后台界面。

## 目录结构

`src/` 下无子目录，按页面面板与接口模块组织：

| 路径 | 用途 |
| --- | --- |
| `src/main.ts` | Vue 应用挂载入口 |
| `src/app.vue` | 顶层容器：根据 URL 查询参数（`mode`、`tenant_hint`）与路径切换登录、OIDC 授权/退出确认、账户中心与管理后台 |
| `src/router.ts` | 基于 History API 的前端路由解析与导航控制（支持 `/` 总览及 `/sso/wallet`、`/sso/usage`、`/sso/security`、`/sso/admin/*`） |
| `src/api.ts` | `/api/sso/*` 身份、租户列表、账户、TOTP、用量、跨端接力开关与 OIDC 同意接口封装 |
| `src/payApi.ts` | `/api/sso/pay/*` 充值选项、套餐与订单接口封装 |
| `src/adminApi.ts` | `/api/sso/admin/*` 管理后台读写接口与类型定义 |
| `src/authStage.vue` | 登录、授权、退出与无权限页共用的官网风格外框（胶囊导航、字符潮汐背景、居中卡片） |
| `src/glyphTide.js` | 字符潮汐背景（MIT，复制自 `apps/site/src/vendor/`，修改时两处同步） |
| `src/authPanel.vue` | 三租户登录、注册、邮箱验证码、双重验证与密码重置面板 |
| `src/consentPanel.vue` | OIDC 客户端授权同意、账号切换确认与退出确认面板 |
| `src/accountPanel.vue` | 账户中心总览、安全设置（TOTP、恢复码、跨端接力开关）与租户权益展示面板 |
| `src/walletPanel.vue` | `coda` 租户积分余额与在线充值：套餐、快捷金额、自定义金额，支付宝/微信支付/银行卡，微信付款码弹层 |
| `src/usagePanel.vue` | 模型调用记录与积分消耗明细面板 |
| `src/adminPanel.vue` | 管理员后台面板（用户、渠道、模型定价、客户端、订单与系统设置） |
| `src/turnstile.ts` | 人机验证脚本按需加载器（按当前生效供应商单选加载 Cloudflare Turnstile 或自托管 Cap Web Component） |
| `src/turnstileBox.vue` | 人机验证组件（支持 Cloudflare Turnstile 与自托管 Cap `zh-cn` 二选一，卸载与切换即清空令牌） |
| `src/switchField.vue` | 原生无障碍开关控件组件 |
| `src/dialogFocus.ts` | 弹窗焦点锁定与 `Esc` 关闭工具 |
| `src/style.scss` | 基于 `--ui*` 语义 token 的全局与组件样式 |

## 与其他应用和包的边界

- **调用对象**：通过同源 `/api/sso/*` 与 `/oidc/*` 调用 `apps/sso/server`（开发模式下由 Vite 代理到 `127.0.0.1:${CODA_SSO_PORT || 3010}`）；构建产物 `build/cloudSsoWeb` 由 `apps/sso/server` 在根路径 `/` 与 `/sso/*` 下托管。
- **依赖的 `@coda/*` 包**：`@coda/identity`（仅导入 `@coda/identity/types` 的类型与租户显示名常量）；`@coda/node-shared`（仅导入 `@coda/node-shared/qrCode` 渲染微信付款码，纯 Vue 组件，不引入其他依赖）。
- **边界与不做事项**：与后端及其他应用源码互不导入，只经 HTTP 交互；**仅提供纯前端界面，不承担任何鉴权或计费信任决策**；不保存令牌，仅通过同源 HttpOnly Cookie（`__Host-codaSso` / `codaSso`）维持会话；只向服务端传 `tenant_hint` 预选登录页，不提交站点地址、issuer、用户 ID 或角色。

## 开发与构建命令

仓库根目录 `package.json`：

- `bun run dev:cloudSsoWeb`：启动 Vite 开发服务器（固定 `127.0.0.1:5175`）
- `bun run build:cloudSsoWeb`：构建前端产物至 `build/cloudSsoWeb`

本目录 `apps/sso/web/package.json`：

- `bun run dev`：运行 `vite --host 127.0.0.1 --port 5175 --strictPort`
- `bun run build`：运行 `vite build` 输出至 `../../../build/cloudSsoWeb`
- `bun run typecheck`：运行 `vue-tsc` 类型检查

## 部署相关文件

- `vite.config.ts`：配置静态资源基准路径 `base: "/sso/"`、`/api/sso` 与 `/oidc` 开发代理，以及构建输出目录 `../../../build/cloudSsoWeb`。
- `../server/dockerfile`：在镜像构建阶段同时执行 `bun run build:cloudSsoWeb` 并将 `/app/build/cloudSsoWeb` 拷入运行镜像交由 `apps/sso/server` 托管。

## 关键约定

- 仅使用 Vue 3 与原生语义元素，不引入 Element Plus、TDesign 或任何第三方 UI 组件库，样式共用 `--ui*` 语义 token，对话框具备焦点锁定与 `Esc` 关闭，移动端（`<= 760px`）改为底部弹层（见 [`AGENTS.md` 三租户身份与 Cloud SSO](../../../AGENTS.md#三租户身份与-cloud-sso)）。
- 账户中心总览直接在 `https://auth.codabot.app` 根路径 `/` 提供，子页面在 `/sso/` 下，但 SSO Origin 固定为根域名，不得把 `/sso/` 页面路径作为 Origin（见 [`AGENTS.md` 本地测试与桌面落地](../../../AGENTS.md#本地测试与桌面落地)）。

## 相关文档

- [三租户身份与 Cloud SSO](../../../docs/cloudSso.md)
- [模块边界](../../../docs/moduleBoundaries.md)
- [开发指南](../../../docs/development.md)

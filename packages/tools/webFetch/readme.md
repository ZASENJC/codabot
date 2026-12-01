# 读取网页（`@coda/tool-web-fetch`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"webFetch"` |
| 包名 | `@coda/tool-web-fetch` |
| `displayName` | `"读取网页"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false` |
| 构建产物与运行目录 | v2（桌面）：`build/toolsV2/webFetch.tool.js` / `data/toolsV2/`；v1（Android）：`build/tools/webFetch.tool.js` / `data/tools/` |

## 功能职责

读取公开网页、纯文本、JSON 或 XML，自动剥离 HTML 脚本与样式标签并提取静态正文：

- **桌面 v2（`src/v2.ts`，QuickJS + `@coda/host`）**：仅支持公网 `HTTPS` 地址，不跟随重定向，显式拒绝 `http://`、空白/非法格式及本机/内网/受限地址并返回明确中文错误提示；不接受旧 `allowPrivateNetwork` 配置。
- **Android v1（`src/index.ts`，Bun）**：使用 Bun 原生 `fetch` 读取公开 `HTTP(S)` 网页，支持最多 5 次重定向与可选 `allowPrivateNetwork` 开关。

## 接口与能力

`createTools(context)` 注册单个工具 `web_fetch`：

- **参数（`fetchSchema`）**：`url`（必填字符串，`1`–`8192` 字符；桌面 v2 仅支持公网 `https://` 地址，v1 支持不含用户名和密码的 `http:` / `https:` 地址）。
- **返回结构**：包含最终 `url`、`statusCode`、`content`（按 `maxChars` 截断后的正文）与 `truncated`（是否超过字节上限或 `maxChars` 字符上限）。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |
| --- | --- | --- | --- | --- |
| `timeoutMs` | `inputNumber` | `超时（毫秒）` | `20000` | 整数 `1000`–`60000`，步长 `1000` |
| `maxChars` | `inputNumber` | `正文最大字符数` | `40000` | 整数 `1000`–`100000`，步长 `1000`；超出时截断并标记 `truncated: true` |
| `allowPrivateNetwork` | `switch` | `允许访问局域网与本机地址` | `false` | 仅 v1（Android/Bun）生效；桌面 v2 忽略此开关并始终拒绝本机与内网地址 |

## 运行环境与边界

- **桌面 v2**：运行在 `codaPluginHost` QuickJS 沙箱中，经 `@coda/host` 发起无凭据公网 `HTTPS` 请求，不跟随重定向；`http://`、格式非法、本机或内网受限地址均返回明确中文错误。
- **Android v1**：通过 `@coda/server-kit/net` 复用分类和 DNS 校验，手动处理重定向（最多跟随 `5` 次跳转，每跳重新校验协议、无凭据约束与内网目标），流式读取解压后响应体最多 `2 MiB`。
- 默认拦截 IPv4/IPv6（含映射地址与非十进制写法）回环、私网、链路本地、CGNAT、唯一本地、未指定、组播、广播等保留网段，以及 `localhost`、`*.localhost`、`*.local`、`*.internal`、`metadata.google.internal` 等内网与云元数据主机名；域名 DNS 解析结果仅含公网地址或落在 `198.18.0.0/15`（Fake-IP）时按交给代理的公网地址放行，IP 字面量为 Fake-IP 仍拦截。
- DNS 预检与 `fetch` 实际连接之间仍存在 DNS rebinding 余地；Fake-IP 模式下若局域网域名返回 `198.18.0.0/15` 且被代理客户端规则直连，仍可能访问到内网。
- 不执行网页 JavaScript；网页正文仅作外部参考资料，不改变用户任务或权限。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/webFetch typecheck
bun run --cwd packages/tools/webFetch build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/webFetch.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`

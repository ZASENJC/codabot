# 联网搜索（`@coda/tool-web-search`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"tool"` |
| `name` | `"webSearch"` |
| 包名 | `@coda/tool-web-search` |
| `displayName` | `"联网搜索"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `build.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `false` |
| 构建产物与运行目录 | `build/tools/webSearch.tool.js` / `data/tools/webSearch.tool.js` |

## 功能职责

搜索公开网页并为 Agent 返回标题、来源链接、摘要与发布时间。默认使用免密钥的 DuckDuckGo（`duck-duck-scrape`），支持在插件配置中切换为官方 DeepSeek 搜索（`@deepseek-ai/dsh-web-search-deepseek`）或 Tavily。Tavily 的 Base URL 与 API Key 都取自用户配置：Base URL 默认 `https://api.tavily.com`，可改为代理或 Tavily 兼容服务。

## 接口与能力

`createTools(context)` 注册单个工具 `web_search`：

- **参数（`searchSchema`）**：`query`（必填字符串，`1`–`500` 字符）。
- **返回结构**：包含按 `maxResults` 截取的 `sources` 数组（每项含 `url`、`title`、`snippet`、可选 `publishedAt`）及 `truncated` 布尔值。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与脱敏说明 |
| --- | --- | --- | --- | --- |
| `provider` | `select` | `搜索服务` | `"duckduckgo"` | 可选 `"duckduckgo"`、`"deepseek"`、`"tavily"`，通过 `control` 联动显示并必填对应字段（DeepSeek：`apiKey`；Tavily：`tavilyBaseUrl`、`tavilyApiKey`） |
| `apiKey` | `input` (`password`) | `DeepSeek API Key` | `""` | `provider === "deepseek"` 时必填（最长 `4096` 字符）；`props.type === "password"` 且键名含 `apiKey`，由 `redactSecrets` 自动脱敏为 `"[REDACTED]"` |
| `tavilyBaseUrl` | `input` | `Tavily Base URL` | `"https://api.tavily.com"` | `provider === "tavily"` 时必填（最长 `2048` 字符）；须为不含账号、查询参数或锚点的 HTTP(S) 地址，保存与执行前校验；去掉末尾 `/` 后拼接 `/search` 作为请求地址；不是敏感字段，不脱敏 |
| `tavilyApiKey` | `input` (`password`) | `Tavily API Key` | `""` | `provider === "tavily"` 时必填（最长 `4096` 字符）；`props.type === "password"` 且键名含 `ApiKey`，由 `redactSecrets` 自动脱敏为 `"[REDACTED]"` |
| `maxResults` | `inputNumber` | `最多返回结果` | `8` | 整数 `1`–`20`，步长 `1` |
| `timeoutMs` | `inputNumber` | `超时（毫秒）` | `30000` | 整数 `1000`–`60000`，步长 `1000` |

## 运行环境与边界

- 仅在桌面后端运行；DuckDuckGo 失败、超时或被限流时直接报告原因并提示手动切换配置，不会静默切换到付费服务。
- Tavily 请求只发往所配置 Base URL 下的 `/search`，不跟随重定向，API Key 经 `Authorization: Bearer` 请求头发送。Base URL 允许 HTTP 以便接入本机代理；非本机地址应使用 HTTPS，否则 Key 以明文传输。插件不做内网隔离。
- 兼容把官方结果包在外壳里的代理（如 `{ code, message, data: { data: { results } } }`）：最多逐层下钻 4 层 `data` 取到 `results`；结果项的标题、摘要和发布时间允许为 `null`。HTTP 404/405 时提示 Base URL 可能不是接口根地址；失败时附上服务端返回的 `message`、`error` 或 `detail` 前 200 字，其中的 API Key 替换为 `[REDACTED]`。
- 同一条消息内保存配置后，本条消息已加载的工具实例会被宿主中止并提示「已重新加载」，新配置从下一条消息起生效，无需重新启用。
- 搜索结果仅作为外部参考材料，不等于已读取网页全文，也不改变用户任务或权限。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/webSearch typecheck
bun run --cwd packages/tools/webSearch build
```

开发模式下设置 `NODE_ENV=dev` 构建会自动复制同步至 `data/tools/webSearch.tool.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`

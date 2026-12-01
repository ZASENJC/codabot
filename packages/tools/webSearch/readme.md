# 联网搜索（`@coda/tool-web-search`）

## 清单与标识

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `2` / `2` |
| `type` | `"tool"` |
| `name` | `"webSearch"` |
| 包名 | `@coda/tool-web-search` |
| `displayName` | `"联网搜索"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop"]`（工具插件不在 `buildV2.ts` 声明，固定为桌面后端） |
| `components` / `configComponent` | `[]` / `true`（`src/configPanel.vue`） |
| 构建产物与运行目录 | `build/toolsV2/webSearch.tool.js` / `data/toolsV2/webSearch.tool.js` |

## 功能职责

通过宿主 `search` 服务搜索公开网页并为 Agent 返回标题、来源链接、摘要与发布时间。默认使用免密钥的 DuckDuckGo，支持在插件配置中切换为官方 DeepSeek 搜索或 Tavily，支持按次指定包含/排除域名、时间范围与搜索深度，并在配置面板提供「测试连接」验证连通性。Tavily 的 Base URL 与 API Key 都取自插件配置：Base URL 默认 `https://api.tavily.com`，可改为兼容服务的公开 HTTPS 根地址。

## 接口与能力

1. **Agent 工具 `web_search`（`createTools(context)` 注册）**：
   - **参数（`searchParameters`，`additionalProperties: false`）**：
     - `query`（必填字符串，`1`–`500` 字符）：公开网页检索关键词。
     - `includeDomains`（可选字符串数组，最多 `20` 项）：限定结果域名列表（如 `["stats.gov.cn", "worldbank.org"]`）；自动剥离无凭据 `https://` 前缀与尾部 `/`、转小写、去重并严格校验公开多标签域名格式，拒绝路径、查询参数、锚点、通配符、IP 字面量及本机/内网/保留域名。
     - `excludeDomains`（可选字符串数组，最多 `20` 项）：按次排除域名列表（同套归一化校验）；执行时与插件配置 `defaultExcludeDomains` 合并去重，合并上限 `40` 项。
     - `timeRange`（可选枚举 `"day" | "week" | "month" | "year"`）：时间范围过滤。
     - `depth`（可选枚举 `"basic" | "advanced"`）：搜索深度，缺省读取插件配置 `defaultDepth`（默认 `"basic"`）。
   - **返回结构**：包含按 `maxResults` 截取的 `sources` 数组（每项含 `url`、可选 `title`、`snippet`、`publishedAt`）及 `truncated` 布尔值。
2. **配置组件与 `manage` 动作（`src/configPanel.vue`）**：
   - 完整渲染插件全部配置项，并提供「测试连接」按钮调用 `manage("testConnection", { config }, signal)`。
   - 若草稿中密钥为 `"[REDACTED]"` 或未提供，后端自动回退插件当前已保存配置中的真实密钥发起一次 `maxResults: 1` 的连通性搜索，返回 `{ ok, provider, elapsedMs, resultCount }`，绝不在返回结果中回传密钥。

## 配置规则

| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与脱敏说明 |
| --- | --- | --- | --- | --- |
| `provider` | `select` | `搜索服务` | `"duckduckgo"` | 可选 `"duckduckgo"`、`"antigravity"`（DeepSeek）、`"tavily"`，联动显示并校验对应字段（DeepSeek：`apiKey`；Tavily：`tavilyBaseUrl`、`tavilyApiKey`） |
| `apiKey` | `input` (`password`) | `DeepSeek API Key` | `""` | `provider === "antigravity"` 时必填（最长 `4096` 字符）；`sensitive: true` 且 `props.type === "password"`，由 `redactSecrets` 自动脱敏为 `"[REDACTED]"`，保存时拒绝提交占位符 |
| `tavilyBaseUrl` | `input` | `Tavily Base URL` | `"https://api.tavily.com"` | `provider === "tavily"` 时必填（最长 `2048` 字符）；须为不含凭据、查询参数、锚点、IP 字面量或内网保留地址的公开 `https://` 根地址，去掉末尾 `/` 后拼接 `/search` 且不跟随重定向 |
| `tavilyApiKey` | `input` (`password`) | `Tavily API Key` | `""` | `provider === "tavily"` 时必填（最长 `4096` 字符）；`sensitive: true` 且 `props.type === "password"`，由 `redactSecrets` 自动脱敏为 `"[REDACTED]"`，保存时拒绝提交占位符 |
| `defaultDepth` | `select` | `默认搜索深度` | `"basic"` | 可选 `"basic"` 或 `"advanced"`，作为 `web_search` 未传入 `depth` 时的默认值 |
| `defaultExcludeDomains` | `input` (`textarea`) | `默认排除域名` | `""` | 支持多行或逗号分隔域名字符串（兼容字符串数组），保存时逐项校验为公开多标签域名、去重并归一化为换行分隔字符串（最多 `20` 个） |
| `maxResults` | `inputNumber` | `最多返回结果` | `8` | 整数 `1`–`20`，步长 `1` |
| `timeoutMs` | `inputNumber` | `超时（毫秒）` | `30000` | 整数 `1000`–`60000`，步长 `1000` |

## 运行环境与边界

- 仅在桌面 QuickJS 沙箱与宿主 `search` 服务（`crates/codaRuntime/src/plugins/services/search.rs`）协同运行，权限声明为 `capabilities: { services: ["search"] }`；密钥仅由宿主保存于 `settings.json` 的 `toolConfigs.webSearch`，绝不读写 `~/.tavily/config.json` 等任何外部目录。
- 多引擎原生适配与兜底过滤：
  - `tavily`：原生映射 `search_depth`（`depth`），并在非空时附带 `include_domains`、`exclude_domains` 与 `time_range`。
  - `duckduckgo`：将前 `5` 个 `includeDomains` 拼接为 `(site:a.com OR site:b.com)`、前 `8` 个 `excludeDomains` 拼接为 `-site:x.com` 并限制总查询长度不超过 `900` 字符；`timeRange` 映射为 `df` 参数（`d`/`w`/`m`/`y`，未传为 `a`）；忽略 `depth`。失败、超时或被限流时直接报告原因，不静默切换付费服务。
  - `antigravity`（DeepSeek）：在搜索提示词中附带域名限定与时间范围约束说明。
  - 统一后置兜底：对三类引擎返回的 `url` 解析 host 后强制执行 `excludeDomains` 过滤与 `includeDomains` 白名单筛选（精确匹配或子域名 `.domain`），并在筛选后截断至 `maxResults`。
- 兼容把官方 Tavily 结果包在外壳里的代理（如 `{ code, message, data: { data: { results } } }`）：最多逐层下钻 4 层 `data` 取到 `results`；HTTP 404/405 时提示 Base URL 可能不是接口根地址；异常文本中的 API Key 一律替换为 `[REDACTED]`。
- 搜索结果仅作为外部参考材料，不等于已读取网页全文，也不改变用户任务或权限。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd packages/tools/webSearch typecheck
bun run --cwd packages/tools/webSearch build:v2
```

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`

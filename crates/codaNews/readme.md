# `coda-news`（`crates/codaNews`）

Coda News 的原生 Rust 资讯引擎 crate，负责 `<data>/news/news.db` SQLite 持久化与云端离线镜像、安全出站 HTTPS 抓包与 SSRF 防护、云端增量同步与回退、本地 RSS/Atom/JSON Feed 与 OPML 2.0 订阅解析、静态 HTML-to-Clean-Markdown 正文清洗（带 SPA/付费墙降级），以及按需三口吻锐评与双语译文提示词编排和缓存。设计规格与全仓约束见 [`docs/newsDesign.md`](../../docs/newsDesign.md) 与 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

## 模块结构与公开入口

| 模块 | 职责与公开接口 |
| --- | --- |
| `lib` / `error` | 与 `@coda/contracts/news` 1:1 对应的 camelCase DTO、`newsSpec`（`expectedHostVersion = 2`）、`isNewsRoutePath()` 路由判定与统一 `NewsError` 状态码映射 |
| `db` | `NewsDb`（`Send + Sync + Clone`，仅存 `dataRoot` 并于 `tokio::task::spawn_blocking` 内打开 `SQLITE_OPEN_NOFOLLOW` + WAL / Linux 网络或 FUSE 挂载卷自动降级 `DELETE` / Windows UNC 锁连接），管理 `cloud_channels`、`cloud_editions`、`cloud_items`（30 天及最近 14 期保留窗口）、`local_sources`、`local_items`、`item_states`、`article_cache`（64 MiB / 500 条 LRU）与 `ai_cache` |
| `outbound` | `NewsOutbound`（`rustls` + `ring` + 平台证书校验）：`fetchPublic` 强制 `https://`、禁凭据 URL、复用 `coda_core::origin::resolvePublicAddresses` 锁定公网单播 IP、手工限跳最多 5 跳重验、4 MiB 体积上限与 `CancellationToken`；`fetchCloud` 仅在显式配置本机回环地址时允许直连无重定向联调，否则严格委托 `fetchPublic` |
| `cloudSync` | `resolveCloudBaseUrl`、`syncCloud`（15 秒防抖、`ETag`/`If-Modified-Since` 条件请求与离线镜像回退）与 `refreshAll`/`refreshSource` |
| `rss` | 纯 Rust `parseFeed`（RSS 2.0 / Atom / JSON Feed 1.0–1.1，编码探测、URL 规范化去重、相对路径解析、防 XSS 剥离标签）与 `parseOpml` / `exportOpml`（OPML 2.0 导入导出，强制 `https://`） |
| `reader` | 纯 Rust `extractCleanArticle`：剥离脚本/样式/导航/外链像素图、优先抽取 `<article>` / `<main>` 转 Clean Markdown；遇到二进制、SPA 动态页或防爬/付费墙提示时优雅降级为摘要卡片 |
| `companion` | `NewsModelClient` 宿主注入 trait、`<untrusted_news_content>` 不可信输入隔离的三口吻锐评（`gossip` / `roast` / `deep`）与双语对照/译文提示词构造及无模型离线回退摘要 |

## 宿主注入 Trait 与安全边界

- **宿主注入 Trait**：`NewsModelClient`（流式模型补全，由 `codaRuntime` 的 `routes/news/modelBridge.rs` 基于 `ModelAuthority` 实现）；明文凭据与模型鉴权一律留在宿主 `codaCore` / `codaRuntime`，本 crate 不持有任何密钥。
- **反爬与合规红线**：客户端绝不直连 X、不启动无头浏览器绕过验证码或付费墙，遇到受限站点只做体面摘要降级。

## 常用检查命令

```sh
cargo check -p coda-news --locked
cargo clippy -p coda-news --locked -- -D warnings
```

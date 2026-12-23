# 客户端 Rust 核心模块目录（`crates`）

原生 iOS 的组合入口在 [apps/ios](../apps/ios/readme.md)，按特性复用本目录的运行时。[会话恢复](../docs/iosNativeDesign.md#43-覆盖安装后的会话恢复)在原生宿主启动阶段完成。跨端接口生成见[开发白皮书](../docs/developerWhitepaper.md)。

本目录存放客户端原生 Rust 核心 crate，与桌面外壳及原生 iOS 入口共同登记在根 `Cargo.toml` workspace 下并共用根 `Cargo.lock`。客户端 Rust 开发、锁语义、跨语言契约与内嵌规则唯一以 [`docs/developerWhitepaper.md`](../docs/developerWhitepaper.md) 与 [`AGENTS.md`](../AGENTS.md) 为准。

## 模块职责与依赖层级（自底向上）

| 目录（小驼峰） | Cargo 包名 | 依赖本目录模块 | 核心职责 | 说明文档 |
| --- | --- | --- | --- | --- |
| `codaBundler/` | `coda-bundler` | — | 编译期纯 Rust `oxc` TS 转译、浏览器预检函数提取与 `@coda/bot` 白名单 ESM 打包（供 `build.rs` 消除对 Bun 的调用） | [codaBundler/readme.md](./codaBundler/readme.md) |
| `codaContracts/` | `coda-contracts` | — | C1–C4 跨语言类型与路由登记（`generated.rs`、`clientRoutes.rs`，严禁手改） | [codaContracts/readme.md](./codaContracts/readme.md) |
| `codaCore/` | `coda-core` | `coda-contracts`（可选） | 数据目录、工程租约 `Leases`、单一写队列 `WriteQueue`、系统钥匙串 `Vault`、桌面账号/接力/离线供应商/LAN TLS、回环网关、进程组与更新验签 | [codaCore/readme.md](./codaCore/readme.md) |
| `codaDocs/` | `coda-docs` | `coda-core` | 通用原生文档引擎（基础能力层，D0a–D5 已实现 `read` / `ooxml` / `session` / `render` / `pdf` / `word` / `excel` / `ppt` / `desktopWorker` / `full`：24 种文档格式识别与抽取/光栅化子进程 `--coda-doc-extract-worker`、ZIP/CFBF 安全容器与原样拷贝写回、文字整形与 2D 光栅化、原生 PDF 查看/批注表单与 `krilla` 生成、原生 Word DocIR 局部写回与修订批注、原生 Excel 紧凑网格与 100 函数增量公式引擎、原生 PPT 四级继承/187 预设形状/局部写回与模板化生成、常驻会话子进程 `--coda-doc-session-worker` 与安全流式写回） | [codaDocs/readme.md](./codaDocs/readme.md) |
| `codaHost/` | `coda-host` | `coda-contracts`、`coda-core` | C1 插件宿主能力门禁（`Invocation`、`Dispatcher`、受限文件/网络/KV/路由与服务桥 trait） | [codaHost/readme.md](./codaHost/readme.md) |
| `codaKernel/` | `coda-kernel` | `coda-contracts`、`coda-core` | 进程内嵌入 `codacli` 引擎，适配 C3 v2 会话树、媒体引用块与模型传输 | [codaKernel/readme.md](./codaKernel/readme.md) |
| `codaPluginHost/` | `coda-plugin-host` | `coda-contracts`、`coda-host` | QuickJS（`rquickjs`）自定义 v2 工具插件沙箱，以及编译期内嵌 `@coda/bot` 的 `PolicyWorker` | [codaPluginHost/readme.md](./codaPluginHost/readme.md) |
| `codaWork/` | `coda-work` | `coda-contracts`、`coda-core`、`coda-docs`（构建期 `[build-dependencies]` 依赖 `coda-bundler`） | Coda for Work 专属后端（`workbench` 模块规格、最近工程列表、离线协作空间 SQLite FTS5、CF 一键部署器、Secret Scanner、钥匙串凭据、`.codaWorkspace.zip` 便携归档与 35 个协作空间工具，由 `coda-runtime` `work` feature 可选链接） | [codaWork/readme.md](./codaWork/readme.md) |
| `codaHarness/` | `coda-harness` | `coda-core` | Coda Harness 专属后端（`harness` 模块规格、编程工作区目录校验与路由判定、远程 VPS 中枢与工作树镜像同步引擎、外部 ACP 内核中枢 `acp/`（`agy` 与本机 `dsh`）、内嵌 `dsh` 插件「Coda 模型路由」与本机 Codex CLI 适配器 `codex/`，由 `coda-runtime` `harness` feature 可选链接）；子目录 `agent/` 是独立 workspace 成员 `coda-harness-agent`（可选远端助手，不依赖 `coda-harness`） | [codaHarness/readme.md](./codaHarness/readme.md) |
| `codaScience/` | `coda-science` | `coda-contracts`、`coda-core`、`coda-docs` | Coda for Science 原生科研后端（强制论文独立工作区、BibTeX 同步、`rusqlite` FTS5+向量 RRF 索引、四大公开信源、Zotero 只读桥接、系统 OCR 与分页多模态 OCR、文稿修改建议账本与按页摘录、异构圆桌与绘图留痕，由 `coda-runtime` `science` feature 可选链接） | [codaScience/readme.md](./codaScience/readme.md) |
| `codaNews/` | `coda-news` | `coda-core` | Coda News 原生资讯引擎（`<data>/news/news.db` SQLite 离线镜像与状态持久化、`NewsOutbound` SSRF 安全出站、云端同步、本地 RSS/Atom/JSON Feed 与 OPML 导入导出、HTML 转 Clean Markdown 正文清洗与三口吻/双语伴读提示词及缓存，由 `coda-runtime` `news` feature 可选链接） | [codaNews/readme.md](./codaNews/readme.md) |
| `codaMobile/` | `coda-mobile` | — | Android 移动端协议校验、Keystore 凭据存储与前台服务 JNI 桥 | [codaMobile/readme.md](./codaMobile/readme.md) |
| `codaDeviceScreen/` | `coda-device-screen` | — | 设备屏幕工作进程（`--coda-device-screen-worker`）：配合 UU 远程，为控制设备建立虚拟屏、铺满窗口并翻译触摸手势（仅桌面 `product-bot` 档链接，支持 macOS 与 Windows） | [codaDeviceScreen/readme.md](./codaDeviceScreen/readme.md) |
| `codaRemoteDesktop/` | `coda-remote-desktop` | — | 宿主机桌面远程控制独立媒体工作进程（`--coda-remote-desktop-worker` / `--coda-remote-desktop-probe`）：Windows、macOS、Linux X11 / Wayland 采集、H.264 与可选 HEVC / AV1 编码与键鼠输入、`str0m` WebRTC 推流及 `control` 数据通道（仅桌面 `product-bot` 可选链接，Android/iOS 与独立 App 档不链接） | [codaRemoteDesktop/readme.md](./codaRemoteDesktop/readme.md) |
| `codaRuntime/` | `coda-runtime` | `contracts`、`core`、`docs`、`host`、`kernel`、`plugin-host`、`work`（可选）、`harness`（可选）、`science`（可选）、`news`（可选） | 桌面与 Android 全部客户端原生业务实现：按 `bot`/`work`/`harness`/`science`/`news`/`docsSession`/`remoteDesktop` feature 组装对话回合、审查授权、上下文与记忆、原生工具与执行器、v2 插件编译安装、内外部 MCP、媒体任务、通用文档会话、手机回环网关、宿主机远控控制面及全部原生路由（默认链接全部桌面产品，前端登记路由见 [API 清单](../packages/contracts/frontendApi.json)，按 feature 的分布见其 readme） | [codaRuntime/readme.md](./codaRuntime/readme.md) |

## 开发硬性要求摘要

- **命名**：目录用小驼峰，Cargo 包名用短横线，`.rs` 源文件优先单个小写单词、多词用小驼峰。
- **安全红线**：凭据明文绝不出 Rust，不提供 `getToken`，钥匙串故障直接报错不降级；反序列化成功不代替语义与权限核验。
- **跨语言同步**：修改 [`docs/developerWhitepaper.md` 第 2.6 节](../docs/developerWhitepaper.md#26-构建期跨语言内嵌同步清单必查项) 列出的任一 TS 输入源或 `codaHost` 镜像白名单时，必须同步重编对应 crate 并实时更新文档。

## 常用检查命令

```sh
# 下列全仓命令适用于 Linux。其他平台加 --exclude coda-harness-agent，远端助手依赖 Linux inotify。
cargo check --workspace --locked
cargo clippy --workspace --locked
```

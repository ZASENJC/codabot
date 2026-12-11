# `coda-docs`（`crates/codaDocs`）

Coda 通用原生文档引擎的基础能力层独立 crate，隶属于客户端根 Cargo workspace（详见 [`docs/codaDocsDesign.md`](../../docs/codaDocsDesign.md)、[`docs/codaDocsCoreDesign.md`](../../docs/codaDocsCoreDesign.md) 与 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)）。本 crate 只依赖 `coda-core`，不依赖任何产品 crate，按 Cargo feature 供 `coda-work`、`coda-science`、`coda-runtime` 与 `apps/desktop/shell` 复用。

## Cargo Features

| Feature | 默认 | 依赖与职责 |
| --- | --- | --- |
| `read` | 是 | 格式识别（`format`）、错误映射（`error`）、抽取上限与进程内有界缓存（`extract`）；跨平台可编译（非桌面平台抽取返回明确不支持提示） |
| `desktopWorker` | 否 | 启用 `read`、`coda-core/supervisor` 以及桌面目标下的 `anydoc`、`lopdf`、`pdf-inspector`，承载隔离抽取子进程（`--coda-doc-extract-worker`）、`BoundedWorkerAlloc` 与 Science PDF 探测 / 逐页文本层 / DOI 抽取 |

## 模块结构与公开入口

| 模块 | 核心职责 |
| --- | --- |
| `error` | `DocError` 错误结构（错误码、中文文案与白皮书 §2.5 HTTP 状态映射） |
| `format` | 24 种二进制 / 格式文档扩展名与 MIME 映射（含 `.dotx` / `.xltx` / `.potx`，对齐 `packages/contracts/src/documentFormats.ts`）、零解压宿主侧魔数探测（`detectBinaryDocument` / `detectBinaryDocumentByMagic`）与纯文本严格解码（`decodeStrictText`） |
| `extract` | 桌面受监督抽取子进程客户端与服务端（`tryRunDocExtractWorker`、`BoundedWorkerAlloc`、`extractDocumentText`、`extractDocumentTextBlocking`、`extractReferenceFiles`）、进程内 LRU 短缓存（按 `(规范路径, 大小, mtime)` 键，上限 `32 MiB`，不落盘）以及 `pdfProbe`（`inspectPdf*`、`extractPdfTextLayer*`、`probePdfDoiText*`） |

## 安全边界与硬上限

- **隔离执行**：桌面所有不可信二进制文档抽取与 PDF 探测在 `--coda-doc-extract-worker` 受限子进程内运行——清空宿主环境变量、无凭据、由 `coda_core::supervisor::processGroup` 独占进程组 / Job Object 托管、单次 30 秒挂钟超时、并发信号量上限 2、`BoundedWorkerAlloc` 512 MiB 硬上限（超限退出码 74）。
- **解析上限**：单文件输入 ≤ 100 MB；单文件抽取输出 ≤ 4 MiB、单次批量参考累计 ≤ 8 MiB；ZIP 条目 ≤ 10,000、单条目解压 ≤ 64 MiB、总解压 ≤ 256 MiB，拒绝加密位与路径穿越；加密文档与无文本层的扫描 PDF 返回明确中文提示。
- **许可与零 C 构建红线**：遵循 `CD-D2` / `CD-D3`，仅引入许可白名单内纯 Rust 依赖，除经 `coda-core` 既有传递链外不得新增 C/C++ 构建路径；测试、样本与基准位于仓库外，不在本 crate 内建测试模块或样本夹。

## 常用检查命令

```sh
cargo check --locked -p coda-docs --all-features
cargo check --locked -p coda-docs --no-default-features --features read
cargo clippy --locked -p coda-docs --all-features -- -D warnings
cargo clippy --locked -p coda-docs --no-default-features --features read -- -D warnings
cargo tree --locked -p coda-docs --all-features -e normal,build
```

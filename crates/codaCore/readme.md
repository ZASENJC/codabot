# coda-core

`update::verifyKernelCompatibility` 沿用更新签名信封，限定[内核兼容清单](../../docs/kernelCompatibility.md)的签名用途。

[账号模块](./src/desktopAccount.rs)通过模型网关提供音乐来源上传与续查，按请求编号核对视频任务及模型归属。网关回执在排队、运行、成功或状态未知时缺少任务编号会返回 `VIDEO_REQ_INVALID`。B 站公开音源处理归属 [Runtime 媒体插件](../codaRuntime/src/builtinTools/mediaGeneration/bilibili.rs)。

[Chat Completions 流式解析](./src/model/frames.rs)兼容同一增量中的 `reasoning_content` 与 `reasoning`。跳过空串，两者均有内容时须一致，合并后仍由同一条推理通道检查凭据回显。

[接力响应过滤](./src/lanTls/client.rs)检查响应头和跨数据块的凭据回显。请求头凭据不含换行时，完整的 NDJSON 授权卡立即发出，未结束的行仍保留固定长度的检查窗口。

[关联来源](./src/desktopAccount/sources.rs)在主账号获准时读取已关联站点账号的文本与媒体目录，按关联编号和版本缓存独立短期凭据。媒体调用用 `GatewayPayer` 写明由谁付费，同一任务的提交、续查和下载共用。来源列表与目录短时复用，慢站点不拖住官方目录。已选条目只访问指定账号，规则见[原生端接入](../../docs/unifiedAccountPlan.md#原生端接入)。支持关联的回调等待 10 分钟，兼容首次授权的邮箱验证。令牌只留在 Rust，主身份仍负责接力与账号状态。详见[统一登录](../../docs/unifiedAccountPlan.md)。

[账号轮询](./src/desktopAccount.rs)只投影[登录处理进度](../../docs/botContinuity.md#登录处理)，等待本机凭据时不再次交换授权码。

`credentials/harnessDevice.rs` 使用系统凭据库保存设备签名私钥与电脑端批准清单。应用层仅获得签名后的请求。协议见[原生 iOS 与可信接力](../../docs/iosNativeDesign.md#7-harness-设备授权与控制权)。

桌面与移动端共用的底层 Rust 核心权威库，共 19 个公开模块（`path`、`linuxEnv`、`modelId`、`systemOcr`、`update`、`redact`、`diagnostics` 不受 feature 门控，其余按 Cargo feature 启用）：`path`（跨平台路径规范化、Windows UNC / WSL 9P 前缀剥离与软链接安全回退解析）、`modelId`（拆解模型条目编号、用 `resolveModelEntry` 把旧编号对回现在的条目，查不到名称时按编号写）、`linuxEnv`（Linux 环境原语，非 Linux 为空操作或原样透传：隔离子进程环境白名单 `applyIsolatedWorkerEnv`、用户工具路径补全 `userSearchDirs` / `augmentedPath`、网络与 FUSE 挂载卷检测 `isNetworkOrFuseFs`、XDG 目录解析 `resolveXdgDataHome` / `xdgUserDir` 及 Flatpak `stripFlatpakLibraryPath`）、`storage`（数据目录 `DataRoots::resolve`、`ScopedFiles`、`WriteQueue`）、`lease`（跨进程工程占用 `Leases`）、`credentials`（OS 钥匙串分片 `Vault`，支持单条非分片密钥原地覆写，删除非分片项时不扫描分片槽位）、`origin`（来源与回环边界校验）、`desktopAccount`（桌面账号 OIDC 凭据与 `RelayAgent` 出站接力；刷新轮换原地更新 `refreshTokenHandle` 且不再重复写入 `revocationTokenHandle`，短生命期 `access_token` 仅缓存在 Rust 进程内存中并随登出/失效清除，同时兼容读取旧版钥匙串缓存；含 `notifyResumeOrNetworkChange` 睡眠唤醒／网络变化即时触发 `loopWake`、3 秒快速探活与零退避重连，Windows 挂接原生电源与网卡变更通知，macOS／Linux 辅以挂钟跳变与网卡快照对比，不绕过 401/403 认证阻断；只有 Coda 账号一个登录入口，接力地址按 SSO 公开 `GET /api/meta` 的 `relay.mode` 取 `workerOrigin` 或工作台同源地址；刷新令牌遇 `400 invalid_target` 视为永久错误，清会话转重新登录；另导出 `dedupAndSortGatewayModels`（按 `isPrimary` 去重排序；网关 `/v1/models` 投影在 `spec.label` 缺省时优先取 `upstreamModelId` 作显示名，并将 `coda.groupLabel` 映射为分组显示分类 `category` 与展示 `groups`，保留 `group` 为分组键）、`resolveOnlineModelEntryId`（按 `modelId` 的规则在网关列表里对回旧编号）与 `mapGatewayErrorMessage`（网关错误码统一映射为中文提示，含合作站点 `site_insufficient_quota`）供宿主各调用方共用）、`offlineProviders` / `modelProxy`（离线自定义供应商钥匙串与回环模型代理）、`lanTls`（局域网自签 HTTPS 与钉扎 TLS）、`model`（模型路由与上下文）、`oidc`（移动端 OIDC PKCE）、`gateway`（常驻回环入口 `Gateway`）、`supervisor`（`GatewayHost` 与跨平台进程组 `processGroup`）、`systemOcr`（系统 OCR 原语）、`update`（含 `download`、`updateLayout` 子模块，Ed25519 更新验签与布局校验）、`redact`（共用令牌脱敏）与 `diagnostics`（见下文）。另有 `harnessSsh` feature（由 `coda-runtime` 的 `harness` feature 打开），在 `credentials` 上提供 Harness 远程主机 SSH 凭据的分片钥匙串存储（`Vault::harnessSsh`）；以及 `remoteDesktop` feature（由 `coda-runtime` 的 `remoteDesktop` feature 打开，仅在非移动目标 `not(target_os = "ios")` 编译），在 `credentials` 上提供宿主机持久 DTLS 证书私钥的分片钥匙串作用域（`Vault::remoteDesktopDtls` 与 `bindRemoteDesktopDtlsKey` / `loadRemoteDesktopDtlsKey` / `removeRemoteDesktopDtlsKey`）和 365 天自签 ECDSA P-256 证书生成原语（`generateRemoteDesktopDtlsCert` / `GeneratedDtlsCert`，含 `certDer`、`Zeroizing` 私钥 `keyDer`、`fingerprint` 与 `notAfterMs`）。

[更新下载器](./src/download.rs)支持清单内嵌签名和差分成本选路，[换装助手](./src/bin/codaUpdate.rs)负责确认后的旧缓存整理。详见[开发指南](../../docs/development.md#更新源与签名)。

`update` 沿用桌面与模块共用的单一 Ed25519 信任根验签协议，通过 `AppTarget` 按产品（`bot`、`work`、`harness`、`science`）绑定 `identifier`、顶层程序目录（`topDir`、`inspectArchiveForApp`、`inspectArchiveAnyApp`）与更新前缀（`bot` 使用 `app.codabot.<系统>` 与 `{channel}-{platform}-{arch}-tauri-`，独立 App 使用 `app.codabot.<系统>.<product>` 与 `{channel}-{product}-{platform}-{arch}-tauri-`；提供 `verifyReleaseForApp` 与 `Feed::checkForApp`），并以 `ModuleSpec` / `verifyModule` 提供通用前端模块签名包验签（`kind` 仅限 `"workbench" | "harness" | "science"`，具体模块的 `expectedHostVersion` 由各业务 crate 的 `ModuleSpec` 单一声明）。`systemOcr` 提供跨产品共用的系统级 OCR 语言规范化、辅助程序路径解析与受监管探测原语（`SystemOcrStatus`、`normalizeOcrLanguage`、`resolveSystemOcrBinary`、`probeSystemOcr`）。可选 feature `gateway` 提供本机 HTTP 入口；不启用时更新器不需要 axum 或 Tokio。

`diagnostics` 是客户端诊断日志（设计 `docs/diagnosticLogDesign.md`）：外壳在单实例确立后以 `diagnostics::init(Options { dir, home, totalBytes, development, trackExit, version })` 打开数据目录 `logs/`，此后各 crate 的 `tracing` 宏与 `log` 门面都写到这里（`YYYYMMDD[.N].log`，单文件 10 MB、7 天、桌面总量 50 MB / iOS 20 MB；只有 `coda_` 开头的模块记 `info`，第三方只记 `warn` 以上；写盘线程有界队列，满了丢弃并计数）。写盘前经 `redactLine()` 脱敏（共用 `redact::redactTokens`：Bearer、`sk-`、JWT，外加 URL 账号与查询串、敏感键名的值）。worker 子进程用 `initStderr()` 只写 stderr，父进程以 `forwardStderr(name, reader)` 并入；`codaUpdate` 经环境变量 `CODA_UPDATE_LOG` 以 `appendUpdateLog()` 写 `update.log`。另有 `running.json` 运行中标记（`markCleanExit()` / `takePreviousExit()`）、`verbose.json` 24 小时详细日志、`export()` / `clear()` / `recentProblems()` 供 `/api/diagnostics/*` 使用。新代码不要用 `println!` / `eprintln!` / `dbg!`（根目录 `clippy.toml`），确需写终端处显式 `#[allow(clippy::disallowed_macros)]` 并注明原因。

本 crate 另带两个二进制：`codaUpdate`（已安装外壳的私有更新助手，由 `apps/desktop/shell/scripts/packageTauri.ts` 构建并随包发布；Linux 换包在文件系统不支持 `renameat2(RENAME_EXCHANGE)` 时回退同卷三步替换并支持失败回滚）与 `pack`（发布工具，由 `apps/desktop/shell/scripts/release.ts` 调用，并行执行完整包 zstd 压缩与上一版基线拉取验签以生成完整包与增量补丁，不上传数据）。

[设备证明](./src/credentials/harnessDevice.rs)提供主工作机与 Harness 的签名能力，批准记录分别保存。见[对话同步](../../docs/botContinuity.md)。

## 桌面外壳接线

桌面只运行单个 Rust 宿主，不启动 Bun sidecar。

1. 外壳 `apps/desktop/shell/src/native.rs` 经 `supervisor::runtime::GatewayHost::ensureStartedWithPreferredPort(handle, preferredPort, |g| g.withNativeRoutes(..).withStaticPage(..))`（`ensureStartedWith` 委托 `preferredPort = 0`）调用 `Gateway::bindDetachedPreferred(preferredPort)`（`preferredPort != 0` 时先尝试绑定首选回环端口，冲突或不可绑定时无缝回退随机端口 `0`；`bindDetached()` 委托 `preferredPort = 0`）常驻一个入口，作为 WebView 唯一公开入口，页面始终指向这个 `http://127.0.0.1:<公开端口>`。原生路由（`coda_runtime` 的 `ControlRoutes`）与静态页（包内 `web/`）只在开始服务前注入一次；入口已在服务时再调用会报错，不沿用旧路由。
2. 每个请求按宿主注入的 `ExecutionDevice`（`withNativeRoutes` 的设备选择函数，由连接管理器提供）决定在本机执行还是转给所连电脑；公开请求头不能改变执行设备或声明接力身份。
3. 安装版没有上游：原生路由与静态页之外的请求回 503。开发构建（`debug_assertions`）设置 `CODA_DEV_VITE_PORT` 时以 `GatewayHost::attachUpstream(vitePort)` 把原生路由以外的请求转给 Vite。宿主退出或更新交接由外壳 `apps/desktop/shell/src/child.rs` 依次排空并 `Leases::releaseAll()`。

入口只有一个固定的数字回环目标，不使用系统代理、不跟随重定向、不合成身份凭据。它核对 socket、Host 及非空 Origin；外来 Referer 保留为不可能同源的 `about:invalid`，不会因头被删除而放行。普通路由不接受 CONNECT 或 Upgrade；仅专用路径 `GET /_coda/streamMux`（`gateway/streamMux.rs`）在严格核对同源 `Host` / `Origin` 后接受回环 WebSocket 升级，用于在单一连接上多路复用桌面端只读 `GET` 常驻事件流（`.../events`、`.../stream` 与 `/api/desktop/musicPulse`，每条虚拟流仍按网关守卫清洗请求头并经 `NativeRoutes` 分派，上限 16 连接 × 64 虚拟流），避免后台保活页面的常驻流耗尽 WebView HTTP/1.1 同源 6 并发槽位。桌面的对外接力 WebSocket 仍由 Rust `RelayAgent` 持有，收到的请求交本机原生路由处理。

Bun sidecar 时期的代理与控制通道接口（`Gateway::bind` / `bindWithAuth`、`x-coda-internal-auth` 等）已全部删除，不得恢复：`Gateway` 只能经 `bindDetached()` / `bindDetachedPreferred(...)` 创建，`supervisor` 只保留 `GatewayHost` 与 `processGroup`。

桌面开发统一走仓库根的 `bun run dev`。

## B2：数据目录、限定文件与工作区租约

[Linux 安装根解析](./src/storage/mod.rs)优先使用当前产品数据目录。可识别的同用户旧版便携数据继续原位使用，选址边界见[桌面安装约定](../../apps/desktop/shell/readme.md#安装约定)。

启用 `storage` feature。以下是同步 Rust API，异步宿主应在 blocking worker 调用。**产品接线**：Tauri 桌面外壳以 `DataRoots::resolve` 统一解析数据目录，`Leases` 在进程内作为工作区占用的单一权威，文件写入队列由 Rust `storage::WriteQueue` 单一持有（`ScopedFiles` 与 v2 插件 `fs.*` 写入共用），同一工程不会出现两套写入队列。

- `path`：提供 `normalizeDirectoryInput`（去空白/引号/文件 URI 并统一路径分隔符，以 UTF-8 安全切片比对 ASCII 协议前缀）、`isWindowsPosixPath`、`parseWslUncPath`（解析 `\\wsl.localhost\<Distro>\...` / `\\wsl$\<Distro>\...`）、`isSymlinkMeta`（含 Windows 重解析点）、`canonicalizePath`（`std::fs::canonicalize` 在 UNC / WSL 9P 上报告不支持 `GetFinalPathNameByHandleW` 时改用 `resolveUncFallback` 逐段校验目录并解析最多 32 跳符号链接，拒绝符号链接或非目录共享根、无法读取的重解析点、带根跨系统链接与越过共享根的 `..`，最后经 `simplifyPath` 安全剥离 verbatim 前缀），以及 `stripLogicalPrefix` / `isSameOrWithinPath`（授权比对与写锁键分离：默认精确比对目录段，仅当操作系统真实目录身份确认大小写别名指向同一非符号链接目录时放行大小写差异，严格隔离区分大小写的 WSL、APFS 与 NTFS 目录）。
- `storage::DataRoots::resolve(TrustedLayout { install, home, dataOverride, botOverride, xdgDataHome, tauriDev })?` 返回 `data` 与 `bots`。传入外壳的绝对安装根、用户 home，以及可信环境的 `CODA_DATA_DIR`、`CODA_BOT_HOME`、`XDG_DATA_HOME`；不从 cwd 或页面推导，不建目录。`data` 正式版用安装根下的 `data`（macOS 与 Linux 可写安装目录同目录共存的独立 App 按产品使用 `data-work`、`data-harness`、`data-science`，与 Coda Bot 的 `data` 隔离）；只读安装或 Linux 系统包目录（`/opt`、`/usr`、`/app`）在 Linux 严格按 XDG 规范忽略相对 `XDG_DATA_HOME` 并回退 `~/.local/share`，落入 `<base>/coda-<product>/data`，在 macOS 回退 `~/Library/Application Support/coda-<product>/data`。`bots` 在 Windows 为 `data/coda`，其他正式桌面为 `~/.coda`。Tauri 开发版为 `install/.tauriDev/{data,bots}`，单项覆盖优先。
- `lease::Leases::open(&workspace, trustedClient)?` / `openWithLabel(&workspace, trustedClient, label)?` 绑定已授权的**整个工程**与可信客户端标识（及可选显示标签，上限 128 字节且不含控制字符）。当 `workspace` 下已存在普通文件 `.coda.json`（不跟随符号链接）时，通过 `.coda/lease.lock` 排他锁（支持文件锁时使用 `flock` / `LockFileEx`；Windows WSL 9P 报告不支持 `LockFileEx` 时改持进程内 `WriteQueue` 加按 `(distro, linuxPath)` 派生的本机命名内核互斥体 `Global\CodaWslLock_*`——覆盖 `\\wsl$\` 与 `\\wsl.localhost\` 及发行版名称大小写别名，Linux 内经不同 bind mount 指向同一目录的情形尚未单独合并；不支持文件锁的非 WSL 远程共享或取不到锁时直接拒绝授予）与 `.coda/lease.json` 原子同步跨进程/跨 App 租约（以 `(instance, client)` 区分持有者，对端标签为空时回退显示记录的 `appName`，在系统无法取得唯一 `(dev, ino)` 的网络/9P 共享下以规范化 `WorkspaceId::Logical(PathKey)` 区分工程，并支持按本机 PID 存活加速接手崩溃残留；Linux 下按 `pidNs` 隔离跨 PID 命名空间并结合 `/proc` 排除僵尸进程）；不含 `.coda.json` 的普通目录只走进程内内存表，**绝不写入 `.coda/`**。该工程内的根都从它的 `scope(relativeDirectory)?` 获取，`""` 表示工程本身；不要把 `assets/` 等子目录当独立工程。非工程的 Bot / 插件私有存储由宿主选择受信根。D 必须先比对 C1 声明与授权、操作种类及具名根。不把构建权交给不受信程序。
- `leases.claim()?`、`takeOver()?`、`renew()?` 与原子返回持有者标签的 `claimDetailed(confirmed)?`、`renewDetailed()?` 维护 90 秒租约；两个 `*Detailed` 遇存储错误返回 `Err`，不当作失去占用（续约路由据此回 503，页面下一拍重试）。领取时目录还没有 `.coda.json`、之后才初始化成工程时，占用起初只在进程内表；续约发现 `lease.json` 没有主人、本客户端未被吊销且进程内表仍记本客户端持有，就在 `.coda/lease.lock` 下把占用写到磁盘并照常续约（整个 `.coda/` 缺失时仍判失去）。`release()` 与 `releaseAll()` 只释放本进程/本客户端持有的租约（不擦除同机其他 App 的活跃租约）。当前持有者调用 `release()` 后，进程内租约表立即放开目录句柄，仍保留已有撤销记录。`Leases::assertWrite(&workspace, clientId)` 提供公开只读写入核对（无 `clientId` 且无对端活跃租约时放行；对端持有活跃租约或本端已被撤销时回 409 `leaseLost`）。只有可信宿主经主人明确同意才可 `takeOver()?` / `claimDetailed(true)`（并把原 `(instance, client)` 写入 `revoked` 保留 2 小时），**不映射到 C1**。接管不等待文件操作；在锁内校验过的在途写入可以完成，但新主人保存后，排队的旧快照不会覆盖它。被接管者在重新 claim 前都不可写。
- `storage::acquireUncSqliteLock(&dbPath)?`（仅 Windows）给 Windows 网络共享上**按次打开**的 SQLite 连接选 VFS 并持锁到连接关闭：共享支持 `LockFileEx` 时用 `win32-longpath` 保留 SQLite 原生锁；本机 WSL 9P 不支持时改用 `win32-longpath-none`，同时持进程内 `WriteQueue` 写锁与按 `(distro, linuxPath)` 派生的命名内核互斥体；不支持文件锁的非 WSL 共享直接拒绝。**长期打开**的连接（如论文工作区记忆库）改用 `UncSqliteShare::probe(&dbPath)?`：探测结果相同，但不在连接存续期持锁，调用方以 `DELETE` 日志打开连接、自己串行进程内访问，并在每次使用连接时持有 `share.enter()?`（WSL 上进入同一把命名互斥体，最多等 30 秒后 `EBUSY`；返回的 `UncSqliteAccess` 须在同一线程释放），从而不把同机另一个 Coda 应用整段锁在外面。
- `files.read(relative, maxBytes)? -> Vec<u8>`；`files.write(relative, bytes, mode, expected)? -> ()`；`files.readStreaming(relative, reader)? -> T`、`files.sha256(relative)? -> [u8; 32]` 与 `files.writeStreamingAtomic(relative, mode, expected, writer)? -> [u8; 32]`（流式原子写入：在 `WriteQueue(LockKind::Write)` 临界区内先校验 `expected` 旧哈希，再写同目录临时文件并单遍计算新 SHA-256、`sync_all` 刷盘并原子替换，支持 `Atomic` / `Exclusive` 而不整文件驻留内存，供 `coda-docs` 安全写回与原件备份使用）。`expected: Option<&[u8;32]>` 是旧字节的 SHA-256；不比对则传 `None`。
- `files.read(relative, maxBytes)?` 读取有界快照。`files.checkRevision(relative, maxBytes, &sha256)?` 在同样的权限和读锁下分块核对摘要。`files.write(relative, bytes, mode, expected)?` 用 `WriteMode::Exclusive` 新建文件，用 `Atomic` 替换完整快照，读改写传入旧字节的 SHA-256 作为 `expected`。会话主件与日志的锁范围见[白皮书第 2.4 节](../../docs/developerWhitepaper.md#24-存储根工程租约与-writequeue-锁规范)。

只接受相对文件，拒绝 `..`、特殊设备名、反斜杠、符号链接与 Windows 重解析点；不以未受限的路径名重新打开文件，不建父目录。`ScopedFiles` 在 Windows 上（含 WSL 9P 与 UNC）一律通过已验证目录句柄的 NT 内核相对调用（`NtCreateFile`、`NtSetInformationFile`、`NtQueryDirectoryFile`）执行枚举、建目录、删除与重命名，不回退到字符串路径，读取/追加仍拒绝多硬链接文件（`nlink > 1`）。Unix 新文件权限上限 `0600`；Windows 继承目录 ACL。队列按规范化路径及祖先关系判定冲突，默认最多等待 30 秒（`EBUSY`）。同目录不同文件可以并行，共享读也可以并行。

`Atomic` 与 `Exclusive` 在同目录写完临时文件再重命名发布；排他模式不覆盖既有文件，也没有发布后再解开硬链接的窗口。不保证断电持久化，也不协调绕过原语的外部进程。强制终止可能留下未发布的 `.codaTxn…`。`Append` 不重写旧文件：正常返回时整条已写入；写入出错时尝试截回原长度并保留原错误，崩溃或截断失败仍可能留下部分尾行。它不是多文件事务。

## B3：插件账号 Vault

启用 `credentials` feature。在可信 Rust 中以 `credentials::Vault::plugin(profile, principal, instance, account)?` 重建相同命名空间。四个 `&str` 分别是宿主数据配置档、经核验的主人身份（含 issuer / 租户）、已核准的插件实例与它的账号。不能仅凭线上输入的账号字符串选择别人的范围。D 先核对 C1 清单 ∩ 授权：`secretStore`、精确 origin 与 `pluginAccount` 凭据许可；不得用本 API 发送 SSO 凭据。

- `vault.bind(grantedOrigin, secret)?.toWire()` 建立系统钥匙串条目，只把 43 字符的随机 handle 交给插件。`CredentialHandle::fromWire(wire)?` 解析 handle；`vault.authorize(&handle, grantedOrigin)?` 用于核对，不返回明文；`vault.remove(&handle)?` 撤销。这三个钥匙串操作会阻塞，异步宿主用 blocking worker。不同 profile、主人、实例、账号，或同域名不同端口，都不通用。非空秘密上限 2500 UTF-8 字节；平台拒绝时不写明文文件，也不改用内存凭据。`bind` / `authorize` 也支持非 Bearer 秘密；`fetch` 只接受不含空白的可见 ASCII，其他格式回 400 `INVALID_INPUT`。
- `vault.fetch(&handle, grantedOrigin, approvedUrl, ReadMethod::Get /* 或 Head */).await?` 只在 Rust 内加 Bearer。`approvedUrl` 必须经受信宿主核准，本 API **不是授权决策者**，不能批准回显、任意转发或由不受信者控制的端点。目标服务必然会收到凭据，因此须信任它对该用途的处理。禁止重定向、代理、私网及仅 Fake-IP 的解析结果；公网与 Fake-IP 混合时只固定真公网，若混入其他保留地址则整体拒绝。没有自定义头、body、明文读取或任意传输回调。
- `FetchResult { status: u16, body: Vec<u8> }` 不含上游头；非 2xx 和 HEAD 不返回内容，2xx 限 2 MiB，正文若含原始秘密则拒绝。不能据此推断不受信的上游无法自行另传或重新编码它收到的数据。授权时不缓存令牌，每次实际发送前重新读取；移除不会收回已发出的请求。对外只交 `VaultError::{status(),code()}`，不记录 C1 入参、凭据、Authorization 或原始上游错误。

macOS 用 Keychain、Windows 用 Credential Manager、Linux 用 Secret Service（写入采用 UTF-8 安全的 Base64 封装以兼容旧版 KWallet，向后兼容读取既有原始字节，不可用时输出脱敏告警）；不支持的平台或不可用的存储报告错误。桌面产品已由 `coda-runtime`（`PluginServices`）接入本 Vault 管理插件外部账号凭据。

## B4：受信模型流

`model` feature 提供 OpenAI 兼容的 `POST …/v1/chat/completions` 受信流式原语，桌面由 `coda-runtime::model::ModelAuthority` 与 `coda-kernel` 接入。C3 的 `KernelModel`、`KernelContent`、`ToolDescriptor`、`RunOptionsThinkingLevel` 均取自 `coda-contracts`。

- **账号：**可信登录适配器从已核验的当次身份建立 `model::ModelRoute::online(OnlineIdentity { profile, issuer, tenant, subject, session }, configuredGatewayOrigin)?`，只绑定该会话 `aud=codaGateway`、含 `coda.gateway` 的 access token。issuer 为精确 HTTPS `…/oidc`；网关为单一配置的公网 HTTPS 根，两者都不是页面、插件、模型或模型清单提供的值。由正式网关核验令牌、实时权益及计费；本 feature 不实现登录、刷新或代验 JWT。
- **离线：**可信本机宿主从主人设置取明确 provider 的 `profile, principal, providerId, base`，调用 `ModelRoute::custom(DeviceAccess::LocalOwner, profile, principal, providerId, base)?`。`DeviceAccess::Remote` 一律拒绝。Base 不含账密、query 或 fragment，保留 OpenAI 兼容的基础路径。公网限 HTTPS 并固定核准 IP；明确的本机供应商另支持 HTTP(S) 的 `127.0.0.1`、`[::1]`、`localhost`（固定回环，不查 DNS）。不支持局域网、系统代理、重定向、重试、明文公网或其他协议。修改 base 要重新绑定 key。
- **保管：**上述两类 route 各有自己的 OS 钥匙串命名空间，与插件 `Vault` 不通用。受信 Rust 适配器在 blocking worker 调用 `route.bindCredential(secret)?`，只保存 opaque handle；`route.removeCredential(&handle)?` 撤销。绑定及发送都不返回秘密，无明文回退。用户设为无 key 的本机供应商可用 `None`；不得把钥匙串错误当作无 key。宿主在当代身份与授权有效时建立 `route.context(handle.as_ref(), &grantedModelIds)?`，只把 `TrustedModelContext` 交给 E，不把 route 构建权映射成 IPC。撤销、换账号或换设备时，撤回 context、取消该代在途请求并移除旧 handle。

```rust
ModelGateway::preflight(&context, &model, &request)?; // 第一次 CAS 前先预检。
let cancel = Cancellation::new(); // 每个 (sessionId, runId) 一个；保留 clone 用于 abort。
let mut response = ModelGateway::send(&context, &model, request, cancel.clone()).await?;
while let Some(chunk) = response.next().await? {
    // E 按 choice/index 合并 text、reasoning、tool 片段与 usage；这里不派发。
}
```

`ModelGateway::preflight(&context, &model, &request) -> Result<(), ModelError>` 与 `send` 共用同一段 route、模型授权、payload 与 16 MiB 校验，完全在本机执行，不开网络连接、不读取凭据或钥匙串。E 必须在第一次 CAS / memory leaf 前调用，让 SVG 等不支持的 C3 输入先回 `Invalid`；通过后仍以同一个 `request` 调用 `send`，后者会重做相同预检，行为不变。

`ModelRequest { messages, tools, maxOutputTokens, thinkingLevel }` 不接受 URL、头或任意 JSON 根。`Message::{System(String),User(Vec<KernelContent>),Assistant{text,calls},Tool{callId,text}}` 可发送系统提示、文字/内嵌 PNG/JPEG/GIF/WebP、工具调用历史与**已核准**的结果。`model.custom_provider_id` 与 context 必须精确相等，`model_id` 必须在核准清单内；无同名回退。`send` 不自动重发。`cancel.cancel()` 同时中断等待响应与无人读取的流；丢弃 response 也会关闭读取，但不代表远端已取消生成或退费。

`response.status` 只含数字；`next()` 返回 `Result<Option<ModelChunk>, ModelError>`。只交文字、思考、工具索引/ID/函数名/参数片段、结束原因与整数用量（`input/output` 是原始 prompt/completion；`cacheRead()/cacheWrite()` 为 cache 子项）。须同时有结束原因与 `[DONE]` 才算正常结束，提前 EOF、含 `error` 的数据帧或无效格式都不是成功。工具片段只是不可信数据：E 聚合、校验 C3、核对已声明的工具与权限，再由 D/E 做既有审查，**不要按 `finish` 或单个 delta 直接执行**。错误只用 `ModelError::status()/code()`，不含原始上游头、正文或令牌。同一文字/思考/单个工具字段里原样回显的秘密会被拒绝，即使分成多帧；但不能把上游对已收秘密的任何重编码或故意拆入不同字段视为安全。

全应用共用 32 个出站槽位，一次模型生成从头到尾占一个，占满时直接拒绝。序列化请求与整段 SSE 各最多 16 MiB；单行和单事件合并的 `data` 各限 1 MiB，注释与其他字段计入整段总量。响应头及空闲读取各 120 秒（经 `ProxyModelFrames` 读取已由代理过滤的流时单次空闲读取上限为 300 秒，与代理一致），整个流 600 秒。`send` 只走 chat/completions；OpenAI Responses、Anthropic Messages 与文件上传/删除由 `modelProxy`（`onlineRouter` / `customRouter`，以常量时间校验 `x-coda-vault-proxy-token`）经 `ModelGateway::preflightCall` 统一预检后按 `ModelProtocol` 转发，并负责主动取消与上游错误脱敏；Magpie 桥接为 `modelProxy::MagpieBridge`。不做 Gemini、媒体代理、SSO 迁移或收费校验。

## B3 后半：公开原生 OIDC 客户端

启用 `oidc` feature（自动带入 `credentials`，`desktopAccount` 依赖它）提供原生 OIDC 客户端，桌面登录与 SSO 令牌轮换由 `desktopAccount::DesktopAccountAuthority` 在其上承担。完整客户端 Rust 规范见 [`docs/developerWhitepaper.md`](../../docs/developerWhitepaper.md)。

- **建立客户端：**正式环境由受信宿主调用 `oidc::OidcClient::new(OidcConfig { profile, issuer, clientId })?`，只接受精确公网 HTTPS 的 `…/oidc`（禁止 HTTP、回环、私网、重定向与系统代理），端点固定由 `issuer` 推导为 `/authorize`、`/token`、`/jwks`、`/revoke`。仅非 release 构建额外提供 `OidcClient::localDev(config)?`，只允许 `http://127.0.0.1:{>=1024}/oidc` 供本机验证。
- **授权码 + PKCE `S256` 与单次回调：**`client.beginLogin(AuthRequest { audience, scopes, prompt, timeout }).await?` 在本机 `127.0.0.1:0`（端口 `>= 1024`）绑定一次性 HTTP/1.1 回调监听，生成 256-bit 随机 `state` 与 PKCE `S256` 校验码；含 `openid` 时强制生成 `nonce`。`pending.authorizeUrl()` 交由宿主打开浏览器；`pending.complete(cancel).await?` 严格比对 `GET`、单一 `Host`、精确 `/oidc/callback`、无重复 query 键与 `#`、可选 `iss` 与常量时间 `state`，收到首个有效回调（或失败/超时/取消/拒绝达 32 次上限）后立即关闭监听并释放端口。`validateLoopbackRedirectUri(uri)?` 只放行逐字相符的 `http://127.0.0.1:{>=1024}/oidc/callback`。
- **ES256 验签与隔离：**JWKS 只保留 `kty=EC`、`crv=P-256`、`alg=ES256`、`use=sig`、不含 `d` 且 `kid` 唯一的公钥（接受 `application/jwk-set+json` 与 `application/json`，缓存 30 秒，遇到未知 `kid` 以 5 秒冷却最多强刷一次；冷却期间回 `Busy`，不破坏既有会话）。JWT 头锁定 `alg=ES256`、已知 `kid` 与精确 `typ`（ID Token 为 `JWT`，Access Token 为 `at+jwt`），拒绝 `crit`/`jwk`/`jku`/`x5u`/`x5c`（含 `null`）；逐项核对 `iss`、`aud`、`azp`、`sub`、`sid`、`tenant`（`coda`/`siteA`/`siteB`）、`scope`、`jti`、`iat`/`nbf`/`exp`（时钟偏移上限 30 秒）与 `nonce`。本模块所有时间戳（`PendingLogin::expiresAt()`、`AccessGrant.expiresAt`、`StoredAccessRecord.expiresAt`、`VerifiedIdentity.authTime`）一律为 Unix 秒。
- **Vault 保管、刷新轮换与退出：**令牌一律存入 B3 OS Vault（按 `profile`/`issuer`/`tenant`/`clientId`/`subject`/`sessionId` 及 `oidcRefresh` / `oidcAccess`+`audience` 隔离），不落地明文、不进日志，**不提供对外 `getToken`**。iOS 目标通过 `apple-native-keyring-store/protected` 写入本机 Data Protection Keychain，关闭 iCloud 同步（`cloud_synchronize = false`）并锁定 `WhenUnlockedThisDeviceOnly`（仅设备解锁期间可读、不随备份跨设备）；Keychain 不可用或锁屏时返回 `VaultError::Unavailable`（503），无明文回退。`OidcSession` 只暴露非机密的 `VerifiedIdentity`、`AccessGrant`、`requireTenant(tenant)` 与只含 opaque handle 的 `record()`；`client.verifyStored(&session)` 与 `client.restore(record)` 只确认钥匙串条目存在于对应范围内。`client.saveSession(&session)`、`client.loadSession(tenant, subject)`、`client.deleteSession(tenant, subject)` 提供按 `(profile, issuer, tenant, clientId, subject)` 隔离的 `SessionRecord` Keychain 持久化原语。`client.refresh(&mut session, audience, scope).await?` 以独占借用防并发并要求刷新令牌轮换：只要上游返回新的刷新令牌就先落入 Vault 并删除旧 handle，即使后续 JWKS / Vault 暂时失败而返回 `Err`，`session.refresh` 也可能已更新；持久化 `SessionRecord` 的宿主在每次 `refresh` 后，若 `!session.isRevoked()` 必须重存 `session.record()`（或重新调用 `saveSession`），若 `session.isRevoked()` 则清除持久化记录。遇到重用、`invalid_grant` 或 `invalid_target` 立即清本机 Vault 并撤销；`client.logout(&mut session).await?` 清除全部本机 Vault 条目并调用 `/revoke`（删除失败的 handle 保留在已撤销的 `session` 上，供重试 `logout`）。错误对外只提供 `OidcError::{status(), code()}`。

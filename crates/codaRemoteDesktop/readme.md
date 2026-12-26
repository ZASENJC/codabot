# codaRemoteDesktop

Coda Bot 宿主机桌面远程控制的独立媒体面工作进程 crate（Cargo 包名 `coda-remote-desktop`），权威立项设计见 [docs/remoteDesktopDesign.md](../../docs/remoteDesktopDesign.md)。

## 平台入口

- Windows 沿用 DXGI/GDI、Media Foundation 和 SendInput。
- macOS 由各子目录的 `macos.rs` 接入 ScreenCaptureKit、VideoToolbox 与 CGEvent，视频帧直接持有 Core Video 像素缓冲，异步编码按提交顺序取回输出，主循环独立监视编码超时。
- Linux 由各子目录的 `linux.rs` 接入 X11、OpenH264 和 XTEST（动态查询修饰键码并跳过无法映射的字符）。编译 OpenH264 需要 C++ 工具链。Wayland 经 `wayland/` 接入 Portal 和系统 PipeWire，仅使用用户本次授权的受限连接，支持光标模式与协商尺寸回退、有界异步输入派发及 PipeWire 暂停与分辨率重协商重建编码器。
- 授权步骤、能力字段与待实机验收范围见[设计 §8](../../docs/remoteDesktopDesign.md)。以下 Windows 实现细节仅适用于对应后端。

## 职责与模块

- `lib.rs`：导出隐藏命令行参数常量（`workerArg` / `probeArg`）与入口 `tryRunWorker()`。
- `capture/`：平台桌面采集与显示器枚举（Windows 首发 DXGI Desktop Duplication 主路径 + GDI 回退，支持静止 `Unchanged` 检测、`desktopRect()` 物理矩形输出、`ModeChanged` 通知以及光标分离快照上报与合成回退）。
- `cursor.rs`：平台无关光标形状转换（直通 BGRA / 掩码 BGRA / AND+XOR 单色位图，含反色近似描边）、内容寻址 SHA-256 标识、RGBA PNG 编码（超 60 KiB 最近邻缩小兜底）、`ShapeEncoder` 编码缓存，以及镜像查看端 64 项 FIFO 形状缓存的已发记录 `SentShapeIds`（被查看端淘汰的形状再次出现时重发）。
- `encode/`：硬件优先 H.264 编码与能力探测（Windows Media Foundation D3D11 硬件 MFT 主路径 + 同步软件 H.264 MFT 极速多线程与低延迟 VBR 兜底、按分辨率与软/硬编自适应码率、SIMD 友好 BGRA→NV12 与输入/输出缓冲池复用，输出 Annex-B 且保证 IDR 前置 SPS/PPS）。
- `input/`：Windows `SendInput` 键鼠输入注入与防卡键跟踪（DOM `KeyboardEvent.code` 映射 Set 1 硬件扫描码、方向键/导航键/右修饰键/Win 键强制带 `KEYEVENTF_EXTENDEDKEY`、按采集显示器在虚拟桌面内的归一化坐标移动/点击/高精度 `WHEEL_DELTA` 滚轮且点击/滚轮自带绝对坐标、Unicode UTF-16 文本分段注入，并在切回仅查看、失焦或 `Drop` 时自动 `releaseAll()`）。
- `stun.rs`：复用媒体 UDP 套接字的 RFC 5389 STUN Binding 轻量探测状态机，采集 `srflx` 公网反射候选用于跨网打洞。
- `resolution.rs` 按视口和网络预算决定编码尺寸。`virtualDisplay.rs` 管理 Mac 本机主人允许的会话临时扩展屏。Windows 的 `encode/windowsGpu.rs` 负责 D3D11 视频处理和样本池，`windowsCodecs.rs` 校验参数集与独立帧。平台覆盖和后备路径见[媒体升级设计](../../docs/remoteDesktopMediaDesign.md)。
- `quality.rs`：汇总三端 RTCP 和可选查看端反馈，按媒体路径、丢包、延迟与编解码耗时调节码率目标和帧率上限。调节策略及旧端兼容见[设计 §5.6](../../docs/remoteDesktopDesign.md)。
- `protocol.rs`：宿主机控制面与工作进程间的 stdin/stdout NDJSON 契约（`HostToWorker` / `WorkerToHost` / `ProbeResult`）、`control` DataChannel 契约（含 `PinChallenge` / `PinProof` / `PinResult` / `SetMode` / `ModeChanged`）、`input` / `pointer` 输入契约（`InputInbound` / `PointerInbound`）以及 `cursor` DataChannel 契约（`CursorOutbound`）。
- `webrtc.rs`：基于 `str0m` sans-IO 的 WebRTC 封装，负责宿主机持久 DTLS 证书注入、双向 SHA-256 指纹恒定时间校验（`RD-D15`）、局域网 / 回环 / STUN 反射候选与按远端候选类型及凭据来源判定的 `mediaPath()`（含 `selfHostedRelay` / `officialRelay`）、H.264 / HEVC / AV1 RTP 推流、`abs-capture-time` 扩展头、ICE restart、`control` / `cursor` / `input` / `pointer` 四条 DataChannel 收发。
- `worker.rs`：首个关键帧发出后才报告就绪，重建采集时停用旧帧、暂停输入并释放按键。负责`--coda-remote-desktop-probe` 短生命周期能力探测与 `--coda-remote-desktop-worker` 会话主循环，包含防休眠/防息屏守卫（Windows `SetThreadExecutionState`、macOS `IOPMAssertion`、Linux `org.freedesktop.portal.Inhibit` 空闲抑制并失败降级）、PIN 认证门禁（`pinVerified` 通过且指纹核对通过前严禁启动采集/推流/接收输入，60 秒 PIN 认证超时）、零整帧拷贝且背压可控（避免积压丢 P 帧触发关键帧风暴）的专用采集编码线程（意外 panic 经 `catch_unwind` 捕获后以 `capture_internal_error` 结束会话，macOS 与 Linux 关停带 join 超时保护）、8 ms 节流合并的 `pumpCursor` 泵、有限补帧后回到静止 0 fps 与优雅退出清理。

## 进程入口与管道边界

- **无会话不运行**：本 crate 不常驻后台，由宿主机控制面（`crates/codaRuntime/src/remoteDesktop/workerClient.rs`）通过当前可执行文件附带隐藏参数按需拉起，并交由进程组 / Windows Job Object 托管。
  - `--coda-remote-desktop-probe`：枚举显示器与可用编码格式并探测硬件 H.264 能力，向 `stdout` 输出单行 `ProbeResult` JSON 后立即退出。
  - `--coda-remote-desktop-worker`：经 `stdin` 接收 `HostToWorker` NDJSON 指令，经 `stdout` 上报 `WorkerToHost` NDJSON 事件；采集/编码或显卡驱动异常仅导致当前工作进程退出并断开会话，不影响宿主机。
- **凭据与安全门禁**：
  - 宿主机持久 DTLS 私钥仅随首条 `Init` 指令经匿名 `stdin` 管道一次性传入，解析注入 `str0m` 后立即以 `Zeroizing` 清零释放，绝不写入命令行、环境变量、日志或错误信息；无人值守 PIN 校验器永不离开宿主 `coda-runtime`，工作进程只透传挑战与证明。
  - DTLS 握手完成、远端证书指纹恒定时间核对通过且 PIN 验证通过前，绝不打开桌面采集与编码器，也绝不推流或接收输入。

## 当前范围与构建档门控（RD-D16）

- **当前阶段范围（RD1b + RD1c-1 + RD1c + RD2a 代码已实现，待 Windows 实机与跨网验收）**：Windows 宿主机支持 `viewOnly` / `control` 双模式切换、硬件扫描码与虚拟桌面归一化鼠标注入、防卡键、光标分离、无人值守 PIN 挑战应答，以及媒体面 STUN 反射候选收集与按候选类型判定 `selfHostedRelay`；暂不含音频、剪贴板、文件传输、宿主机侧 TURN 客户端（RD2b）与官方有限中转节点凭据接入（RD2c），分期见设计 §10。
- **构建档裁剪**：仅桌面 Coda Bot 构建档（`product-bot`，排除 Android / iOS）通过 `target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies` 链接本 crate；独立 App（`product-work` / `product-harness` / `product-science`）与移动端不引入本 crate。

## 常用检查命令

```bash
cargo check -p coda-remote-desktop
cargo clippy -p coda-remote-desktop -- -D warnings
```

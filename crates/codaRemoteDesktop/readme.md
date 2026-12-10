# codaRemoteDesktop

Coda Bot 宿主机桌面远程控制的独立媒体面工作进程 crate（Cargo 包名 `coda-remote-desktop`），权威立项设计见 [docs/remoteDesktopDesign.md](../../docs/remoteDesktopDesign.md)。

## 职责与模块

- `lib.rs`：导出隐藏命令行参数常量（`workerArg` / `probeArg`）与入口 `tryRunWorker()`。
- `capture/`：平台桌面采集与显示器枚举（Windows 首发 DXGI Desktop Duplication 主路径 + GDI 回退，支持静止 `Unchanged` 检测、`ModeChanged` 通知以及光标分离快照上报与合成回退）。
- `cursor.rs`：平台无关光标形状转换（直通 BGRA / 掩码 BGRA / AND+XOR 单色位图，含反色近似描边）、内容寻址 SHA-256 标识、RGBA PNG 编码（超 60 KiB 最近邻缩小兜底）、`ShapeEncoder` 编码缓存，以及镜像查看端 64 项 FIFO 形状缓存的已发记录 `SentShapeIds`（被查看端淘汰的形状再次出现时重发）。
- `encode/`：硬件优先 H.264 编码与能力探测（Windows Media Foundation D3D11 硬件 MFT 主路径 + 同步软件 H.264 MFT 兜底，输出 Annex-B 且保证 IDR 前置 SPS/PPS）。
- `protocol.rs`：宿主机控制面与工作进程间的 stdin/stdout NDJSON 契约（`HostToWorker` / `WorkerToHost` / `ProbeResult`）、查看端 `control` DataChannel 的 JSON 契约（`ControlInbound` / `ControlOutbound`），以及 `cursor` DataChannel 的下发消息契约（`CursorOutbound`）。
- `webrtc.rs`：基于 `str0m` sans-IO 的 WebRTC 封装，负责宿主机持久 DTLS 证书注入、双向 SHA-256 指纹恒定时间校验（`RD-D15`）、局域网与回环 UDP 候选、H.264 RTP 推流、`abs-capture-time` 扩展头，以及 `control` / `cursor` DataChannel 收发。
- `worker.rs`：`--coda-remote-desktop-probe` 短生命周期能力探测与 `--coda-remote-desktop-worker` 会话主循环，包含防休眠/防息屏守卫、专用采集编码线程（含 `ShapeEncoder`）、8 ms 节流合并的 `pumpCursor` 泵、静止 0 fps 保证与优雅退出清理。

## 进程入口与管道边界

- **无会话不运行**：本 crate 不常驻后台，由宿主机控制面（`crates/codaRuntime/src/remoteDesktop/workerClient.rs`）通过当前可执行文件附带隐藏参数按需拉起，并交由进程组 / Windows Job Object 托管。
  - `--coda-remote-desktop-probe`：枚举显示器并探测硬件 H.264 能力，向 `stdout` 输出单行 `ProbeResult` JSON 后立即退出。
  - `--coda-remote-desktop-worker`：经 `stdin` 接收 `HostToWorker` NDJSON 指令，经 `stdout` 上报 `WorkerToHost` NDJSON 事件；采集/编码或显卡驱动异常仅导致当前工作进程退出并断开会话，不影响宿主机。
- **凭据与安全门禁**：
  - 宿主机持久 DTLS 私钥仅随首条 `Init` 指令经匿名 `stdin` 管道一次性传入，解析注入 `str0m` 后立即以 `Zeroizing` 清零释放，绝不写入命令行、环境变量、日志或错误信息。
  - DTLS 握手完成并对远端证书指纹执行恒定时间核对通过前，绝不打开桌面采集与编码器，也绝不推流。

## RD1b / RD1c-1 范围与构建档门控（RD-D16）

- **当前阶段范围（RD1b + RD1c-1 光标分离）**：Windows 宿主机仅查看（`viewOnly`）+ 局域网/本机直连；在查看端开启 `cursor` DataChannel 且 DTLS 指纹校验通过后启用 Windows 光标分离（DXGI 与 GDI 路径均通过 `cursor` 通道下发内容寻址 PNG 形状与坐标状态，关闭时自动回退桌面合成；非 Windows 平台返回明确的不支持提示）。`cursor` 通道契约见设计 §10.2.2。不含键鼠输入注入（RD1c 新建 `input/`）、音频、剪贴板、文件传输与自建 TURN 客户端，分期见设计 §10。
- **构建档裁剪**：仅桌面 Coda Bot 构建档（`product-bot`，排除 Android / iOS）通过 `target.'cfg(not(any(target_os = "android", target_os = "ios")))'.dependencies` 链接本 crate；独立 App（`product-work` / `product-harness` / `product-science`）与移动端不引入本 crate。

## 常用检查命令

```bash
cargo check -p coda-remote-desktop
cargo clippy -p coda-remote-desktop -- -D warnings
```

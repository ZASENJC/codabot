# codaDeviceScreen

设备屏幕的工作进程 crate（Cargo 包名 `coda-device-screen`）。配合 UU 远程，为控制设备建立合身的虚拟屏并铺满窗口。设计、分期与验收标准见 [docs/deviceScreenDesign.md](../../docs/deviceScreenDesign.md)。

`protocol` 在所有平台编译，供宿主复用；其余模块只在 `supported` 为真的平台编译。

## 模块

平台差异放在各目录的 `macos.rs`、`windows.rs`，公共逻辑每项一份。

- `lib.rs`：隐藏启动参数与入口 `tryRunWorker()`，由桌面外壳在 `product-bot` 档调用。
- `protocol.rs`：stdin / stdout 的 NDJSON 契约，也是设置文件和接口的数据结构。
- `worker.rs`：入口。指令与 UU 观测经主线程队列逐条交给会话。
- `session.rs`：唯一持有会话状态。判定连入与断开、选设备、建屏、铺放、换档、还原。
- `size.rs`：由设备屏幕算出虚拟屏的尺寸与各档宽度。
- `mainLoop/`：主线程事件循环，等待时继续处理系统事件。
- `display/`：建屏、换档、撤屏，其他屏幕布局的记录与还原。macOS 的布局修改由短命子进程执行。
- `window/`：列出、移动、还原窗口，打开应用，读取界面元素。
- `uu/`：只读观测 UU 的提示窗口、控制设备名称与当前推流屏。
- `gesture/`：公共手势识别与各平台的监听、注入。
- `driver/`（`src/` 内）：Windows 驱动的请求、心跳、安装与卸载。驱动本身是独立工程，见 [driver/readme.md](./driver/readme.md)。
- `build.rs`：`driver/package/` 中有已签名的驱动包时嵌入主程序。

## 运行边界

- `--coda-device-screen-worker <数据目录>` 从 stdin 逐行读取指令，向 stdout 输出事件。stdin 关闭时撤屏、还原窗口并退出。
- `--coda-device-screen-layout <JSON>` 修改一次屏幕布局后退出，仅由工作进程调用，只用于 macOS。
- `--coda-device-screen-driver <install|remove|status>` 安装、卸载或查询 Windows 驱动，以系统错误码退出。前两项须有管理员权限，由宿主经系统授权启动；`status` 供卸载程序使用。
- 移动窗口前先把原位写入数据目录的 `windows.json`，还原后删除。异常退出时下次启动按它还原。
- macOS 上移动窗口、读取控制设备名称和翻译手势需要辅助功能权限。Windows 不需要授权，但无法移动以管理员身份运行的窗口。不联网，不截屏。
- 控制设备名称与窗口标题只经 stdout 交给宿主，不写日志。
- macOS 异常退出时读取系统日志的 `log stream` 子进程可能残留，用 `pkill -f 'log stream.*UURemoteServer'` 清理。

Linux 上可用 `cargo clippy -p coda-device-screen --target <aarch64-apple-darwin|x86_64-pc-windows-msvc>` 做类型检查，链接与实测须在对应系统上进行。

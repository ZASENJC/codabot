# 设备屏幕虚拟显示驱动

Windows 上为[设备屏幕](../readme.md)接入虚拟显示器的 UMDF 驱动（UMDF 2.31、IddCx 1.4，要求 Windows 10 2004 及以上 x64）。它只接入、撤掉显示器并登记可用分辨率，系统送来的画面立即归还，不保存也不传出。

独立于仓库 Cargo 工作区，日常构建和检查不涉及它。

## 文件

- `src/protocol.rs`：控制码与数据结构，工作进程编译同一份。结构或含义变化时递增 `version`。
- `src/ffi.rs`：用到的 UMDF、IddCx 接口，字段与下标取自 WDK 头文件。
- `src/lib.rs`：驱动入口、显示器的接入与撤掉、模式登记、看门狗。
- `src/swapChain.rs`：取走并归还画面。
- `src/edid.rs`：显示器身份与名称。
- `codaDeviceScreen.inf`：安装信息，设备标识 `Root\CodaDeviceScreen`。
- `package/`：已签名的驱动包（`.dll`、`.inf`、`.cat`、`.cer`），由应用构建嵌入主程序。目录不存在时应用照常构建，设置页提示此版本未附带驱动。

## 行为

- 已登录的本机用户可打开设备。同一时刻只有一个占用者，其他程序的建屏请求会被拒绝。
- 占用者 5 秒没有发来心跳，驱动撤掉它的全部屏幕。

## 制作驱动包

改动驱动后递增 `Cargo.toml` 的版本，在装有 Rust、Visual C++ 生成工具和 Windows SDK 的 Windows x64 上运行，并提交 `package/`：

```powershell
bun apps/desktop/shell/scripts/packDeviceScreenDriver.ts
```

脚本下载并校验 WDK 的 NuGet 包，不安装 WDK。签名证书独立于应用签名，仅限代码签名用途，私钥不可导出，留在制作机当前用户的证书库中。换一台机器制作会产生新证书，用户更新驱动时需再次授权。

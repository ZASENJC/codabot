# Windows 开始菜单快捷方式修复立项设计（WS1）

> 状态（2026-12-13）：WS1 已随 [0.2.9 整合](./integration029.md) 进入 `dev`。**已完成 `makensis.exe` 最小占位编译验证，待 Windows 实机安装/卸载验收**。针对 Windows 安装后在系统搜索中无法检索到应用的问题，在 NSIS 安装脚本补齐开始菜单快捷方式创建，保持安装/卸载对称，并覆盖 Coda Bot 与各独立桌面 App 构建档。

## 1. 问题与根因

1. **现象**：通过 Windows NSIS 安装包完成安装后，桌面上已有 `${appName}.lnk` 快捷方式，但在 Windows 开始菜单/系统搜索中搜索 `coda` 或应用名时，无法检索到「应用」结果；若用户系统 `PATH` 中恰好存在同名可执行文件（例如终端 CLI `coda.exe`），系统搜索只会匹配到「运行命令」。
2. **根因**：
   - Windows 搜索的「应用」索引主要扫描开始菜单程序目录（当前用户 `%APPDATA%\Microsoft\Windows\Start Menu\Programs` 与系统级 `%ProgramData%\Microsoft\Windows\Start Menu\Programs`），不会把桌面 `.lnk` 快捷方式纳入应用索引；
   - [`apps/desktop/shell/installer/installer.nsi`](../apps/desktop/shell/installer/installer.nsi) 的 `Section "Install"` 中仅调用了 `CreateShortCut "$DESKTOP\${appName}.lnk" ...`，漏掉了开始菜单快捷方式 `$SMPROGRAMS\${appName}.lnk`；而同一脚本的 `Section "Uninstall"` 已包含 `Delete "$SMPROGRAMS\${appName}.lnk"`，卸载清理逻辑完整但安装阶段缺失。

## 2. 方案与边界（WS1）

### 2.1 修复方案

在 [`apps/desktop/shell/installer/installer.nsi`](../apps/desktop/shell/installer/installer.nsi) 的 `Section "Install"` 快捷方式创建段（沿用既有的 `SetShellVarContext current` 与 `SetOutPath "$INSTDIR\app\bin"`）：

1. 在创建快捷方式前以 `$0` 记录失败项文本（初始为空字符串），每次创建前执行 `ClearErrors`：
   - 保留桌面快捷方式：`CreateShortCut "$DESKTOP\${appName}.lnk" "$INSTDIR\app\Resources\app\startupLauncher.exe" "" "$INSTDIR\app\Resources\app.ico" 0`，通过 `${If} ${Errors}` 记录 `"桌面"`；
   - 补齐开始菜单快捷方式：先 `CreateDirectory "$SMPROGRAMS"` 确保当前用户的开始菜单程序目录存在，再执行 `CreateShortCut "$SMPROGRAMS\${appName}.lnk" "$INSTDIR\app\Resources\app\startupLauncher.exe" "" "$INSTDIR\app\Resources\app.ico" 0`，通过 `${If} ${Errors}` 记录 `"开始菜单"`（两处均失败时合并为 `"桌面和开始菜单"`）。
2. 两处创建互相独立、互不阻断；若 `$0 != ""`，沿用 `ACT` 非阻断策略弹出提示（保留 `/SD IDOK` 以兼容静默安装），告知用户无法创建对应位置快捷方式以及手动启动路径 `$INSTDIR\app\Resources\app\startupLauncher.exe`，不中止安装也不回退已写入文件。
3. 快捷方式名称、目录和图标均复用 `${appName}` 宏变量，同步覆盖 **Coda Bot** 与独立桌面 App（**Coda for Work**、**Coda Harness**、**Coda for Science**）的 Windows 安装包。
4. `Section "Uninstall"` 已包含 `Delete "$DESKTOP\${appName}.lnk"` 与 `Delete "$SMPROGRAMS\${appName}.lnk"`，无需改动即可保持安装/卸载对称。

### 2.2 不做的事

- 不在 Rust 桌面宿主启动期、开机自启或应用内更新器（`codaUpdate`）中新增 COM 快捷方式创建逻辑，保持快捷方式生命周期收口在 NSIS 安装/卸载阶段。
- 不修改现有开始菜单目录结构，仍直接放在 `$SMPROGRAMS\${appName}.lnk`（与卸载段一致）。

## 3. 验证结果与已知限制

- **编译验证（Windows x64，`makensis.exe` 最小占位参数）**：
  - 使用 `makensis.exe` 配合最小占位文件（占位 `webview2/*`、`checkRunning.exe`、`app.tar`）对 `apps/desktop/shell/installer/installer.nsi` 执行三组构建档编译，均以退出码 `0` 通过且无报错或新增告警：
    - Coda Bot（`appName="Coda Bot"`、`appDirName=CodaBot`、`appIdentifier=local.coda.desktop`）
    - 独立桌面 App 占位（`appName="Coda Work"`、`appDirName=CodaWork`、`appIdentifier=local.coda.work`）
    - 独立桌面 App 配置名（`appName="Coda for Work"`、`appDirName=CodaForWork`、`appIdentifier=local.coda.work`）
- **已知限制**：
  - 仅通过应用内增量更新升级、未重新运行 NSIS 安装包的已有 Windows 用户，不会自动补建开始菜单快捷方式（需重新运行新版 NSIS 安装包，或手动将桌面快捷方式复制到 `%APPDATA%\Microsoft\Windows\Start Menu\Programs`）；
  - 本立项仅完成 `makensis.exe` 最小占位编译验证，完整 NSIS 图形安装、Windows 开始菜单应用索引与卸载流程待 Windows 实机验收。

# `components/remoteDesktop` 远控查看器空位（RD0.1 规划中）

本目录为宿主机桌面远程控制的**查看端**界面预留，规范与分期见 [`docs/remoteDesktopDesign.md`](../../../../../../docs/remoteDesktopDesign.md)。

## 预留说明

- 遵循 `AGENTS.md`，占位期不创建含占位文案或空状态的假 `.vue` 组件；本目录只在立项分支存在，不先于实现进入 `dev`。
- 计划组件（按需懒加载）：
  - **RD1b**：远控查看器（`RTCPeerConnection` + `<video>`，仅查看）与统计浮层；桌面端以独立窗口打开。
  - **RD1c**：光标本地绘制、仅查看 / 控制切换与键鼠输入。
  - **RD4**：快捷键面板与宏、修饰键映射设置、移动端触控板模式与额外按键行、剪贴板与文件传输面板。
- 设备列表入口（`../relayDialog.vue`）与设置「设备互联」中的「远程控制」分区（`../settings/panels/deviceLink.vue`）随 RD1b 落地。

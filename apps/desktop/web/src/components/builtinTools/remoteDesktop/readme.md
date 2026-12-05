# `builtinTools/remoteDesktop` 前端卡片空位（RD0 计划占位）

本目录为 Coda Bot 图形桌面远程适配与原生桌面操控预留前端懒加载组件目录，对应规范与阶段规划见 [`docs/remoteDesktopDesign.md`](../../../../../../../docs/remoteDesktopDesign.md)。

## 预留说明

- 遵循 `AGENTS.md` 约束，占位期不创建含占位文案或空状态的假 `.vue` 组件，也不向 `../registry.ts` 登记未实现的工具名。
- 后续实施阶段计划按需懒加载落地以下组件：
  - **RD1**：对话内「请求远程接管桌面」卡片与外部远控槽位配置面板（配合 `settings/panels/deviceLink.vue`）；
  - **RD2 / RD3**：对话内实时桌面预览与 Human-First 接管交互卡片（支持 L3 变化帧流与原生 `RTCPeerConnection` 升级）。

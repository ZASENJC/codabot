import { isCloudRelay, isDesktop, isMobile, isRemoteConnection } from "./platform";
import { isStandaloneApp } from "./appProduct";

// 宿主决定工程存放位置与可用功能。web 为线上 Web 端：SSO 登录、工程存浏览器选择的本地目录，由构建时的 VITE_CODA_HOST 决定，
// 运行时不能切换；其余宿主沿用启动参数判断。页面只读这里的开关，服务端仍逐接口校验权限。
export const isWeb = import.meta.env.VITE_CODA_HOST === "web";
export type HostKind = "web" | "desktop" | "mobile" | "browser";
export const hostKind: HostKind = isWeb ? "web" : isDesktop ? "desktop" : isMobile ? "mobile" : "browser";

const local = !isWeb;
// 本机设备：直接运行在自己电脑上的客户端或独立 server，不是手机，也不是连接到其他设备。
const ownDevice = local && !isMobile && !isRemoteConnection && !isCloudRelay;
const localAccount = local && !isCloudRelay;
const toolHost = local && !isMobile;

export const hostCapabilities = {
  // 本机账号（系统浏览器 OIDC 登录）与离线自定义供应商；web 使用页面 SSO 会话。
  desktopAccount: localAccount,
  remoteConnection: isRemoteConnection,
  modules: ownDevice && !isStandaloneApp,
  revealFile: ownDevice,
  pluginManage: toolHost,
  ocr: toolHost,
  pluginInstall: toolHost && !isRemoteConnection && !isCloudRelay,
  developer: toolHost,
  mcp: local && !isMobile && !isCloudRelay,
  deviceLink: local && !isMobile && !isCloudRelay,
  ffmpeg: local && (!isMobile || isRemoteConnection),
  // Agent 的读写文件、执行程序等本机工具；web 只保留经网关推理的纯对话。
  agentTools: toolHost,
  // ACT: web 的纯对话 Agent 与用户级素材库尚未接入，先隐藏入口；接入后改为 true。
  agent: local,
  assetLibrary: toolHost,
  deviceConnection: local && !isCloudRelay,
  // 协作空间外部授权收件箱：外部 Agent 的主人授权卡只在本机桌面弹出（workWorkspaceToolkitDesign §4）。
  workspaceApprovals: ownDevice,
  // ACT: Tauri 外壳尚未接入系统混音抓取（native.rs subscribeMusicPulse 返回 None），先隐藏开关并跳过订阅；接入后改回 ownDevice。
  musicPulse: false,
} as const;

import type { KernelTool } from "@coda/agent-kernel";

// 顯示名稱與排程是宿主資訊，不加入 C3 的 wire descriptor。
export type HostKernelTool = KernelTool & { label: string; sequential?: true };

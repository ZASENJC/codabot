import type { HarnessRemoteDialogKind, HarnessRemoteTerminal } from "@coda/contracts/harnessRemote";

export type AgentBadge = { text: string; tone: "idle" | "working" | "attention" | "neutral" };

const dialogLabels: Record<HarnessRemoteDialogKind, string> = {
  trust: "信任确认",
  signIn: "登录",
  onboarding: "引导页",
  resume: "恢复会话",
  permission: "权限确认",
  unknownDialog: "对话框",
};

// 终端 Tab 上的 Agent 状态徽标：通用 Shell 与已结束终端不显示。
export function agentBadge(terminal: HarnessRemoteTerminal): AgentBadge | null {
  const { agent } = terminal;
  if (agent.adapter === "generic" || agent.state === "ended") return null;
  switch (agent.state) {
    case "idle": return { text: "空闲", tone: "idle" };
    case "working": return { text: "运行中", tone: "working" };
    case "starting": return { text: "启动中", tone: "neutral" };
    case "awaitingHuman": return { text: agent.dialog ? `等你 · ${dialogLabels[agent.dialog]}` : "等你", tone: "attention" };
    default: return { text: "状态未知", tone: "neutral" };
  }
}

export function agentName(terminal: HarnessRemoteTerminal) {
  switch (terminal.agent.adapter) {
    case "claudeCode": return "Claude Code";
    case "codex": return "Codex";
    case "agy": return "Antigravity";
    default: return "终端";
  }
}

export const isHarnessControlled = (terminal: HarnessRemoteTerminal) => terminal.control.kind === "harness";

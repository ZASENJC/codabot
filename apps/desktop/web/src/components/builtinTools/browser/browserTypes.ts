export type BrowserModifier = "Alt" | "Control" | "Meta" | "Shift";

export type BrowserMouseButton = "left" | "right" | "middle";

export type BrowserAttention = "sensitiveInput";

export type BrowserTabSummary = {
  tabId: string;
  url: string;
  title: string;
  active: boolean;
};

export type BrowserSourceKind = "bot" | "workspace" | "temporary";

export type BrowserInput =
  | { type: "mouse"; event: "move" | "down" | "up"; x: number; y: number; button?: BrowserMouseButton; clickCount?: 1 | 2; modifiers?: BrowserModifier[] }
  | { type: "click"; x: number; y: number; button?: BrowserMouseButton; clickCount?: 1 | 2; modifiers?: BrowserModifier[] }
  | { type: "wheel"; x: number; y: number; deltaX: number; deltaY: number; modifiers?: BrowserModifier[] }
  | { type: "key"; key: string; event?: "down" | "up" | "press"; modifiers?: BrowserModifier[] }
  | { type: "text"; text: string }
  | { type: "release" }
  | { type: "navigate"; url: string }
  | { type: "back" }
  | { type: "forward" }
  | { type: "reload" }
  | { type: "selectTab"; tabId: string }
  | { type: "newTab" }
  | { type: "closeTab"; tabId: string };

export type BrowserControl = "agent" | "human";

export type BrowserSessionState = {
  browserSessionId: string;
  tabId: string;
  url: string;
  title: string;
  canGoBack: boolean;
  canGoForward: boolean;
  status: "running" | "closed";
  control?: BrowserControl;
  attention?: BrowserAttention;
  tabs?: BrowserTabSummary[];
};

export type BrowserSessionSummary = BrowserSessionState & {
  sourceKind: BrowserSourceKind;
  botFile?: string;
  workspaceName?: string;
  startedAt: number;
  updatedAt: number;
};

export type BrowserStreamEvent =
  | { type: "state"; session: BrowserSessionState }
  | { type: "frame"; sessionId: string; tabId: string; data: string; mimeType: "image/jpeg"; width: number; height: number }
  | { type: "closed"; sessionId: string }
  | { type: "error"; message: string };

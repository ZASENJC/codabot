import type { Component } from "vue";
import { builtinToolPlugins } from "@coda/bot";
import { ensureElementPlus } from "@/lib/elementPlus";

type ComponentLoader = () => Promise<{ default: Component }>;

const loadNodeFocusCard: ComponentLoader = () => import("./canvas/nodeFocusCard.vue");

const builtinToolComponents: Record<string, ComponentLoader> = {
  askUser: () => import("./askUser/questionCard.vue"),
  addNode: loadNodeFocusCard,
  moveNodes: loadNodeFocusCard,
  renameNodes: loadNodeFocusCard,
  nodeTools: loadNodeFocusCard,
  connectNodes: loadNodeFocusCard,
  deleteEdges: loadNodeFocusCard,
  selectNodes: loadNodeFocusCard,
  arrangeCanvas: loadNodeFocusCard,
  fitCanvas: loadNodeFocusCard,
  codaGrantRequest: () => import("./permissionConnector/grantCard.vue"),
  fishPet: () => import("./fishPet/fishPetCard.vue"),
  qqOfficial: () => import("./qqOfficial/officialCard.vue"),
  workspaceCfPreflight: () => import("./workspace/cfDeployCard.vue"),
  workspaceCfDeploy: () => import("./workspace/cfDeployCard.vue"),
  openInWorkspace: () => import("./workspace/openWorkspaceCard.vue"),
};

const builtinToolConfigComponents: Record<string, ComponentLoader> = {
  biliEyes: () => import("./biliEyes/loginPanel.vue"),
  mailbox: () => import("./mailbox/mailboxPanel.vue"),
  permissionConnector: () => import("./permissionConnector/configPanel.vue"),
  qqOfficial: () => import("./qqOfficial/connectionPanel.vue"),
  webSearch: () => import("./webSearch/configPanel.vue"),
};

const knownBuiltinToolNames = new Set<string>(Object.values(builtinToolPlugins).flat());

export const builtinToolComponentNames: readonly string[] = Object.keys(builtinToolComponents);

export function isKnownBuiltinToolName(toolName: string): boolean {
  return knownBuiltinToolNames.has(toolName);
}

export function hasBuiltinToolConfigComponent(pluginName: string): boolean {
  return Object.hasOwn(builtinToolConfigComponents, pluginName);
}

export async function loadBuiltinToolComponent(toolName: string): Promise<Component | undefined> {
  if (!Object.hasOwn(builtinToolComponents, toolName)) return undefined;
  const loader = builtinToolComponents[toolName]!;
  const [, module] = await Promise.all([ensureElementPlus(), loader()]);
  return module.default;
}

export async function loadBuiltinToolConfigComponent(pluginName: string): Promise<Component | undefined> {
  if (!Object.hasOwn(builtinToolConfigComponents, pluginName)) return undefined;
  const loader = builtinToolConfigComponents[pluginName]!;
  const [, module] = await Promise.all([ensureElementPlus(), loader()]);
  return module.default;
}

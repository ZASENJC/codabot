import type { HostInput } from "@coda/contracts/hostApi";

export type ServiceName = HostInput<"service">["service"];

export const serviceActions = {
  assets: ["list", "read", "create", "update", "mkdir", "move", "delete", "import"],
  skills: ["list", "read", "create", "update"],
  canvas: [
    "getCanvas", "findCanvasNodes", "getCanvasNodes", "getCanvasEdges", "getNodeTools",
    "addCanvas", "switchCanvas", "renameCanvas", "addNode", "deleteNodes",
    "moveNodes", "renameNodes", "connectNodes", "deleteEdges", "selectNodes",
    "arrangeCanvas", "fitCanvas", "nodeTools",
  ],
  question: ["ask"],
  media: [
    "listModels", "getStatus", "generateImage", "generateVideo", "generateAudio",
    "generateMusic", "getMusicStatus", "recoverMusic", "stopMusic",
    "musicConnectionStatus", "musicWorks", "musicUploadCreate", "musicUploadContent",
    "musicUploadStatus", "musicUploadRemove", "musicBilibiliResolve", "musicBilibiliExtract",
  ],
  pluginBuilder: ["inspect", "build", "install"],
  modelCatalog: ["list"],
  mailboxDelivery: ["deliver"],
  search: ["query"],
  // 後續 D2 第 4 批依 fishPet 實際契約補齊 companionWindow 白名單，未登記者一律拒絕。
  companionWindow: [],
} as const satisfies Record<ServiceName, readonly string[]>;

export type ServiceAction<S extends ServiceName = ServiceName> = (typeof serviceActions)[S][number];

const actionSets: Record<ServiceName, ReadonlySet<string>> = {
  assets: new Set(serviceActions.assets),
  skills: new Set(serviceActions.skills),
  canvas: new Set(serviceActions.canvas),
  question: new Set(serviceActions.question),
  media: new Set(serviceActions.media),
  pluginBuilder: new Set(serviceActions.pluginBuilder),
  modelCatalog: new Set(serviceActions.modelCatalog),
  mailboxDelivery: new Set(serviceActions.mailboxDelivery),
  companionWindow: new Set(serviceActions.companionWindow),
  search: new Set(serviceActions.search),
};

export function isAllowedServiceAction(service: ServiceName, action: string): boolean {
  return Object.hasOwn(actionSets, service) && actionSets[service].has(action);
}

export type ServiceHandler = (
  service: ServiceName,
  action: string,
  args: Record<string, unknown>,
  signal: AbortSignal,
) => Promise<unknown>;

import { endpointTypes, type EndpointType, type OpenAiWireProtocol } from "@coda/identity/types";

const wireProtocols = ["openai-completions", "openai-responses"] as const;
const endpointTypeSet: ReadonlySet<string> = new Set(endpointTypes);

function readWireProtocols(raw: unknown): OpenAiWireProtocol[] {
  if (!Array.isArray(raw)) return [];
  return wireProtocols.filter(protocol => raw.includes(protocol));
}

function readEndpointTypes(raw: unknown): EndpointType[] {
  if (!Array.isArray(raw)) return [];
  const found = new Set(raw.filter((item): item is EndpointType => typeof item === "string" && endpointTypeSet.has(item)));
  return endpointTypes.filter(endpoint => found.has(endpoint));
}

export type GroupEndpointDeclaration = {
  supportedProtocols: OpenAiWireProtocol[];
  supportedEndpoints: EndpointType[];
};

// coda 租户条目的端点声明：优先取条目所属分组来源渠道目录（channelCatalogs.catalog.modelMetadata[model]），
// 该渠道对此模型有任何声明时即以它为准（可能不含 OpenAI 文本协议）；完全缺失时回落到定价来源写入 specs 的 supportedProtocols。
export function resolveGroupEndpointDeclaration(
  groupProtocols: unknown,
  groupEndpoints: unknown,
  fallbackProtocols: unknown,
): GroupEndpointDeclaration {
  const supportedEndpoints = readEndpointTypes(groupEndpoints);
  const declaredProtocols = readWireProtocols(groupProtocols);
  if (supportedEndpoints.length || declaredProtocols.length) {
    return { supportedProtocols: declaredProtocols, supportedEndpoints };
  }
  return { supportedProtocols: readWireProtocols(fallbackProtocols), supportedEndpoints: [] };
}

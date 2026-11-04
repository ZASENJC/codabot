// 桌面自定义供应商模型在模型目录中的标识：`custom:<供应商 ID>:<上游模型 ID>`。
// 网关模型直接使用上游 ID，两套命名互不重叠：选中即决定路由与计费来源，同名模型不会互相顶替。
const customModelKeyPattern = /^custom:([^:\s]{1,64}):([^,\s]+)$/;

export function customModelKey(providerId: string, modelId: string): string {
  return `custom:${providerId}:${modelId}`;
}

export function parseCustomModelKey(value: string): { providerId: string; modelId: string } | null {
  const matched = customModelKeyPattern.exec(value);
  return matched ? { providerId: matched[1]!, modelId: matched[2]! } : null;
}

// 界面展示只显示上游模型 ID。
export function displayModelId(value: string): string {
  return parseCustomModelKey(value)?.modelId ?? value;
}

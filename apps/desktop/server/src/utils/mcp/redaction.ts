const secretKey = /(?:api.?key|access.?token|refresh.?token|password|secret|authorization|cookie)$|^token$/i;

// 插件配置字段名由插件自定，按 configRules 中的 sensitive 或密码输入框声明脱敏。
function sensitiveFields(rules: unknown): Set<string> {
  const fields = new Set<string>();
  const visit = (items: unknown) => {
    if (!Array.isArray(items)) return;
    for (const rule of items) {
      if (!rule || typeof rule !== "object") continue;
      const { field, sensitive, props, children, control } = rule as Record<string, unknown>;
      if (typeof field === "string" && (sensitive === true || (props as Record<string, unknown> | undefined)?.type === "password")) fields.add(field);
      visit(children);
      if (Array.isArray(control)) for (const item of control) visit((item as Record<string, unknown> | null)?.rule);
    }
  };
  visit(rules);
  return fields;
}

export function redactSecrets(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(redactSecrets);
  if (typeof value === "string") {
    const trimmed = value.trim();
    if ((trimmed.startsWith("{") && trimmed.endsWith("}")) || (trimmed.startsWith("[") && trimmed.endsWith("]"))) {
      try {
        const parsed = JSON.parse(value);
        if (parsed && typeof parsed === "object") return JSON.stringify(redactSecrets(parsed));
      } catch {
        return value;
      }
    }
    return value;
  }
  if (!value || typeof value !== "object") return value;
  const record = value as Record<string, unknown>;
  const masked = record.config && typeof record.config === "object" && !Array.isArray(record.config) ? sensitiveFields(record.configRules) : undefined;
  return Object.fromEntries(Object.entries(record).map(([key, item]) => [
    key,
    secretKey.test(key)
      ? (item ? "[REDACTED]" : "")
      : key === "config" && masked?.size
        ? Object.fromEntries(Object.entries(redactSecrets(item) as Record<string, unknown>).map(([field, fieldValue]) => [field, masked.has(field) && fieldValue ? "[REDACTED]" : fieldValue]))
        : redactSecrets(item),
  ]));
}

export function redactToolOutput<T extends { content: { type: string; text?: string }[]; details?: unknown }>(output: T): T {
  return {
    ...output,
    content: output.content.map(part => part.type === "text" && typeof part.text === "string"
      ? { ...part, text: String(redactSecrets(part.text)) }
      : part),
    ...(output.details !== undefined ? { details: redactSecrets(output.details) } : {}),
  };
}

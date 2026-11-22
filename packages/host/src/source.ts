import { parse } from "@babel/parser";
import { isBuiltin } from "node:module";

const denied = new Set(["require", "process", "Bun", "Deno", "WebSocket", "XMLHttpRequest", "Worker", "SharedWorker", "fetch"]);

/** Return every value import before tree shaking. The independent WASM runtime is the actual I/O boundary. */
export function scanBackend(source: string, input = false, typescript = false) {
  if (Buffer.byteLength(source) > 4 * 1024 * 1024) throw new Error("v2 ESM 超過 4 MiB");
  const ast = parse(source, { sourceType: "module", createImportExpressions: true, plugins: typescript ? ["typescript"] : [] });
  const imports = new Set<string>();
  const nodes: unknown[] = [ast.program];
  while (nodes.length) {
    const value = nodes.pop();
    if (!value || typeof value !== "object") continue;
    const node = value as Record<string, unknown>;
    if (Array.isArray(node.attributes) && node.attributes.length || Array.isArray(node.assertions) && node.assertions.length) {
      throw new Error("v2 不允許載入器屬性或建置期巨集");
    }
    if (node.type === "ImportDeclaration" && node.importKind === "type" || node.exportKind === "type"
      || node.type === "TSTypeAnnotation" || node.type === "TSTypeAliasDeclaration" || node.type === "TSInterfaceDeclaration") continue;
    if (["ImportExpression", "Import", "MetaProperty", "TSImportEqualsDeclaration"].includes(String(node.type))
      || node.type === "Identifier" && denied.has(String(node.name))) throw new Error("v2 不允許動態載入或宿主原生 API");
    if (node.source && typeof node.source === "object" && "value" in node.source) {
      const spec = String(node.source.value);
      if (spec !== "@coda/host" && (!input || isBuiltin(spec) || /^(?:[a-z][a-z\d+.-]*:|@coda\/host\/|\/|\\|#)/i.test(spec))) {
        throw new Error(`v2 不允許載入 ${spec}`);
      }
      imports.add(spec);
    }
    for (const [key, child] of Object.entries(node)) {
      if (["loc", "comments", "leadingComments", "trailingComments", "innerComments", "extra"].includes(key)) continue;
      if (Array.isArray(child)) { for (const item of child) nodes.push(item); }
      else if (child && typeof child === "object") nodes.push(child);
    }
  }
  return imports;
}

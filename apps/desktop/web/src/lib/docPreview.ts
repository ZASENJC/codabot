import { isWeb } from "@/lib/host";
import { isMobile } from "@/lib/platform";

// 当前版本桌面端原生内嵌预览器支持的文档后缀（D1 PDF + D2 Word + D3 Excel/CSV + D5 PPT）。
const nativePreviewExtensions = new Set([
  "pdf",
  "docx",
  "docm",
  "dotx",
  "doc",
  "rtf",
  "odt",
  "xlsx",
  "xlsm",
  "xltx",
  "xlsb",
  "xls",
  "ods",
  "csv",
  "tsv",
  "pptx",
  "pptm",
  "ppsx",
  "ppsm",
  "potx",
  "ppt",
  "pps",
  "pot",
  "odp",
]);

export function documentExtensionOf(pathOrName: string): string {
  const clean = pathOrName.split(/[?#]/, 1)[0] ?? "";
  const dot = clean.lastIndexOf(".");
  if (dot <= 0 || dot === clean.length - 1) return "";
  return clean.slice(dot + 1).toLowerCase();
}

export function canPreviewDocumentInDrawer(pathOrName: string): boolean {
  if (isWeb || isMobile) return false;
  const ext = documentExtensionOf(pathOrName);
  return Boolean(ext && nativePreviewExtensions.has(ext));
}

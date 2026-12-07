import { ref } from "vue";
import { statRemoteFiles, previewRemoteFile } from "./filesApi";

// 远端文档的 Markdown 预览：识别哪些文本按 Markdown 渲染，文档里的链接与图片按远端路径解析（预览框与「文件」视图共用）。

const markdownExt = /\.(?:md|markdown|mdx|mkd|mdwn|mdown)$/iu;
// 没有扩展名、但习惯上写成 Markdown 的说明文件：内容里确有 Markdown 标题或代码块时才按 Markdown 渲染。
const markdownNames = /(?:^|\/)(?:README|CHANGELOG|CHANGES|HISTORY|CONTRIBUTING|AUTHORS|TODO|NOTES)$/u;
const markdownSyntax = /^(?:#{1,6}\s+\S|```|~~~)/mu;

/** 这份文本是不是 Markdown 文档。 */
export function isMarkdownDoc(path: string, text: string) {
  return markdownExt.test(path) || (markdownNames.test(path) && markdownSyntax.test(text));
}

/** 本次运行里上次选的显示方式（渲染 / 源码），打开下一份 Markdown 时沿用；不持久化。 */
export const markdownRendered = ref(true);

/** 远端 POSIX 路径归一：折叠 `.`、`..` 与重复斜杠。 */
function normalize(path: string) {
  const parts: string[] = [];
  for (const part of path.split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") parts.pop();
    else parts.push(part);
  }
  return `/${parts.join("/")}`;
}

/** 文档里相对引用的远端绝对路径：相对路径接到文档所在目录，`/` 开头按远端绝对路径，`~` 开头原样交给服务端。 */
export function resolveDocPath(docPath: string, ref: string) {
  if (ref.startsWith("~")) return ref;
  if (ref.startsWith("/")) return normalize(ref);
  return normalize(`${docPath.slice(0, docPath.lastIndexOf("/") + 1)}${ref}`);
}

export type DocLink =
  | { kind: "anchor"; id: string }
  | { kind: "url"; url: string }
  | { kind: "path"; path: string }
  | { kind: "ignore" };

/** 文档里一个链接的去向：页内锚点、http(s) 网址、远端文件（相对或绝对路径）；其他协议不处理。 */
export function docLinkOf(docPath: string, href: string): DocLink {
  if (href.startsWith("#")) return { kind: "anchor", id: decodeSafe(href.slice(1)) };
  if (/^https?:\/\//iu.test(href)) return { kind: "url", url: href };
  if (/^[a-z][a-z0-9+.-]*:/iu.test(href)) return { kind: "ignore" };
  const bare = href.replace(/[?#].*$/u, "");
  return bare ? { kind: "path", path: resolveDocPath(docPath, decodeSafe(bare)) } : { kind: "ignore" };
}

function decodeSafe(text: string) {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

/** 远端文件是文件还是目录（不存在时为空）。 */
export async function statDocPath(hostId: string, path: string) {
  const [item] = (await statRemoteFiles(hostId, [path])).items;
  return item?.kind === "file" || item?.kind === "dir" ? { path: item.path, kind: item.kind } : undefined;
}

/** 文档图片的解析：网址与 data URL 原样；远端路径经预览接口读出图片转成 data URL（同一预览内缓存）。 */
export function createImageResolver(hostId: string, docPath: string) {
  const cache = new Map<string, Promise<string | undefined>>();
  return (src: string) => {
    if (/^(?:https?:|data:)/iu.test(src)) return Promise.resolve(src);
    if (/^[a-z][a-z0-9+.-]*:/iu.test(src)) return Promise.resolve(undefined);
    const path = resolveDocPath(docPath, decodeSafe(src.replace(/[?#].*$/u, "")));
    let pending = cache.get(path);
    if (!pending) {
      pending = previewRemoteFile(hostId, path).then(
        preview => (preview.kind === "image" && preview.dataBase64 ? `data:${preview.mime};base64,${preview.dataBase64}` : undefined),
        () => undefined,
      );
      cache.set(path, pending);
    }
    return pending;
  };
}

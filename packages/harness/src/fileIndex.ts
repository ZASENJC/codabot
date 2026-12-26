// 工程文件索引：快速搜索（harnessSearchModal.vue）、@ 文件引用（fileMentionMenu.vue）与会话里点开文件（conversationLinks.vue）共用的取数与匹配。
import { computed, shallowRef } from "vue";
import { fetchProjectFiles, isAbortError } from "./gitApi";

type FileIndex = { directory: string; files: readonly string[]; truncated: boolean; loading: boolean; error: string };
const emptyIndex: FileIndex = { directory: "", files: [], truncated: false, loading: false, error: "" };

// 只留当前工程的一份，切换工程时重新读取。
const current = shallowRef<FileIndex>(emptyIndex);
let request: AbortController | undefined;
let reading = Promise.resolve();

/** 同一工程正在读取时一起等那一次。 */
function refresh(directory: string) {
  if (directory && !(current.value.directory === directory && current.value.loading)) reading = read(directory);
  return reading;
}

async function read(directory: string) {
  request?.abort();
  const controller = new AbortController();
  request = controller;
  const previous = current.value.directory === directory ? current.value : { ...emptyIndex, directory };
  current.value = { ...previous, loading: true, error: "" };
  try {
    const { files, truncated } = await fetchProjectFiles(directory, controller.signal);
    // 内容没变时沿用原数组，不触发重新匹配。
    const same = files.length === previous.files.length && files.every((path, index) => path === previous.files[index]);
    if (request === controller) current.value = { directory, files: same ? previous.files : files, truncated, loading: false, error: "" };
  } catch (error) {
    if (request !== controller || isAbortError(error)) return;
    current.value = { ...previous, loading: false, error: error instanceof Error ? error.message : "读取工程文件失败" };
  }
}

/** 已有结果立即可用；`refresh` 在后台重新读取，读完替换，失败时保留上次的结果并给出 `error`。 */
export function useFileIndex(directory: () => string) {
  return {
    index: computed(() => (current.value.directory === directory() ? current.value : emptyIndex)),
    refresh: () => refresh(directory()),
  };
}

const known = new WeakMap<readonly string[], Set<string>>();
function hasFile(files: readonly string[], path: string) {
  let paths = known.get(files);
  if (!paths) known.set(files, paths = new Set(files));
  return paths.has(path);
}

/** 工程内的相对路径（统一用 `/`，折叠 `.` 与 `..`）；不在工程里返回空串。正文里认出的路径不带盘符，两边都有盘符时才比较。 */
export function relativePath(directory: string, path: string) {
  const split = (text: string) => /^(?:\/?([a-z]):(?=\/))?(.*)$/is.exec(text.replaceAll("\\", "/"))!;
  const [, rootDrive, rootPath = ""] = split(directory);
  const [, drive, fullPath = ""] = split(path);
  if (rootDrive && drive && rootDrive.toLowerCase() !== drive.toLowerCase()) return "";
  const root = `${rootPath.replace(/\/+$/, "")}/`;
  let rest = fullPath;
  if (rest.startsWith(root)) rest = rest.slice(root.length);
  else if (/^[/~]/.test(rest)) return "";
  const parts: string[] = [];
  for (const part of rest.split("/")) {
    if (part === "..") {
      if (!parts.pop()) return "";
    } else if (part && part !== ".") parts.push(part);
  }
  return parts.join("/");
}

const rereadMs = 8000;

/** 核实一批路径是不是工程里的文件，返回相对工程的路径：按索引比对，不逐个访问磁盘；索引里没有的可能刚写出，隔几秒重读一次。索引没读到时抛错。 */
export function useFileStat(directory: () => string) {
  const { index, refresh } = useFileIndex(directory);
  let last = { directory: "", at: 0 };
  return async (paths: string[]) => {
    const root = directory();
    const relative = paths.map(path => relativePath(root, path));
    if (relative.some(path => path && !hasFile(index.value.files, path))) {
      const due = last.directory !== root || Date.now() - last.at > rereadMs;
      if (due) last = { directory: root, at: Date.now() };
      if (due || index.value.loading) await refresh();
      const { directory: loaded, files, error } = index.value;
      if (loaded !== root || (error && !files.length)) throw new Error(error || "读取工程文件失败");
    }
    return relative.map(path => (path && hasFile(index.value.files, path) ? { path, kind: "file" as const } : { path }));
  };
}

const lowered = new WeakMap<readonly string[], string[]>();
function lowerPaths(files: readonly string[]): string[] {
  let paths = lowered.get(files);
  if (!paths) lowered.set(files, paths = files.map(path => path.toLowerCase()));
  return paths;
}

function isSubsequence(text: string, query: string): boolean {
  let from = 0;
  for (const char of query) {
    const at = text.indexOf(char, from);
    if (at < 0) return false;
    from = at + char.length;
  }
  return true;
}

// 数字越小越靠前：文件名完全相同、开头、包含，路径包含，最后是文件名按顺序含有各字符；不匹配返回 -1。
// 查询词带 `/` 时按段依次对照路径各级。
function rankToken(path: string, token: string): number {
  const name = path.slice(path.lastIndexOf("/") + 1);
  if (!token.includes("/")) {
    if (name === token) return 0;
    const at = name.indexOf(token);
    if (at >= 0) return at === 0 ? 1 : 2;
    if (path.includes(token)) return 3;
    return isSubsequence(name, token) ? 4 : -1;
  }
  if (path === token) return 0;
  const at = path.indexOf(token);
  if (at >= 0) return at === 0 || path[at - 1] === "/" ? 1 : 3;
  const segments = path.split("/");
  let from = 0;
  for (const part of token.split("/")) {
    if (!part) continue;
    while (from < segments.length && !isSubsequence(segments[from]!, part)) from++;
    if (from++ >= segments.length) return -1;
  }
  return 4;
}

/** 按匹配程度取前 `limit` 个文件（同级时短路径在前）；空格分隔的多个词须全部命中，空查询从最浅层列起。 */
export function matchFiles(files: readonly string[], query: string, limit: number): { paths: string[]; total: number } {
  const tokens = query.trim().toLowerCase().replaceAll("\\", "/").split(/\s+/).filter(Boolean);
  const paths = lowerPaths(files);
  // 排序键把等级、路径长度与原序号合在一个数里，上万个匹配也只做一次数值排序。
  const keys: number[] = [];
  for (let index = 0; index < paths.length; index++) {
    const path = paths[index]!;
    let rank = 0;
    if (tokens.length) {
      for (const token of tokens) {
        const next = rankToken(path, token);
        if (next < 0) {
          rank = -1;
          break;
        }
        rank += next;
      }
    } else {
      for (let at = path.indexOf("/"); at >= 0; at = path.indexOf("/", at + 1)) rank++;
    }
    if (rank >= 0) keys.push((rank * 4096 + (tokens.length ? Math.min(path.length, 4095) : 0)) * 1_000_000 + index);
  }
  const sorted = Float64Array.from(keys).sort();
  return { paths: Array.from(sorted.subarray(0, limit), key => files[key % 1_000_000]!), total: keys.length };
}

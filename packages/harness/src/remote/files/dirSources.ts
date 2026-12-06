import type { HarnessWorkspaceFiles } from "../../host";
import { errorMessage } from "../remoteApi";
import { normalizePath } from "../sync/syncFormat";
import { listRemoteFiles, makeRemoteDir } from "./filesApi";
import { baseName, joinRemote } from "./filesFormat";

/** 一次列目录的结果：`path` 为解析后的目录路径，`dirs` 只含子目录名。 */
export type DirListing = { path: string; dirs: string[]; truncated: boolean };

/** 目录树选择器的数据来源：远端主机的整棵目录树，或当前工程之内的本机目录（相对工程根）。 */
export type DirSource = {
  /** 树根路径：远端为 `/`，工程为空串（工程根目录）。 */
  root: string;
  rootLabel: string;
  treeLabel: string;
  placeholder: string;
  /** 路径框旁的快捷跳转。 */
  home: { label: string; path: string };
  /** 列出目录；空串表示来源的默认目录。 */
  list(path: string): Promise<DirListing>;
  mkdir(path: string): Promise<void>;
  join(dir: string, name: string): string;
  errorText(failure: unknown, fallback: string): string;
};

/** 远端目录：空串交给服务端解析为主机默认目录、再缺省为家目录；隐藏目录由服务端过滤。 */
export function remoteDirSource(hostId: string): DirSource {
  return {
    root: "/",
    rootLabel: "/",
    treeLabel: "远端目录",
    placeholder: "输入路径后回车跳转，支持 ~",
    home: { label: "家目录", path: "~" },
    async list(path) {
      const result = await listRemoteFiles(hostId, { path: path || undefined });
      return { path: result.path, dirs: result.entries.filter(item => item.kind === "dir").map(item => item.name), truncated: result.truncated };
    },
    async mkdir(path) {
      await makeRemoteDir(hostId, path);
    },
    join: joinRemote,
    errorText: errorMessage,
  };
}

/**
 * 工程内的相对路径：`/` 分隔、去掉首尾分隔符；工程之内的绝对路径换成相对路径。
 * 越出工程（绝对路径不在工程内、含 `.` / `..` 段）时抛错，错误文字可直接展示。
 */
export function projectRelative(projectDirectory: string, input: string) {
  let path = input.trim().replace(/\\/g, "/");
  if (path.startsWith("/") || /^[A-Za-z]:\//.test(path)) {
    const root = normalizePath(projectDirectory);
    const full = normalizePath(path);
    if (full !== root && !full.startsWith(`${root}/`)) throw new Error("只能选择当前工程之内的目录");
    path = full.slice(root.length);
  }
  const parts = path.split("/").filter(Boolean);
  if (parts.some(part => part === "." || part === "..")) throw new Error("路径里不能含 . 或 ..，只能选择当前工程之内的目录");
  if (parts.some(part => /[\u0000-\u001f]/.test(part))) throw new Error("目录名不能含控制字符");
  return parts.join("/");
}

/** 把工程内的相对路径接到工程目录上，沿用工程目录的分隔符。 */
export function projectJoin(projectDirectory: string, relative: string) {
  const base = projectDirectory.replace(/[\\/]+$/, "") || projectDirectory;
  if (!relative) return base;
  const sep = base.includes("\\") && !base.includes("/") ? "\\" : "/";
  return `${base}${sep}${relative.split("/").join(sep)}`;
}

function workspaceErrorText(failure: unknown, fallback: string) {
  const response = (failure as { response?: { data?: { message?: unknown } } } | undefined)?.response;
  const message = response?.data?.message;
  if (typeof message === "string" && message) return message;
  return failure instanceof Error && failure.message && !response ? failure.message : fallback;
}

/** 当前工程之内的本机目录（经宿主工作区文件接口，路径相对工程根）；隐藏目录（`.git`、`.coda` 等）不列。 */
export function projectDirSource(files: HarnessWorkspaceFiles, projectDirectory: string): DirSource {
  return {
    root: "",
    rootLabel: baseName(projectDirectory) || projectDirectory,
    treeLabel: "工程目录",
    placeholder: "工程内路径，留空即工程根目录",
    home: { label: "工程根目录", path: "" },
    async list(path) {
      const relative = projectRelative(projectDirectory, path);
      const result = await files.list(relative);
      const dirs = result.entries.filter(item => item.type === "directory" && !item.name.startsWith(".")).map(item => item.name);
      return { path: relative, dirs, truncated: false };
    },
    async mkdir(path) {
      await files.mkdir(projectRelative(projectDirectory, path), false);
    },
    join: (dir, name) => (dir ? `${dir}/${name}` : name),
    errorText: workspaceErrorText,
  };
}

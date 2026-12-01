import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";
import axios from "axios";
import { createManifest, readManifest, writeManifest, blankCanvas, defaultCanvasName, type ProjectManifest, type ProjectOrigin, type SiteId } from "@/lib/projectManifest";
import useWorkspaceFiles from "@/lib/workspaceFiles";
import { hostCapabilities, isWeb } from "@/lib/host";
import { isCloudRelay, isMobile, isRemoteConnection } from "@/lib/platform";
import { selectedSite } from "@/lib/cloudClient";
import { checkLocalDirectory } from "@/lib/localDirectory";

export type Project = {
  directory: string;
  name: string;
  lastOpenedAt: number;
  // 工程身份由清单决定，目录只是位置；旧列表项没有这些字段时按无清单目录处理。
  projectId?: string;
  origin?: ProjectOrigin;
  siteId?: SiteId | null;
  userId?: string | null;
};

export type OpenResult = { project: Project; manifest: ProjectManifest; created: boolean };

export const useWorkspaceStore = defineStore("workspace", () => {
  const project = ref<Project | null>(null);
  const projectList = ref<Project[]>([]);
  const projectLoading = ref(false);
  const projectLoadingVisible = computed(() => projectLoading.value);
  // 当前工程的清单快照，供工作区页面读取 projectId/origin 与素材映射。
  const manifest = ref<ProjectManifest | null>(null);
  const editing = ref(false);
  const isDesktopProject = computed(() => manifest.value?.origin === "desktop");
  const boundCloudSite = computed<SiteId | null>(() =>
    editing.value && !isDesktopProject.value ? (manifest.value?.siteId ?? project.value?.siteId ?? null) : null,
  );
  watch(boundCloudSite, (next, prev) => {
    if ((next ?? selectedSite()) !== (prev ?? selectedSite())) {
      window.dispatchEvent(new Event("coda:cloud-site-changed"));
    }
  });

  async function checkDirectory(path: string, signal?: AbortSignal) {
    const { data } = await axios.get<{ code: number; data?: { directory: string }; message?: string }>("/api/workspaces/check", {
      params: { directory: path }, headers: { "x-coda-workspace": "1" }, signal,
    });
    signal?.throwIfAborted();
    if (data.code !== 200 || !data.data?.directory) throw new Error(data.message || "工作目录校验失败");
    return data.data.directory;
  }

  function remember(value: Project, previousDirectory: string) {
    projectList.value = [
      value,
      ...projectList.value.filter(item => item.directory !== previousDirectory && item.directory !== value.directory),
    ];
  }

  function profile(value: ProjectManifest, directory: string, previous?: Project, folderName?: string): Project {
    return {
      directory,
      name: previous?.name || folderName || directory.split(/[\\/]/).filter(Boolean).at(-1) || directory,
      lastOpenedAt: Date.now(),
      projectId: value.projectId,
      origin: value.origin,
      siteId: value.siteId,
      userId: value.userId,
    };
  }

  async function addProject(path: string, name?: string, signal?: AbortSignal, previousDirectory = path) {
    // 线上 Web 的目录是浏览器本地文件夹句柄键：打开时（用户点击中）申请读写权限，名称取文件夹名。
    const local = isWeb ? await checkLocalDirectory(path) : undefined;
    signal?.throwIfAborted();
    const checkedDirectory = local?.directory ?? await checkDirectory(path, signal);
    const existing = previousDirectory === checkedDirectory
      ? projectList.value.find(item => item.directory === checkedDirectory)
      : projectList.value.find(item => item.directory === previousDirectory);
    const files = useWorkspaceFiles(checkedDirectory);
    const found = await readManifest(files);
    signal?.throwIfAborted();
    let value: ProjectManifest;
    let created = false;
    if (found) {
      // 目录移动：新旧清单必须属于同一工程，否则停止而不是把两个目录合并成一个工程。
      if (previousDirectory !== checkedDirectory && existing?.projectId && existing.projectId !== found.projectId) {
        throw new Error("目标目录中是另一个工程，已停止打开；请选择原工程目录");
      }
      value = found;
    } else if (existing && previousDirectory !== checkedDirectory) {
      // 已知工程迁移到无清单目录：不能复用旧 UUID + 空绑定，也不能降级成新桌面工程。
      throw new Error("目标目录没有本工程的项目清单，已停止移动；请选择原工程目录或恢复清单");
    } else if (existing?.origin !== undefined) {
      // 本版本登记过来源的工程（cloud 或 desktop）清单缺失时一律停止：绑定无法从目录推断。
      throw new Error("项目清单缺失，已停止打开；请恢复原清单");
    } else {
      // 无清单旧目录首次导入（含本版本之前的列表项）：分配新的 desktop UUID，不继承任何既有绑定。
      value = createManifest({ projectId: crypto.randomUUID(), origin: "desktop" });
      await writeManifest(files, value);
      created = true;
    }
    const opened = profile(value, checkedDirectory, existing, local?.name);
    if (name?.trim()) opened.name = name.trim();
    if (!project.value || project.value.directory === checkedDirectory) manifest.value = value;
    remember(opened, previousDirectory);
    return { project: opened, manifest: value, created } satisfies OpenResult;
  }

  async function openProject(path: string, previousDirectory = path, signal?: AbortSignal) {
    const opened = await addProject(path, undefined, signal, previousDirectory);
    project.value = opened.project;
    manifest.value = opened.manifest;
    editing.value = true;
    return opened;
  }

  function updateManifest(directory: string, value: ProjectManifest) {
    const previous = project.value?.directory === directory ? project.value : projectList.value.find(item => item.directory === directory);
    const opened = profile(value, directory, previous);
    remember(opened, directory);
    if (project.value?.directory === directory) {
      project.value = opened;
      manifest.value = value;
    }
  }

  function renameProject(path: string, name: string) {
    const target = projectList.value.find(item => item.directory === path);
    if (!target || !name.trim()) return;
    target.name = name.trim();
    if (project.value?.directory === path) project.value = target;
  }

  function removeProject(path: string) {
    projectList.value = projectList.value.filter(item => item.directory !== path);
    if (project.value?.directory === path) { project.value = null; manifest.value = null; editing.value = false; }
  }
  function setEditing(value: boolean) { editing.value = value; }

  // 本机最近项目登记到桌面服务端，线上 Web 接力时据此列出本机项目；接力页面改为读取这份列表。
  let registerTimer: ReturnType<typeof setTimeout> | undefined;
  if (hostCapabilities.desktopAccount && !isMobile && !isRemoteConnection && !isCloudRelay) {
    watch(projectList, list => {
      clearTimeout(registerTimer);
      registerTimer = setTimeout(() => {
        void axios.post("/api/workspaces/projects/save", {
          projects: list.map(({ directory, name, projectId, lastOpenedAt }) => ({ directory, name, ...(projectId ? { projectId } : {}), lastOpenedAt })),
        }, { headers: { "x-coda-workspace": "1" } }).catch(() => {});
      }, 1000);
    }, { deep: true, immediate: true });
  }
  async function loadRelayProjects() {
    const { data } = await axios.get<{ data: { directory: string; name: string; projectId?: string; lastOpenedAt: number }[] }>("/api/workspaces/projects/list", { headers: { "x-coda-workspace": "1" } });
    const existingByDir = new Map(projectList.value.map(item => [item.directory, item]));
    const hostDirs = new Set(data.data.map(item => item.directory));
    const merged = data.data.map(item => {
      const existing = existingByDir.get(item.directory);
      return existing
        ? {
            ...existing,
            name: existing.name || item.name,
            projectId: existing.projectId ?? item.projectId,
            lastOpenedAt: Math.max(existing.lastOpenedAt, item.lastOpenedAt),
          }
        : { ...item, lastOpenedAt: item.lastOpenedAt };
    });
    for (const item of projectList.value) {
      if (!hostDirs.has(item.directory)) merged.push(item);
    }
    projectList.value = merged;
  }

  return {
    project, projectList, projectLoading, projectLoadingVisible,
    manifest, editing, isDesktopProject, defaultCanvasName, blankCanvas,
    addProject, openProject, updateManifest, renameProject, removeProject, setEditing, loadRelayProjects,
  };
}, {
  persist: {
    // 接力页面与远端连接单独保存，避免覆盖本机项目列表。
    key: isCloudRelay || isRemoteConnection ? "coda.relayProjectList" : "coda.projectList",
    pick: ["project", "projectList"],
  },
});

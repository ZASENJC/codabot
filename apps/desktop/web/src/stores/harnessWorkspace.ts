import { defineStore } from "pinia";
import { ref } from "vue";
import axios from "axios";

export type HarnessWorkspaceProject = {
  directory: string;
  name: string;
  lastOpenedAt: number;
};

function folderDisplayName(directory: string): string {
  return directory.split(/[\\/]/).filter(Boolean).at(-1) || directory;
}

// Coda Harness 独立工程列表（与 Work 的 coda.projectList 完全隔离）：
// 只经 /api/workspaces/check 校验本地目录，不创建 .coda.json，不写入 Work 首页与接力列表。
export const useHarnessWorkspaceStore = defineStore("harnessWorkspace", () => {
  const project = ref<HarnessWorkspaceProject | null>(null);
  const projectList = ref<HarnessWorkspaceProject[]>([]);

  async function checkDirectory(path: string, signal?: AbortSignal): Promise<string> {
    const { data } = await axios.get<{ code: number; data?: { directory: string }; message?: string }>("/api/workspaces/check", {
      params: { directory: path },
      headers: { "x-coda-workspace": "1" },
      signal,
    });
    signal?.throwIfAborted();
    if (data.code !== 200 || !data.data?.directory) {
      throw new Error(data.message || "项目目录校验失败");
    }
    return data.data.directory;
  }

  async function addProject(path: string, name?: string, signal?: AbortSignal, previousDirectory = path) {
    const checkedDirectory = await checkDirectory(path, signal);
    const existingIndex = projectList.value.findIndex(item => item.directory === checkedDirectory);
    const previousIndex = previousDirectory !== checkedDirectory
      ? projectList.value.findIndex(item => item.directory === previousDirectory)
      : -1;
    const existing = existingIndex >= 0
      ? projectList.value[existingIndex]
      : (previousIndex >= 0 ? projectList.value[previousIndex] : undefined);
    const opened: HarnessWorkspaceProject = {
      directory: checkedDirectory,
      name: name?.trim() || existing?.name || folderDisplayName(checkedDirectory),
      lastOpenedAt: Date.now(),
    };

    const next = [...projectList.value];
    if (existingIndex >= 0) {
      next[existingIndex] = opened;
      if (previousIndex >= 0 && previousIndex !== existingIndex) {
        next.splice(previousIndex, 1);
      }
    } else if (previousIndex >= 0) {
      next[previousIndex] = opened;
    } else {
      next.push(opened);
    }
    projectList.value = next;
    project.value = opened;
    return { project: opened };
  }

  function removeProject(path: string) {
    projectList.value = projectList.value.filter(item => item.directory !== path);
    if (project.value?.directory === path) {
      project.value = projectList.value[0] ?? null;
    }
  }

  return {
    project,
    projectList,
    addProject,
    removeProject,
  };
}, {
  persist: {
    key: "coda.harness.projectList",
    pick: ["project", "projectList"],
  },
});

import { parseProjectManifest } from "@coda/contracts/projectManifest";
import type { ProjectManifest, ProjectOrigin, SiteId, TenantId } from "@coda/contracts/projectManifest";
import type useWorkspaceFiles from "./workspaceFiles";

export { assetExtension, assetPath, parseProjectManifest } from "@coda/contracts/projectManifest";
export type { AssetKind, ManifestAsset, ProjectManifest, ProjectOrigin, SiteId, TenantId } from "@coda/contracts/projectManifest";

export const manifestFileName = ".coda.json";
export const defaultCanvasName = "工作台1.json";

type WorkspaceFiles = ReturnType<typeof useWorkspaceFiles>;

export function createManifest(input: { projectId: string; origin: ProjectOrigin; siteId?: TenantId | null; userId?: string | null; canvas?: string }) {
  return parseProjectManifest({
    formatVersion: 1,
    projectId: input.projectId,
    origin: input.origin,
    siteId: input.siteId ?? null,
    userId: input.userId ?? null,
    canvas: input.canvas ?? defaultCanvasName,
    assets: [],
  });
}

// 新工程只需要一个空工作台；线上工程接手同样从这里生成，保证两端工作台结构一致。
export function blankCanvas() {
  return { codaCanvas: true, nodes: [], edges: [], viewport: { x: 0, y: 0, zoom: 1 } };
}

// 清单损坏时明确报错，既不改写成 desktop，也不静默新建另一个工程。
export async function readManifest(files: WorkspaceFiles) {
  try {
    return parseProjectManifest(await files.readJson(manifestFileName));
  } catch (error) {
    if ((error as { response?: { status?: number } }).response?.status === 404) return null;
    if (error instanceof SyntaxError) throw new Error("项目清单不是有效的 JSON，已停止打开该目录");
    throw error;
  }
}

export function writeManifest(files: WorkspaceFiles, manifest: ProjectManifest) {
  return files.writeJson(manifestFileName, manifest);
}

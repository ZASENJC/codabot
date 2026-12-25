import type {
  HarnessRemoteFileCancelResult,
  HarnessRemoteFileDeleteResult,
  HarnessRemoteFileDownloadRequest,
  HarnessRemoteFileEntry,
  HarnessRemoteFileList,
  HarnessRemoteFileListRequest,
  HarnessRemoteFilePreview,
  HarnessRemoteFileStage,
  HarnessRemoteFileStageRequest,
  HarnessRemoteFileStatResult,
  HarnessRemoteFileTransferResult,
  HarnessRemoteFileUploadRequest,
} from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";

// 远端文件栏路由的类型化封装：路径相对 `/api/harness/remote`，文件路径一律放在 JSON 请求体里。
const bridge = () => useHost().remote;
const filesPath = (hostId: string, action: string) => `/hosts/${hostId}/files/${action}`;

export const listRemoteFiles = (hostId: string, body: HarnessRemoteFileListRequest) => bridge().request<HarnessRemoteFileList>("POST", filesPath(hostId, "list"), body);
export const previewRemoteFile = (hostId: string, path: string) => bridge().request<HarnessRemoteFilePreview>("POST", filesPath(hostId, "preview"), { path });
export const statRemoteFiles = (hostId: string, paths: string[]) => bridge().request<HarnessRemoteFileStatResult>("POST", filesPath(hostId, "stat"), { paths });
export const uploadToRemote = (hostId: string, body: HarnessRemoteFileUploadRequest) => bridge().request<HarnessRemoteFileTransferResult>("POST", filesPath(hostId, "upload"), body);
export const downloadFromRemote = (hostId: string, body: HarnessRemoteFileDownloadRequest) => bridge().request<HarnessRemoteFileTransferResult>("POST", filesPath(hostId, "download"), body);
export const stageRemoteFiles = (hostId: string, body: HarnessRemoteFileStageRequest) => bridge().request<HarnessRemoteFileStage>("POST", filesPath(hostId, "stage"), body);
/** 取消传输：文件栏给 `opId`，终端上传给 `uploadId`；`cancelled` 为假表示已经结束。 */
export const cancelRemoteTransfer = (hostId: string, opId: string) => bridge().request<HarnessRemoteFileCancelResult>("POST", filesPath(hostId, "cancel"), { opId });
export const makeRemoteDir = (hostId: string, path: string) => bridge().request<HarnessRemoteFileEntry>("POST", filesPath(hostId, "mkdir"), { path });
export const deleteRemoteFiles = (hostId: string, paths: string[]) => bridge().request<HarnessRemoteFileDeleteResult>("POST", filesPath(hostId, "delete"), { paths });
export const dropRemoteStage = (stageId: string) => bridge().request<unknown>("DELETE", `/stages/${stageId}`);

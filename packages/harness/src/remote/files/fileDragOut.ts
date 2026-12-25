import { harnessRemoteStageBytesMax } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { errorCode, errorMessage, isTransferCancelled } from "../remoteApi";
import { dropRemoteStage, stageRemoteFiles } from "./filesApi";
import type { FileTransfers } from "./fileTransfers";
import { baseName } from "./filesFormat";

const tooLargeHint = "所选内容超过 50 MiB，请在右键菜单中选择“下载到…”";

/** 拖出能力：宿主提供 `startFileDrag` 时才可用。 */
export function canDragOut() {
  return typeof useHost().remote.startFileDrag === "function";
}

// 把远端文件拖到系统其他位置：先暂存到本机拖拽缓存，再交给宿主发起系统拖拽，拖拽结束（放下或取消）后删除暂存。
// `startFileDrag` 在拖拽会话结束时 resolve；暂存期间若鼠标已松开则放弃本次拖拽。
export async function dragOut(hostId: string, paths: string[], knownBytes: number, transfers: FileTransfers) {
  const { toast, remote } = useHost();
  if (!remote.startFileDrag) return;
  if (knownBytes > harnessRemoteStageBytesMax) {
    toast.info(tooLargeHint);
    return;
  }
  let released = false;
  const onUp = () => { released = true; };
  window.addEventListener("pointerup", onUp, { once: true, capture: true });
  const opId = transfers.begin(hostId, `准备拖出 ${baseName(paths[0]!)}${paths.length > 1 ? ` 等 ${paths.length} 项` : ""}`);
  let stageId = "";
  try {
    const stage = await transfers.run(opId, () => stageRemoteFiles(hostId, { paths, opId }));
    if (!stage) return;
    stageId = stage.stageId;
    transfers.finish(opId);
    if (released) {
      toast.info("文件较大，松开鼠标前未准备完成，请重新拖动，或使用“下载到…”");
      return;
    }
    await remote.startFileDrag(stage.localPaths);
  } catch (error) {
    if (isTransferCancelled(error)) {
      transfers.fail(opId, error, "已取消");
      return;
    }
    transfers.dismiss(opId);
    toast.error(errorCode(error) === "STAGE_TOO_LARGE" ? tooLargeHint : errorMessage(error, "拖出失败"));
  } finally {
    window.removeEventListener("pointerup", onUp, { capture: true });
    if (stageId) void dropRemoteStage(stageId).catch(() => {});
  }
}

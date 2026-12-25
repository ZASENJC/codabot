import { errorMessage, isTransferCancelled, uploadFiles } from "./remoteApi";

// 内存上传（粘贴图片）的总量上限；更大的文件请拖入终端，由本机路径流式上传。
export const blobUploadLimitBytes = 25 * 1024 * 1024;

const imageExtensions: Record<string, string> = { "image/png": "png", "image/jpeg": "jpg", "image/gif": "gif", "image/webp": "webp", "image/bmp": "bmp" };

function readBase64(file: File) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(reader.error ?? new Error("读取文件失败"));
    reader.onload = () => resolve(String(reader.result).replace(/^data:[^,]*,/, ""));
    reader.readAsDataURL(file);
  });
}

function blobName(file: File, index: number) {
  if (file.name && file.name !== "image.png") return file.name;
  const extension = imageExtensions[file.type] ?? "png";
  return `image-${Date.now()}-${index + 1}.${extension}`;
}

// 主人自己取消的不算出错。
const failureText = (error: unknown) => isTransferCancelled(error) ? "" : errorMessage(error, "上传失败");

// 把内存中的文件上传到终端；返回错误文案（成功或已取消为空串），进度经事件流展示。
export async function uploadBlobFiles(terminalId: string, files: File[]) {
  const total = files.reduce((sum, file) => sum + file.size, 0);
  if (total > blobUploadLimitBytes) return "文件合计超过 25 MiB，请直接拖入终端区域上传";
  try {
    const blobs = await Promise.all(files.map(async (file, index) => ({ name: blobName(file, index), data: await readBase64(file) })));
    await uploadFiles(terminalId, { blobs });
    return "";
  } catch (error) {
    return failureText(error);
  }
}

// 本机路径上传（系统拖放）；`keep` 表示放进终端当前目录作为正式文件。
export async function uploadLocalPaths(terminalId: string, paths: string[], keep: boolean) {
  try {
    await uploadFiles(terminalId, { paths, keep: keep || undefined });
    return "";
  } catch (error) {
    return failureText(error);
  }
}

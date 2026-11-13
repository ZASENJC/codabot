import axios from "axios";
import { readonly, ref, watch } from "vue";
import { currentAccountScopeKey, peekDesktopAccount } from "./cloudClient";
import { isWeb } from "./host";

const localHeaders = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const maxRawUploadBytes = 8 * 1024 * 1024;
const maxEncodedAvatarBytes = 5 * 1024 * 1024;
const targetAvatarSize = 512;

const avatarUrl = ref<string | null>(null);
let fetchSeq = 0;
let initialized = false;

function readBlobAsDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => (typeof reader.result === "string" ? resolve(reader.result) : reject(new Error("读取图片失败")));
    reader.onerror = () => reject(new Error("读取图片失败"));
    reader.readAsDataURL(blob);
  });
}

function loadHtmlImage(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("无法解析所选图片文件"));
    img.src = src;
  });
}

function estimateDataUrlBytes(dataUrl: string): number {
  const comma = dataUrl.indexOf(",");
  const body = comma >= 0 ? dataUrl.slice(comma + 1) : dataUrl;
  return Math.floor((body.length * 3) / 4);
}

async function prepareAccountAvatarDataUrl(file: File): Promise<string> {
  if (!file.size) throw new Error("所选图片文件为空");
  if (file.size > maxRawUploadBytes) throw new Error("所选图片不能超过 8MB");
  const isGif = file.type === "image/gif" || /\.gif$/i.test(file.name);
  if (isGif) {
    if (file.size > maxEncodedAvatarBytes) throw new Error("GIF 动图头像不能超过 5MB");
    return readBlobAsDataUrl(file);
  }
  const sourceUrl = await readBlobAsDataUrl(file);
  const img = await loadHtmlImage(sourceUrl);
  const width = img.naturalWidth || img.width;
  const height = img.naturalHeight || img.height;
  if (!width || !height) throw new Error("无法识别图片尺寸");

  const side = Math.min(width, height);
  const outSize = Math.min(targetAvatarSize, side);
  const sx = Math.floor((width - side) / 2);
  const sy = Math.floor((height - side) / 2);

  const canvas = document.createElement("canvas");
  canvas.width = outSize;
  canvas.height = outSize;
  const ctx = canvas.getContext("2d");
  if (!ctx) {
    if (file.size > maxEncodedAvatarBytes) throw new Error("自定义头像图片不能超过 5MB");
    return sourceUrl;
  }
  ctx.clearRect(0, 0, outSize, outSize);
  ctx.drawImage(img, sx, sy, side, side, 0, 0, outSize, outSize);

  const webp = canvas.toDataURL("image/webp", 0.9);
  const result = webp.startsWith("data:image/webp") ? webp : canvas.toDataURL("image/png");
  if (estimateDataUrlBytes(result) > maxEncodedAvatarBytes) {
    throw new Error("头像图片压缩后仍超过 5MB，请更换更小的图片");
  }
  return result;
}

export async function refreshAccountAvatar(): Promise<string | null> {
  if (isWeb) {
    avatarUrl.value = null;
    return null;
  }
  const snapshot = peekDesktopAccount();
  if (snapshot && !snapshot.signedIn) {
    fetchSeq += 1;
    avatarUrl.value = null;
    return null;
  }
  const seq = ++fetchSeq;
  try {
    const { data } = await axios.get<{ code: number; data?: { avatarDataUrl?: string | null } }>(
      "/api/desktop/account/avatar",
      { headers: localHeaders },
    );
    if (seq !== fetchSeq) return avatarUrl.value;
    const next = data.code === 200 && typeof data.data?.avatarDataUrl === "string" && data.data.avatarDataUrl
      ? data.data.avatarDataUrl
      : null;
    avatarUrl.value = next;
    return next;
  } catch {
    if (seq === fetchSeq) avatarUrl.value = null;
    return null;
  }
}

export async function uploadAccountAvatar(file: File): Promise<string | null> {
  const dataBase64 = await prepareAccountAvatarDataUrl(file);
  const { data } = await axios.post<{ code: number; data?: { avatarDataUrl?: string | null }; message?: string }>(
    "/api/desktop/account/avatar/save",
    { action: "set", dataBase64 },
    { headers: localHeaders },
  );
  if (data.code !== 200) throw new Error(data.message || "保存自定义头像失败");
  const next = data.data?.avatarDataUrl ?? null;
  fetchSeq += 1;
  avatarUrl.value = next;
  window.dispatchEvent(new CustomEvent("coda:account-avatar-changed", { detail: { avatarDataUrl: next } }));
  return next;
}

export async function resetAccountAvatar(): Promise<void> {
  const { data } = await axios.post<{ code: number; message?: string }>(
    "/api/desktop/account/avatar/save",
    { action: "reset" },
    { headers: localHeaders },
  );
  if (data.code !== 200) throw new Error(data.message || "恢复默认头像失败");
  fetchSeq += 1;
  avatarUrl.value = null;
  window.dispatchEvent(new CustomEvent("coda:account-avatar-changed", { detail: { avatarDataUrl: null } }));
}

export function clearBrokenAccountAvatar(failedUrl: string | null | undefined) {
  if (failedUrl && avatarUrl.value === failedUrl) {
    avatarUrl.value = null;
  }
}

function ensureInitialized() {
  if (initialized || typeof window === "undefined" || isWeb) return;
  initialized = true;
  window.addEventListener("coda:account-authenticated", () => {
    void refreshAccountAvatar();
  });
  window.addEventListener("coda:account-replaced", () => {
    void refreshAccountAvatar();
  });
  window.addEventListener("coda:account-invalidated", () => {
    fetchSeq += 1;
    avatarUrl.value = null;
  });
  window.addEventListener("coda:account-scope-changed", () => {
    avatarUrl.value = null;
    void refreshAccountAvatar();
  });
  watch(
    () => currentAccountScopeKey(),
    () => {
      avatarUrl.value = null;
      void refreshAccountAvatar();
    },
  );
  void refreshAccountAvatar();
}

export function useAccountAvatar() {
  ensureInitialized();
  return readonly(avatarUrl);
}

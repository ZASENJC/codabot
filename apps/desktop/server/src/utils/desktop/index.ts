import type { Request } from "express";
import conf from "@/utils/conf";
import type { DesktopRuntime, desktopUpdateAttempt, updateSnapshot } from "@coda/contracts/desktop";
import { fetchVerifiedRelease, type verifiedRelease } from "./updateRelease";

const updateRuntimeId = crypto.randomUUID();
const compareVersions = (left: string, right: string) => Bun.semver.order(left.replace("-dev.", "-0."), right.replace("-dev.", "-0."));
let cancelledUpdateAttempt: string | undefined;

function getInstallFailure(local: Awaited<ReturnType<DesktopRuntime["updater"]["getLocalInfo"]>>, applyError?: string): updateSnapshot["installFailure"] {
  if (local.channel === "dev") return;
  const attempt = conf.get("desktopUpdateAttempt");
  if (!attempt) return;
  if (typeof attempt !== "object" || ![attempt.attemptId, attempt.runtimeId, attempt.channel, attempt.targetVersion, attempt.targetHash]
    .every(value => typeof value === "string" && value.length > 0 && value.length <= 512)
    || (attempt.failure !== undefined && typeof attempt.failure !== "string")) {
    try { conf.delete("desktopUpdateAttempt"); }
    catch (error) { console.error("清理无效更新核验记录失败：", error); }
    return;
  }
  if (attempt.attemptId === cancelledUpdateAttempt) {
    // 取消时可能遇到短暂写锁；后续只读回查继续清理，不能误报为安装失败。
    try { conf.delete("desktopUpdateAttempt"); }
    catch (error) { console.error("清理已取消更新核验记录失败：", error); }
    return;
  }
  // ACT: 页面刷新不算重启；由进程内标识区分交接中与下一次实际启动。
  if (attempt.runtimeId === updateRuntimeId && !attempt.failure && !applyError) return;
  try {
    compareVersions(attempt.targetVersion, attempt.targetVersion);
  } catch {
    try { conf.delete("desktopUpdateAttempt"); }
    catch (error) { console.error("清理无效更新核验记录失败：", error); }
    return;
  }
  let installedNewerVersion = false;
  try { installedNewerVersion = compareVersions(local.version, attempt.targetVersion) > 0; }
  catch { /* 本地版本异常也属于核验失败，保留合法的更新目标。 */ }
  if (local.channel === attempt.channel && (local.version === attempt.targetVersion && local.hash === attempt.targetHash
    || installedNewerVersion)) {
    try { conf.delete("desktopUpdateAttempt"); }
    catch (error) { console.error("清理已完成更新核验记录失败：", error); }
    return;
  }
  const message = attempt.failure || applyError || "更新重启后的版本或构建号与目标不一致，请下载完整安装包重新安装。";
  if (!attempt.failure) {
    // ACT: 磁盘满或权限异常时，已有目标仍足以显示完整安装指引，补记失败不能阻断状态查询。
    try { conf.set("desktopUpdateAttempt", { ...attempt, failure: message }); }
    catch (error) { console.error("保存更新核验失败信息失败：", error); }
  }
  return {
    attemptId: attempt.attemptId,
    targetVersion: attempt.targetVersion,
    targetHash: attempt.targetHash,
    currentVersion: local.version,
    currentHash: local.hash,
    message,
    downloadUrl: getDownloadPageUrl(),
  };
}

interface DesktopState {
  checkingUpdate: boolean;
  downloadingUpdate: boolean;
  applyingUpdate: boolean;
  updateHandoffComplete?: boolean;
  updateError: string;
  updateProgress?: updateSnapshot["updateProgress"];
  checkedSource?: string;
  lastSource?: string;
  release?: verifiedRelease;
}

export function isValidUpdateUrl(value: unknown): value is string {
  if (typeof value !== "string" || !value || value.length > 2048 || value.trim() !== value || !URL.canParse(value)) return false;
  const url = new URL(value);
  return (url.protocol === "http:" || url.protocol === "https:") && !url.username && !url.password && !url.search && !url.hash;
}

function configuredUrl(value: string | undefined) {
  const url = value?.trim();
  return isValidUpdateUrl(url) ? url : "";
}

const officialUpdateUrl = () => configuredUrl(process.env.CODA_DESKTOP_UPDATE_URL ?? process.env.codaUpdateUrl);
const githubUpdateUrl = () => configuredUrl(process.env.CODA_DESKTOP_UPDATE_GITHUB_URL ?? process.env.codaUpdateGithubUrl);

// GitHub 备源配置时指向其发布页，否则回退到官网下载区。
function getDownloadPageUrl() {
  return githubUpdateUrl().replace(/\/releases\/latest\/download\/?$/, "/releases/latest") || "https://codabot.app/#download";
}

// key 标识用户所选的更新源；urls 为按顺序尝试的目录，只有“自动选择”会有多个。
function getUpdateSource(): { key: string; urls: string[] } {
  const settings = conf.get("settings", {});
  const official = officialUpdateUrl();
  const github = githubUpdateUrl();
  if (settings.desktopUpdateSource === "custom" && isValidUpdateUrl(settings.desktopUpdateCustomUrl)) {
    return { key: `custom:${settings.desktopUpdateCustomUrl}`, urls: [settings.desktopUpdateCustomUrl] };
  }
  if (settings.desktopUpdateSource === "official") return { key: "official", urls: official ? [official] : [] };
  if (settings.desktopUpdateSource === "github") return { key: "github", urls: github ? [github] : [] };
  return { key: "auto", urls: [...new Set([official, github].filter(Boolean))] };
}

// 工作台包只发布到主源与自定义源；GitHub 备源只同步安装包，不含工作台。
export function getWorkbenchSourceUrls() {
  const github = githubUpdateUrl();
  return getUpdateSource().urls.filter(url => url !== github);
}

function sourceError(url: string, error: unknown) {
  return `${new URL(url).host}：${error instanceof Error ? error.message : String(error)}`;
}

async function withUpdateSource<T>(updater: DesktopRuntime["updater"], updateBaseUrl: string, run: () => Promise<T>) {
  // Tauri 管道从安装信息读取更新源，只在本次互斥操作期间覆盖地址。
  const info = await updater.getLocalInfo();
  const baseUrl = info.baseUrl;
  info.baseUrl = updateBaseUrl;
  try {
    return await run();
  } finally {
    info.baseUrl = baseUrl;
  }
}

async function assertUpdateVersion(updater: DesktopRuntime["updater"], state: DesktopState) {
  const version = updater.updateInfo()?.version;
  if (!version) return;
  const local = await updater.getLocalInfo();
  if (compareVersions(version, local.version) >= 0) return;
  state.checkedSource = undefined;
  throw Object.assign(new Error(`更新源版本 ${version} 早于当前版本 ${local.version}，已阻止降级`), { status: 409 });
}

// Rust 检查清单后，由 HTTP 层再次核对目标版本的签名。
async function checkSource(updater: DesktopRuntime["updater"], state: DesktopState, url: string) {
  const result = await withUpdateSource(updater, url, () => updater.checkForUpdate());
  if (result.error) throw Object.assign(new Error(result.error), { status: 503 });
  await assertUpdateVersion(updater, state);
  const update = updater.updateInfo();
  if (update?.error) throw Object.assign(new Error(update.error), { status: 503 });
  return update?.updateAvailable ? fetchVerifiedRelease(url, await updater.getLocalInfo(), update) : undefined;
}

// 核对已下载的待安装包与签名中的 tarSha256；不一致时检查结果失效，需重新检查。
async function verifyPreparedRelease(updater: DesktopRuntime["updater"], state: DesktopState, release: verifiedRelease) {
  const update = updater.updateInfo();
  if (update?.version !== release.version || update.hash !== release.hash) {
    throw Object.assign(new Error("更新包与已验证的签名不一致，请重新检查更新。"), { status: 409 });
  }
  try {
    await updater.verifyPrepared!(release.tarSha256);
  } catch (error) {
    state.checkedSource = undefined;
    throw error;
  }
}

const localFileErrorCodes = new Set(["ENOENT", "ENOTDIR", "EEXIST", "ENOTEMPTY", "EACCES", "EPERM", "EISDIR", "ENOSPC", "EROFS"]);
function isImmediateUpdateFailure(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  if (error instanceof TypeError || error instanceof ReferenceError || error instanceof SyntaxError || error instanceof RangeError) {
    return true;
  }
  const candidate = error as { status?: unknown; code?: unknown; localFailure?: unknown };
  if (candidate.localFailure === true) return true;
  if (typeof candidate.code === "string" && localFileErrorCodes.has(candidate.code)) return true;
  return false;
}

function buildAggregatedUpdateError(failures: { message: string; cause: unknown }[]) {
  const last = failures.at(-1)?.cause;
  const statuses = failures
    .map(item => (item.cause as { status?: number } | undefined)?.status)
    .filter((value): value is number => typeof value === "number");
  if (statuses.length === 0) {
    return last instanceof Error ? last : new Error(failures.map(item => item.message).join("；"));
  }
  const status = statuses.length > 0 && statuses.every(code => code === 400)
    ? 400
    : statuses.includes(409)
      ? 409
      : statuses.includes(502)
        ? 502
        : 503;
  const representativeCause = failures.find(item => (item.cause as { status?: number } | undefined)?.status === status)?.cause ?? last;
  const code = (representativeCause as { code?: unknown } | undefined)?.code;
  const message = status >= 500
    ? "服务暂时不可用，请稍后再试"
    : failures.map(item => item.message).join("；");
  return Object.assign(
    new Error(message, representativeCause !== undefined ? { cause: representativeCause } : undefined),
    { status, ...(typeof code === "string" ? { code } : {}) },
  );
}

function getDesktopState(req: Request): DesktopState {
  return req.app.locals.desktopState ??= { checkingUpdate: false, downloadingUpdate: false, applyingUpdate: false, updateError: "" };
}

export function getDesktopRuntime(req: Request): DesktopRuntime {
  return req.app.locals.desktop;
}

export async function getDesktopUpdate(req: Request): Promise<updateSnapshot> {
  const { updater } = getDesktopRuntime(req);
  const state = getDesktopState(req);
  const local = await updater.getLocalInfo();
  const { version, channel, hash } = local;
  // ACT: 首次检查前没有更新状态。
  const update = updater.updateInfo();
  const source = getUpdateSource();
  const validUpdate = state.checkedSource === source.key;
  const canUpdate = !updater.manualUpdate
    && typeof updater.downloadUpdate === "function"
    && typeof updater.applyUpdate === "function"
    && typeof updater.verifyPrepared === "function";
  const manualUpdate = !canUpdate;
  const downloadUrl = manualUpdate ? updater.downloadUrl || getDownloadPageUrl() : undefined;
  const applyError = state.applyingUpdate && state.updateHandoffComplete ? update?.error : undefined;
  const installFailure = getInstallFailure(local, applyError);
  if (applyError) state.applyingUpdate = false;
  // ACT: 安装失败跨重启保留，不被切换更新源或普通联网错误覆盖。
  const error = installFailure?.message || (state.lastSource === source.key ? state.updateError || (validUpdate ? update?.error || "" : "") : "");
  return {
    version, channel, hash,
    latestVersion: validUpdate ? update?.version || "" : "",
    latestHash: validUpdate ? update?.hash || "" : "",
    error,
    installFailure,
    updateAvailable: !installFailure && validUpdate && (update?.updateAvailable ?? false),
    updateReady: !installFailure && canUpdate && validUpdate && (update?.updateReady ?? false),
    updating: state.downloadingUpdate || state.applyingUpdate,
    canUpdate,
    manualUpdate,
    ...(downloadUrl ? { downloadUrl } : {}),
    updateProgress: state.downloadingUpdate && validUpdate ? state.updateProgress : undefined,
  };
}

export async function checkDesktopUpdate(req: Request, silent = false): Promise<void> {
  const { updater } = getDesktopRuntime(req);
  const state = getDesktopState(req);
  if (state.checkingUpdate || state.downloadingUpdate || state.applyingUpdate)
    throw Object.assign(new Error("更新操作正在执行，请稍后再试。"), { status: 409 });
  state.checkingUpdate = true;
  if (!silent) state.updateError = "";
  const source = getUpdateSource();
  state.checkedSource = undefined;
  state.release = undefined;
  state.lastSource = source.key;
  try {
    if (!source.urls.length) throw new Error("此客户端未配置所选更新源，请切换更新源或下载完整安装包。");
    const errors: string[] = [];
    // ACT: 自动选择按主源、GitHub 顺序取第一个可用的源，不比较各源版本高低。
    for (const url of source.urls) {
      try {
        state.release = await checkSource(updater, state, url);
        state.checkedSource = source.key;
        state.updateError = "";
        return;
      } catch (error) {
        errors.push(source.urls.length > 1 ? sourceError(url, error) : error instanceof Error ? error.message : String(error));
      }
    }
    if (!silent) state.updateError = errors.join("；");
  } catch (error) {
    if (!silent) state.updateError = error instanceof Error ? error.message : String(error);
  } finally {
    state.checkingUpdate = false;
  }
}

export async function downloadDesktopUpdate(req: Request): Promise<void> {
  const { updater } = getDesktopRuntime(req);
  const state = getDesktopState(req);
  if (updater.manualUpdate || !updater.downloadUpdate || !updater.applyUpdate || !updater.verifyPrepared)
    throw Object.assign(new Error("当前客户端不支持应用内更新，请下载安装包。"), { status: 400 });
  if (state.checkingUpdate || state.downloadingUpdate || state.applyingUpdate)
    throw Object.assign(new Error("更新操作正在执行，请稍后再试。"), { status: 409 });
  const source = getUpdateSource();
  if (state.checkedSource !== source.key)
    throw Object.assign(new Error("更新源已切换，请重新检查更新。"), { status: 400 });
  const target = state.release;
  if (!updater.updateInfo()?.updateAvailable || !target)
    throw Object.assign(new Error("请先检查并确认有可用更新。"), { status: 400 });
  state.downloadingUpdate = true;
  state.updateError = "";
  state.updateProgress = { phase: "downloading", received: 0 };
  try {
    updater.onStatusChange?.(entry => {
      if (entry.status === "download-progress") {
        const received = entry.details?.bytesDownloaded;
        const total = entry.details?.totalBytes;
        state.updateProgress = {
          phase: "downloading",
          received: typeof received === "number" && Number.isSafeInteger(received) && received >= 0 ? received : 0,
          total: typeof total === "number" && Number.isSafeInteger(total) && total > 0 ? total : undefined,
        };
      } else if (["downloading-patch", "downloading-full-bundle"].includes(entry.status)) {
        state.updateProgress = { phase: "downloading", received: 0 };
      } else if (["applying-patch", "decompressing"].includes(entry.status)) {
        state.updateProgress = { ...state.updateProgress, phase: "preparing", received: state.updateProgress?.received ?? 0 };
      }
    });
    // 换源时重新核对整份签名目标，再从同一个源下载。
    const urls = [target.baseUrl, ...source.urls.filter(url => url !== target.baseUrl)];
    const failures: { message: string; cause: unknown }[] = [];
    for (const url of urls) {
      try {
        if (url !== target.baseUrl) {
          const release = await checkSource(updater, state, url);
          if (release?.version !== target.version || release.hash !== target.hash || release.tarSha256 !== target.tarSha256) {
            throw Object.assign(new Error("该源的更新与已检查的版本不一致"), { status: 409 });
          }
          state.release = release;
        }
        await withUpdateSource(updater, url, () => updater.downloadUpdate!());
        const update = updater.updateInfo();
        if (update?.error || !update?.updateReady) {
          throw Object.assign(new Error(update?.error || "更新包尚未准备完成，请重试。"), { status: 503 });
        }
        await assertUpdateVersion(updater, state);
        await verifyPreparedRelease(updater, state, state.release!);
        state.checkedSource = source.key;
        return;
      } catch (error) {
        if (isImmediateUpdateFailure(error)) {
          state.checkedSource = undefined;
          state.updateError = error instanceof Error ? error.message : String(error);
          throw error;
        }
        failures.push({
          message: urls.length > 1 ? sourceError(url, error) : error instanceof Error ? error.message : String(error),
          cause: error,
        });
      }
    }
    // 尝试过其他源后，宿主记录的目标可能已经改变。
    state.checkedSource = undefined;
    state.updateError = failures.map(item => item.message).join("；");
    throw buildAggregatedUpdateError(failures);
  } catch (error) {
    if (!state.updateError) state.updateError = error instanceof Error ? error.message : String(error);
    throw error;
  } finally {
    state.downloadingUpdate = false;
    state.updateProgress = undefined;
    updater.onStatusChange?.(null);
  }
}

export async function applyDesktopUpdate(req: Request): Promise<void> {
  const { updater } = getDesktopRuntime(req);
  const state = getDesktopState(req);
  if (updater.manualUpdate || !updater.downloadUpdate || !updater.applyUpdate || !updater.verifyPrepared)
    throw Object.assign(new Error("当前客户端不支持应用内更新，请下载安装包。"), { status: 400 });
  if (state.checkingUpdate || state.downloadingUpdate || state.applyingUpdate)
    throw Object.assign(new Error("更新操作正在执行，请稍后再试。"), { status: 409 });
  const source = getUpdateSource();
  if (state.checkedSource !== source.key)
    throw Object.assign(new Error("更新源已切换，请重新检查更新。"), { status: 400 });
  const release = state.release;
  if (!updater.updateInfo()?.updateReady || !release)
    throw Object.assign(new Error("请先下载更新。"), { status: 400 });
  state.applyingUpdate = true;
  state.updateHandoffComplete = false;
  state.updateError = "";
  let attempt: desktopUpdateAttempt | undefined;
  try {
    await assertUpdateVersion(updater, state);
    // 安装前重新核对：待安装包可能来自上次运行时的下载。
    await verifyPreparedRelease(updater, state, release);
    const local = await updater.getLocalInfo();
    const target = updater.updateInfo();
    if (!target?.version || !target.hash) {
      throw Object.assign(new Error("更新包缺少目标版本或构建号，请重新下载。"), { status: 409 });
    }
    attempt = { attemptId: crypto.randomUUID(), runtimeId: updateRuntimeId, channel: local.channel, targetVersion: target.version, targetHash: target.hash };
    // 交接后宿主会退出，必须先在应用目录外记录安装目标。
    conf.set("desktopUpdateAttempt", attempt);
    await withUpdateSource(updater, release.baseUrl, () => updater.applyUpdate!());
    const error = updater.updateInfo()?.error;
    if (error) throw Object.assign(new Error(error), { status: 409 });
    state.updateHandoffComplete = true;
    // ACT: 成功后宿主即将退出，保持互斥直到进程结束。
  } catch (error) {
    state.updateError = error instanceof Error ? error.message : String(error);
    // 交接未完成或用户取消时没有发生重启，不留下虚假的重启失败记录。
    if (attempt) {
      cancelledUpdateAttempt = attempt.attemptId;
      // ACT: 短暂写锁仅重试一次，后续查询可补清理；退出前仍不可写时无法跨进程确认取消。
      for (let retry = 0; retry < 2; retry++) {
        try {
          if (conf.get("desktopUpdateAttempt")?.attemptId === attempt.attemptId) conf.delete("desktopUpdateAttempt");
          break;
        } catch (cleanupError) {
          if (retry === 0) await Bun.sleep(100);
          else console.error("清理已取消更新核验记录失败：", cleanupError);
        }
      }
    }
    state.applyingUpdate = false;
    throw error;
  }
}

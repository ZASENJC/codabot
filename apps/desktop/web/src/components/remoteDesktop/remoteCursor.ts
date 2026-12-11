import type { CursorIncomingMessage } from "./remoteDesktopApi";

export interface RemoteCursorElements {
  stage: () => HTMLElement | null;
  video: () => HTMLVideoElement | null;
  clip: () => HTMLElement | null;
  image: () => HTMLImageElement | null;
}

export interface RemoteCursor {
  handleMessage(raw: string): void;
  setActive(active: boolean): void;
  setLocalPositionNormalized(normX: number, normY: number): void;
  clearLocalPositionHold(): void;
  hasVisibleShape(): boolean;
  scheduleRender(): void;
  reset(): void;
}

export interface RemoteCursorOptions {
  onRenderStateChange?: (rendered: boolean) => void;
  getLocalPositionHoldMs?: () => number;
}

interface CachedShape {
  url: string;
  width: number;
  height: number;
  hotX: number;
  hotY: number;
}

interface CursorState {
  visible: boolean;
  x: number;
  y: number;
  shapeId: string | null;
}

const maxCursorSide = 256;
const maxCursorPngBytes = 64 * 1024;
// 与宿主机 `cursor.rs` 的 `viewerShapeCacheCapacity` 一致：宿主机按同一容量、同一淘汰顺序镜像已发形状，
// 被这里淘汰的形状再次出现时宿主机会重发。改动须两端同步（设计 §10.2.2）。
const maxCachedShapes = 64;
const cursorIdPattern = /^[0-9a-f]{32}$/;

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isValidCursorId(value: unknown): value is string {
  return typeof value === "string" && cursorIdPattern.test(value);
}

function decodeBase64Png(pngBase64: string): Uint8Array<ArrayBuffer> | null {
  let binary: string;
  try {
    binary = atob(pngBase64);
  } catch {
    return null;
  }
  if (binary.length === 0 || binary.length > maxCursorPngBytes) {
    return null;
  }
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index) & 0xff;
  }
  if (bytes.byteLength === 0 || bytes.byteLength > maxCursorPngBytes) {
    return null;
  }
  return bytes;
}

function parseInboundMessage(raw: string): CursorIncomingMessage | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!isPlainRecord(parsed) || typeof parsed.type !== "string") {
    return null;
  }

  if (parsed.type === "shape") {
    const { id, width, height, hotX, hotY, png } = parsed;
    if (!isValidCursorId(id)) return null;
    if (typeof width !== "number" || !Number.isInteger(width) || width < 1 || width > maxCursorSide) return null;
    if (typeof height !== "number" || !Number.isInteger(height) || height < 1 || height > maxCursorSide) return null;
    if (typeof hotX !== "number" || !Number.isInteger(hotX) || hotX < 0 || hotX >= width) return null;
    if (typeof hotY !== "number" || !Number.isInteger(hotY) || hotY < 0 || hotY >= height) return null;
    if (typeof png !== "string" || png.length === 0) return null;
    return { type: "shape", id, width, height, hotX, hotY, png };
  }

  if (parsed.type === "state") {
    const { visible, x, y, shapeId } = parsed;
    if (typeof visible !== "boolean") return null;
    if (typeof x !== "number" || !Number.isFinite(x)) return null;
    if (typeof y !== "number" || !Number.isFinite(y)) return null;
    if (shapeId !== null && !isValidCursorId(shapeId)) return null;
    return { type: "state", visible, x, y, shapeId };
  }

  return null;
}

export function createRemoteCursor(
  elements: RemoteCursorElements,
  options?: RemoteCursorOptions,
): RemoteCursor {
  const shapeCache = new Map<string, CachedShape>();
  let active = false;
  let renderedVisible = false;
  let latestState: CursorState | null = null;
  let rafId: number | null = null;
  let currentImageSrc = "";
  let localOverrideX: number | null = null;
  let localOverrideY: number | null = null;
  let localOverrideUntil = 0;
  let lastHostX: number | null = null;
  let lastHostY: number | null = null;
  let reconcileTimer: ReturnType<typeof setTimeout> | null = null;

  function clearReconcileTimer() {
    if (reconcileTimer !== null) {
      clearTimeout(reconcileTimer);
      reconcileTimer = null;
    }
  }

  function resetHoldFields() {
    clearReconcileTimer();
    localOverrideX = null;
    localOverrideY = null;
    localOverrideUntil = 0;
  }

  function clearLocalPositionHold() {
    const hadHold = localOverrideX !== null || localOverrideY !== null;
    resetHoldFields();
    if (hadHold && active && latestState && lastHostX !== null && lastHostY !== null) {
      latestState.x = lastHostX;
      latestState.y = lastHostY;
      scheduleRender();
    }
  }

  function setRenderedVisible(nextVisible: boolean) {
    if (renderedVisible === nextVisible) return;
    renderedVisible = nextVisible;
    options?.onRenderStateChange?.(nextVisible);
  }

  function cancelScheduledRender() {
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
  }

  function hideClip() {
    const clip = elements.clip();
    if (clip) {
      clip.hidden = true;
    }
    setRenderedVisible(false);
  }

  function clearImageSrcIfMatches(url: string) {
    if (currentImageSrc !== url) return;
    currentImageSrc = "";
    const image = elements.image();
    if (image) {
      image.removeAttribute("src");
    }
  }

  function renderNow() {
    const stage = elements.stage();
    const video = elements.video();
    const clip = elements.clip();
    const image = elements.image();
    if (!stage || !video || !clip || !image) {
      hideClip();
      return;
    }
    if (!active || !latestState || !latestState.visible || !latestState.shapeId) {
      clip.hidden = true;
      setRenderedVisible(false);
      return;
    }
    const shape = shapeCache.get(latestState.shapeId);
    if (!shape) {
      clip.hidden = true;
      setRenderedVisible(false);
      return;
    }
    if (video.videoWidth <= 0 || video.videoHeight <= 0) {
      clip.hidden = true;
      setRenderedVisible(false);
      return;
    }

    const vr = video.getBoundingClientRect();
    const sr = stage.getBoundingClientRect();
    const s = Math.min(vr.width / video.videoWidth, vr.height / video.videoHeight);
    if (!Number.isFinite(s) || s <= 0) {
      clip.hidden = true;
      setRenderedVisible(false);
      return;
    }

    const contentW = video.videoWidth * s;
    const contentH = video.videoHeight * s;
    const left = vr.left - sr.left - stage.clientLeft + stage.scrollLeft + (vr.width - contentW) / 2;
    const top = vr.top - sr.top - stage.clientTop + stage.scrollTop + (vr.height - contentH) / 2;

    clip.style.left = `${left}px`;
    clip.style.top = `${top}px`;
    clip.style.width = `${contentW}px`;
    clip.style.height = `${contentH}px`;

    if (currentImageSrc !== shape.url) {
      image.src = shape.url;
      currentImageSrc = shape.url;
    }
    image.style.width = `${shape.width * s}px`;
    image.style.height = `${shape.height * s}px`;
    image.style.transform = `translate(${(latestState.x - shape.hotX) * s}px, ${(latestState.y - shape.hotY) * s}px)`;
    clip.hidden = false;
    setRenderedVisible(true);
  }

  function scheduleRender() {
    if (rafId !== null) return;
    rafId = requestAnimationFrame(() => {
      rafId = null;
      renderNow();
    });
  }

  function handleMessage(raw: string) {
    const message = parseInboundMessage(raw);
    if (!message) return;

    if (message.type === "shape") {
      if (shapeCache.has(message.id)) return;
      const bytes = decodeBase64Png(message.png);
      if (!bytes) return;
      const blob = new Blob([bytes], { type: "image/png" });
      const url = URL.createObjectURL(blob);

      while (shapeCache.size >= maxCachedShapes) {
        const oldest = shapeCache.entries().next();
        if (oldest.done) break;
        const [oldId, oldShape] = oldest.value;
        shapeCache.delete(oldId);
        URL.revokeObjectURL(oldShape.url);
        clearImageSrcIfMatches(oldShape.url);
      }

      shapeCache.set(message.id, {
        url,
        width: message.width,
        height: message.height,
        hotX: message.hotX,
        hotY: message.hotY,
      });

      if (latestState?.shapeId === message.id) {
        scheduleRender();
      }
      return;
    }

    lastHostX = message.x;
    lastHostY = message.y;
    const holdActive =
      (options?.getLocalPositionHoldMs?.() ?? 0) > 0 &&
      localOverrideX !== null &&
      localOverrideY !== null &&
      performance.now() < localOverrideUntil;

    latestState = {
      visible: message.visible,
      x: holdActive && localOverrideX !== null ? localOverrideX : message.x,
      y: holdActive && localOverrideY !== null ? localOverrideY : message.y,
      shapeId: message.shapeId,
    };
    if (!holdActive) {
      resetHoldFields();
    }
    scheduleRender();
  }

  function setActive(nextActive: boolean) {
    if (active === nextActive) return;
    active = nextActive;
    if (!active) {
      resetHoldFields();
      cancelScheduledRender();
      hideClip();
    } else {
      scheduleRender();
    }
  }

  function setLocalPositionNormalized(normX: number, normY: number) {
    if (!active || !latestState || !latestState.visible || !latestState.shapeId) return;
    if (!shapeCache.has(latestState.shapeId)) return;
    const video = elements.video();
    if (!video || video.videoWidth <= 0 || video.videoHeight <= 0) return;
    if (!Number.isFinite(normX) || !Number.isFinite(normY)) return;
    const cx = Math.min(1, Math.max(0, normX));
    const cy = Math.min(1, Math.max(0, normY));
    const nextX = cx * Math.max(1, video.videoWidth - 1);
    const nextY = cy * Math.max(1, video.videoHeight - 1);
    latestState.x = nextX;
    latestState.y = nextY;

    const holdMs = Math.max(0, options?.getLocalPositionHoldMs?.() ?? 0);
    if (holdMs > 0) {
      localOverrideX = nextX;
      localOverrideY = nextY;
      localOverrideUntil = performance.now() + holdMs;
      clearReconcileTimer();
      reconcileTimer = setTimeout(() => {
        reconcileTimer = null;
        if (!active || performance.now() < localOverrideUntil) return;
        localOverrideX = null;
        localOverrideY = null;
        localOverrideUntil = 0;
        if (latestState && lastHostX !== null && lastHostY !== null) {
          latestState.x = lastHostX;
          latestState.y = lastHostY;
          scheduleRender();
        }
      }, holdMs + 16);
    } else {
      resetHoldFields();
    }

    scheduleRender();
  }

  function hasVisibleShape(): boolean {
    return renderedVisible;
  }

  function reset() {
    resetHoldFields();
    lastHostX = null;
    lastHostY = null;
    cancelScheduledRender();
    active = false;
    latestState = null;
    for (const shape of shapeCache.values()) {
      URL.revokeObjectURL(shape.url);
    }
    shapeCache.clear();
    currentImageSrc = "";
    const image = elements.image();
    if (image) {
      image.removeAttribute("src");
    }
    hideClip();
  }

  return {
    handleMessage,
    setActive,
    setLocalPositionNormalized,
    clearLocalPositionHold,
    hasVisibleShape,
    scheduleRender,
    reset,
  };
}

import type { InputOutgoingMessage, MouseButtonName, PointerOutgoingMessage } from "./remoteDesktopApi";

const maxTextChunkChars = 256;

export interface RemoteInputOptions {
  stage: () => HTMLElement | null;
  video: () => HTMLVideoElement | null;
  sendInput: (message: InputOutgoingMessage) => boolean;
  sendPointer: (message: PointerOutgoingMessage) => boolean;
  onLocalPointerMove?: (x: number, y: number) => void;
  shouldIgnoreKeyTarget?: (target: EventTarget | null) => boolean;
}

export interface RemoteInputController {
  setEnabled(enabled: boolean): void;
  sendReleaseAll(): void;
  sendText(text: string): boolean;
  sendKeyCombo(codes: string[]): boolean;
  dispose(): void;
}

function mapDomButton(button: number): MouseButtonName | null {
  if (button === 0) return "left";
  if (button === 1) return "middle";
  if (button === 2) return "right";
  if (button === 3) return "back";
  if (button === 4) return "forward";
  return null;
}

function buttonBitMask(button: MouseButtonName): number {
  if (button === "left") return 1;
  if (button === "right") return 2;
  if (button === "middle") return 4;
  if (button === "back") return 8;
  return 16;
}

export function createRemoteInput(options: RemoteInputOptions): RemoteInputController {
  let enabled = false;
  let attachedStage: HTMLElement | null = null;
  let rafMoveId: number | null = null;
  let pendingMove: { x: number; y: number } | null = null;
  let lastNormalizedPos: { x: number; y: number } | null = null;
  const pressedButtons = new Set<MouseButtonName>();
  const pressedKeys = new Set<string>();

  function cancelPendingMove() {
    if (rafMoveId !== null) {
      cancelAnimationFrame(rafMoveId);
      rafMoveId = null;
    }
    pendingMove = null;
  }

  function mapClientToNormalized(
    clientX: number,
    clientY: number,
    clampToEdge = false,
  ): { x: number; y: number } | null {
    const video = options.video();
    if (!video || video.videoWidth <= 0 || video.videoHeight <= 0) {
      return null;
    }
    const vr = video.getBoundingClientRect();
    const s = Math.min(vr.width / video.videoWidth, vr.height / video.videoHeight);
    if (!Number.isFinite(s) || s <= 0) {
      return null;
    }
    const contentW = video.videoWidth * s;
    const contentH = video.videoHeight * s;
    const contentLeft = vr.left + (vr.width - contentW) / 2;
    const contentTop = vr.top + (vr.height - contentH) / 2;
    const rawX = (clientX - contentLeft) / contentW;
    const rawY = (clientY - contentTop) / contentH;

    if (!Number.isFinite(rawX) || !Number.isFinite(rawY)) {
      return null;
    }
    if (!clampToEdge && (rawX < 0 || rawX > 1 || rawY < 0 || rawY > 1)) {
      return null;
    }
    const x = Math.min(1, Math.max(0, rawX));
    const y = Math.min(1, Math.max(0, rawY));
    return { x, y };
  }

  function schedulePointerMove(x: number, y: number) {
    pendingMove = { x, y };
    if (rafMoveId !== null) return;
    rafMoveId = requestAnimationFrame(() => {
      rafMoveId = null;
      const move = pendingMove;
      pendingMove = null;
      if (!move || !enabled) return;
      options.sendPointer({ type: "move", x: move.x, y: move.y });
    });
  }

  function sendReleaseAll() {
    cancelPendingMove();
    pressedButtons.clear();
    pressedKeys.clear();
    options.sendInput({ type: "releaseAll" });
  }

  function reconcileButtonsFromMask(buttonsMask: number, pt: { x: number; y: number }) {
    if (pressedButtons.size === 0) return;
    for (const button of Array.from(pressedButtons)) {
      if ((buttonsMask & buttonBitMask(button)) === 0) {
        pressedButtons.delete(button);
        options.sendInput({ type: "mouseButton", button, pressed: false, x: pt.x, y: pt.y });
      }
    }
  }

  function onPointerMove(e: PointerEvent) {
    if (!enabled || !e.isPrimary) return;
    if (e.pointerType === "touch" && pressedButtons.size === 0) return;
    const pt = mapClientToNormalized(e.clientX, e.clientY, pressedButtons.size > 0);
    if (!pt) return;
    if (e.pointerType !== "touch" && typeof e.buttons === "number") {
      reconcileButtonsFromMask(e.buttons, pt);
    }
    lastNormalizedPos = pt;
    options.onLocalPointerMove?.(pt.x, pt.y);
    schedulePointerMove(pt.x, pt.y);
  }

  function onPointerDown(e: PointerEvent) {
    if (!enabled || !e.isPrimary) return;
    const button = mapDomButton(e.button);
    if (!button) return;
    const pt = mapClientToNormalized(e.clientX, e.clientY, false);
    if (!pt) return;

    e.preventDefault();
    attachedStage?.focus({ preventScroll: true });
    try {
      attachedStage?.setPointerCapture(e.pointerId);
    } catch {
      // 忽略部分环境或合成事件对 pointer capture 的限制
    }

    cancelPendingMove();
    lastNormalizedPos = pt;
    options.onLocalPointerMove?.(pt.x, pt.y);
    pressedButtons.add(button);
    options.sendInput({ type: "mouseButton", button, pressed: true, x: pt.x, y: pt.y });
  }

  function onPointerUp(e: PointerEvent) {
    if (!enabled || !e.isPrimary) return;
    const button = mapDomButton(e.button);
    if (!button || !pressedButtons.has(button)) return;

    e.preventDefault();
    cancelPendingMove();
    const pt = mapClientToNormalized(e.clientX, e.clientY, true) ?? lastNormalizedPos ?? { x: 0.5, y: 0.5 };
    lastNormalizedPos = pt;
    pressedButtons.delete(button);
    options.sendInput({ type: "mouseButton", button, pressed: false, x: pt.x, y: pt.y });
    if (e.pointerType !== "touch" && typeof e.buttons === "number") {
      reconcileButtonsFromMask(e.buttons, pt);
    }

    if (pressedButtons.size === 0) {
      try {
        if (attachedStage?.hasPointerCapture?.(e.pointerId)) {
          attachedStage.releasePointerCapture(e.pointerId);
        }
      } catch {
        // 忽略释放异常
      }
    }
  }

  function onLostPointerCapture(e: PointerEvent) {
    if (!enabled || !e.isPrimary || pressedButtons.size === 0) return;
    cancelPendingMove();
    const pt = lastNormalizedPos ?? { x: 0.5, y: 0.5 };
    for (const button of Array.from(pressedButtons)) {
      pressedButtons.delete(button);
      options.sendInput({ type: "mouseButton", button, pressed: false, x: pt.x, y: pt.y });
    }
  }

  function onPointerCancel(e: PointerEvent) {
    if (!enabled || !e.isPrimary) return;
    try {
      if (attachedStage?.hasPointerCapture?.(e.pointerId)) {
        attachedStage.releasePointerCapture(e.pointerId);
      }
    } catch {
      // 忽略释放异常
    }
    sendReleaseAll();
  }

  function onContextMenu(e: MouseEvent) {
    if (!enabled) return;
    if (mapClientToNormalized(e.clientX, e.clientY, false)) {
      e.preventDefault();
    }
  }

  function onWheel(e: WheelEvent) {
    if (!enabled) return;
    const pt = mapClientToNormalized(e.clientX, e.clientY, false);
    if (!pt) return;

    e.preventDefault();
    cancelPendingMove();
    const scale = e.deltaMode === WheelEvent.DOM_DELTA_LINE
      ? 33
      : e.deltaMode === WheelEvent.DOM_DELTA_PAGE
        ? 400
        : 1;
    const deltaX = e.deltaX * scale;
    const deltaY = e.deltaY * scale;
    if (!Number.isFinite(deltaX) || !Number.isFinite(deltaY) || (deltaX === 0 && deltaY === 0)) {
      return;
    }
    lastNormalizedPos = pt;
    options.onLocalPointerMove?.(pt.x, pt.y);
    options.sendInput({ type: "wheel", deltaX, deltaY, x: pt.x, y: pt.y });
  }

  function onKeyEvent(e: KeyboardEvent) {
    if (!enabled) return;
    const pressed = e.type === "keydown";
    if (e.isComposing || e.keyCode === 229) {
      if (pressed || !e.code || !pressedKeys.has(e.code)) return;
    }
    // 按下后焦点可能转到工具栏或文本框，已发送的按键仍须配对释放。
    if (options.shouldIgnoreKeyTarget?.(e.target) && (pressed || !pressedKeys.has(e.code))) return;
    if (!e.code) return;

    e.preventDefault();
    e.stopPropagation();
    if (pressed) {
      if (e.repeat) return;
      pressedKeys.add(e.code);
    } else {
      pressedKeys.delete(e.code);
    }
    options.sendInput({ type: "key", code: e.code, pressed });
  }

  function onWindowBlur() {
    if (enabled) sendReleaseAll();
  }

  function onVisibilityChange() {
    if (document.hidden && enabled) sendReleaseAll();
  }

  function detachListeners() {
    if (attachedStage) {
      attachedStage.removeEventListener("pointermove", onPointerMove);
      attachedStage.removeEventListener("pointerdown", onPointerDown);
      attachedStage.removeEventListener("pointerup", onPointerUp);
      attachedStage.removeEventListener("pointercancel", onPointerCancel);
      attachedStage.removeEventListener("lostpointercapture", onLostPointerCapture);
      attachedStage.removeEventListener("contextmenu", onContextMenu);
      attachedStage.removeEventListener("wheel", onWheel);
      attachedStage = null;
    }
    window.removeEventListener("keydown", onKeyEvent, true);
    window.removeEventListener("keyup", onKeyEvent, true);
    window.removeEventListener("blur", onWindowBlur);
    document.removeEventListener("visibilitychange", onVisibilityChange);
  }

  function attachListeners() {
    const stage = options.stage();
    if (!stage) return;
    if (attachedStage === stage) return;
    detachListeners();
    attachedStage = stage;
    stage.addEventListener("pointermove", onPointerMove);
    stage.addEventListener("pointerdown", onPointerDown);
    stage.addEventListener("pointerup", onPointerUp);
    stage.addEventListener("pointercancel", onPointerCancel);
    stage.addEventListener("lostpointercapture", onLostPointerCapture);
    stage.addEventListener("contextmenu", onContextMenu);
    stage.addEventListener("wheel", onWheel, { passive: false });
    window.addEventListener("keydown", onKeyEvent, true);
    window.addEventListener("keyup", onKeyEvent, true);
    window.addEventListener("blur", onWindowBlur);
    document.addEventListener("visibilitychange", onVisibilityChange);
  }

  function setEnabled(nextEnabled: boolean) {
    if (enabled === nextEnabled) {
      if (nextEnabled) attachListeners();
      return;
    }
    enabled = nextEnabled;
    if (nextEnabled) {
      attachListeners();
    } else {
      detachListeners();
      sendReleaseAll();
    }
  }

  function sendText(text: string): boolean {
    if (!text) return false;
    const chars = Array.from(text);
    if (!chars.length) return false;
    let allSent = true;
    for (let i = 0; i < chars.length; i += maxTextChunkChars) {
      const chunk = chars.slice(i, i + maxTextChunkChars).join("");
      if (!options.sendInput({ type: "text", text: chunk })) {
        allSent = false;
      }
    }
    return allSent;
  }

  function sendKeyCombo(codes: string[]): boolean {
    if (!codes.length) return false;
    let ok = true;
    for (const code of codes) {
      if (!options.sendInput({ type: "key", code, pressed: true })) ok = false;
    }
    for (let i = codes.length - 1; i >= 0; i -= 1) {
      if (!options.sendInput({ type: "key", code: codes[i]!, pressed: false })) ok = false;
    }
    return ok;
  }

  function dispose() {
    if (enabled) {
      sendReleaseAll();
    }
    enabled = false;
    cancelPendingMove();
    detachListeners();
    lastNormalizedPos = null;
  }

  return {
    setEnabled,
    sendReleaseAll,
    sendText,
    sendKeyCombo,
    dispose,
  };
}

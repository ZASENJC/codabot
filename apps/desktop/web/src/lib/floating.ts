import { readonly, ref } from "vue";

export type FloatingPlacement =
  | "top"
  | "top-start"
  | "top-end"
  | "bottom"
  | "bottom-start"
  | "bottom-end"
  | "left"
  | "left-start"
  | "left-end"
  | "right"
  | "right-start"
  | "right-end";

export type FloatingAnchor = Element | { getBoundingClientRect: () => DOMRect };

type FloatingSide = "top" | "bottom" | "left" | "right";
type FloatingAlign = "center" | "start" | "end";

const baseOverlayZIndex = 2050;
const maxOverlayZIndex = 2098;
let nextOverlayZIndexValue = baseOverlayZIndex;
const activeOverlayZIndices: number[] = [];
const currentOverlayZIndexRef = ref(baseOverlayZIndex);

export const currentOverlayZIndex = readonly(currentOverlayZIndexRef);

export function nextOverlayZIndex(): number {
  const zIndex = Math.min(nextOverlayZIndexValue, maxOverlayZIndex);
  nextOverlayZIndexValue = Math.min(nextOverlayZIndexValue + 1, maxOverlayZIndex);
  currentOverlayZIndexRef.value = zIndex;
  return zIndex;
}

export function acquireOverlayZIndex(): { zIndex: number; release: () => void } {
  const zIndex = nextOverlayZIndex();
  activeOverlayZIndices.push(zIndex);
  let released = false;
  return {
    zIndex,
    release() {
      if (released) return;
      released = true;
      const index = activeOverlayZIndices.lastIndexOf(zIndex);
      if (index !== -1) activeOverlayZIndices.splice(index, 1);
      if (activeOverlayZIndices.length === 0) {
        nextOverlayZIndexValue = baseOverlayZIndex;
        currentOverlayZIndexRef.value = baseOverlayZIndex;
      } else {
        currentOverlayZIndexRef.value = activeOverlayZIndices[activeOverlayZIndices.length - 1]!;
      }
    },
  };
}

type EscEntry = { id: symbol; onEsc: () => void };
const escStack: EscEntry[] = [];

function isCollabModalTopmost(): boolean {
  if (typeof document === "undefined") return false;
  const collabModals = document.querySelectorAll<HTMLElement>(".collabModalBackdrop");
  const topCollab = collabModals[collabModals.length - 1];
  if (!topCollab) return false;
  const collabZ = Number.parseInt(window.getComputedStyle(topCollab).zIndex, 10) || 0;
  const hostOverlays = document.querySelectorAll<HTMLElement>(
    ".modalDialogOverlay, .mobileModelSplitOverlay, .dropdownMenuSurface, .popoverSurface, .selectPopper, .popConfirmSurface",
  );
  for (const overlay of hostOverlays) {
    if (window.getComputedStyle(overlay).display === "none") continue;
    const z = Number.parseInt(window.getComputedStyle(overlay).zIndex, 10) || 0;
    if (z > collabZ) return false;
    if (z === collabZ && (topCollab.compareDocumentPosition(overlay) & Node.DOCUMENT_POSITION_FOLLOWING)) return false;
  }
  return true;
}

function handleEscKeydown(event: KeyboardEvent) {
  if (event.key !== "Escape" || event.isComposing || !escStack.length) return;
  if (isCollabModalTopmost()) return;
  const top = escStack[escStack.length - 1];
  event.preventDefault();
  event.stopPropagation();
  top.onEsc();
}

export function registerEscDismiss(onEsc: () => void): () => void {
  const entry: EscEntry = { id: Symbol("escDismiss"), onEsc };
  if (escStack.length === 0 && typeof window !== "undefined") {
    window.addEventListener("keydown", handleEscKeydown, true);
  }
  escStack.push(entry);
  let active = true;
  return () => {
    if (!active) return;
    active = false;
    const index = escStack.findIndex(item => item.id === entry.id);
    if (index !== -1) escStack.splice(index, 1);
    if (escStack.length === 0 && typeof window !== "undefined") {
      window.removeEventListener("keydown", handleEscKeydown, true);
    }
  };
}

const oppositeSide: Record<FloatingSide, FloatingSide> = {
  top: "bottom",
  bottom: "top",
  left: "right",
  right: "left",
};

function parsePlacement(placement: FloatingPlacement): { side: FloatingSide; align: FloatingAlign } {
  const [side, align] = placement.split("-") as [FloatingSide, FloatingAlign | undefined];
  return { side, align: align ?? "center" };
}

function oppositePlacement(placement: FloatingPlacement): FloatingPlacement {
  const { side, align } = parsePlacement(placement);
  const flipped = oppositeSide[side];
  return align === "center" ? flipped : (`${flipped}-${align}` as FloatingPlacement);
}

function originForPlacement(placement: FloatingPlacement): string {
  const { side, align } = parsePlacement(placement);
  if (side === "top") return align === "start" ? "bottom left" : align === "end" ? "bottom right" : "bottom center";
  if (side === "bottom") return align === "start" ? "top left" : align === "end" ? "top right" : "top center";
  if (side === "left") return align === "start" ? "right top" : align === "end" ? "right bottom" : "right center";
  return align === "start" ? "left top" : align === "end" ? "left bottom" : "left center";
}

function rawCoords(
  anchorRect: DOMRect,
  width: number,
  height: number,
  placement: FloatingPlacement,
  offset: number,
): { top: number; left: number } {
  const { side, align } = parsePlacement(placement);
  if (side === "top" || side === "bottom") {
    const top = side === "top" ? anchorRect.top - height - offset : anchorRect.bottom + offset;
    const left =
      align === "start"
        ? anchorRect.left
        : align === "end"
          ? anchorRect.right - width
          : anchorRect.left + (anchorRect.width - width) / 2;
    return { top, left };
  }
  const left = side === "left" ? anchorRect.left - width - offset : anchorRect.right + offset;
  const top =
    align === "start"
      ? anchorRect.top
      : align === "end"
        ? anchorRect.bottom - height
        : anchorRect.top + (anchorRect.height - height) / 2;
  return { top, left };
}

function mainAxisOverflow(
  coords: { top: number; left: number },
  width: number,
  height: number,
  placement: FloatingPlacement,
  viewportWidth: number,
  viewportHeight: number,
  viewportPadding: number,
): number {
  const { side } = parsePlacement(placement);
  if (side === "top") return Math.max(0, viewportPadding - coords.top);
  if (side === "bottom") return Math.max(0, coords.top + height - (viewportHeight - viewportPadding));
  if (side === "left") return Math.max(0, viewportPadding - coords.left);
  return Math.max(0, coords.left + width - (viewportWidth - viewportPadding));
}

function isActiveCssValue(value?: string): boolean {
  return Boolean(value && value !== "none");
}

function fixedContainingBlockOffset(floating: HTMLElement): { top: number; left: number } {
  if (typeof window === "undefined") return { top: 0, left: 0 };
  let current = floating.parentElement;
  while (current && current !== document.body && current !== document.documentElement) {
    const style = window.getComputedStyle(current);
    const hasTransform =
      isActiveCssValue(style.transform) ||
      isActiveCssValue(style.translate) ||
      isActiveCssValue(style.rotate) ||
      isActiveCssValue(style.scale) ||
      isActiveCssValue(style.perspective) ||
      isActiveCssValue(style.filter) ||
      isActiveCssValue(style.backdropFilter);
    const hasContain = /(?:paint|layout|strict|content)/.test(style.contain || "");
    const hasWillChange = /\b(?:transform|translate|rotate|scale|perspective|filter|backdrop-filter)\b/.test(style.willChange || "");
    if (hasTransform || hasContain || hasWillChange) {
      const rect = current.getBoundingClientRect();
      return {
        top: rect.top + current.clientTop,
        left: rect.left + current.clientLeft,
      };
    }
    current = current.parentElement;
  }
  return { top: 0, left: 0 };
}

export function computeFloatingPosition(
  anchor: FloatingAnchor,
  floating: HTMLElement,
  options?: {
    placement?: FloatingPlacement;
    fallbackPlacements?: FloatingPlacement[];
    offset?: number;
    viewportPadding?: number;
  },
): { top: number; left: number; placement: FloatingPlacement; transformOrigin: string } {
  const preferred = options?.placement ?? "top";
  const offset = options?.offset ?? 8;
  const viewportPadding = options?.viewportPadding ?? 12;
  const fallbacks = options?.fallbackPlacements ?? [oppositePlacement(preferred)];

  const anchorRect = anchor.getBoundingClientRect();
  const floatingRect = floating.getBoundingClientRect();
  const width = floating.offsetWidth || floatingRect.width;
  const height = floating.offsetHeight || floatingRect.height;
  const viewportWidth = typeof window !== "undefined" ? window.innerWidth : 0;
  const viewportHeight = typeof window !== "undefined" ? window.innerHeight : 0;

  const candidates: FloatingPlacement[] = [preferred, ...fallbacks.filter(item => item !== preferred)];
  let chosenPlacement = preferred;
  let chosenCoords = rawCoords(anchorRect, width, height, preferred, offset);
  let minOverflow = Number.POSITIVE_INFINITY;

  for (const candidate of candidates) {
    const coords = rawCoords(anchorRect, width, height, candidate, offset);
    const overflow = mainAxisOverflow(coords, width, height, candidate, viewportWidth, viewportHeight, viewportPadding);
    if (overflow === 0) {
      chosenPlacement = candidate;
      chosenCoords = coords;
      break;
    }
    if (overflow < minOverflow) {
      minOverflow = overflow;
      chosenPlacement = candidate;
      chosenCoords = coords;
    }
  }

  const maxLeft = Math.max(viewportPadding, viewportWidth - width - viewportPadding);
  const maxTop = Math.max(viewportPadding, viewportHeight - height - viewportPadding);
  const originOffset = fixedContainingBlockOffset(floating);
  const left = Math.round(Math.min(Math.max(chosenCoords.left, viewportPadding), maxLeft) - originOffset.left);
  const top = Math.round(Math.min(Math.max(chosenCoords.top, viewportPadding), maxTop) - originOffset.top);

  return {
    top,
    left,
    placement: chosenPlacement,
    transformOrigin: originForPlacement(chosenPlacement),
  };
}

export function observeFloating(anchor: FloatingAnchor, floating: HTMLElement, update: () => void): () => void {
  let stopped = false;
  let rafId = 0;

  const schedule = () => {
    if (stopped || rafId || typeof window === "undefined") return;
    rafId = window.requestAnimationFrame(() => {
      rafId = 0;
      if (!stopped) update();
    });
  };

  if (typeof window !== "undefined") {
    window.addEventListener("resize", schedule, { passive: true });
    window.addEventListener("scroll", schedule, { capture: true, passive: true });
  }

  let observer: ResizeObserver | undefined;
  if (typeof ResizeObserver !== "undefined") {
    observer = new ResizeObserver(schedule);
    observer.observe(floating);
    if (anchor instanceof Element) observer.observe(anchor);
  }

  return () => {
    stopped = true;
    if (rafId && typeof window !== "undefined") {
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    }
    if (typeof window !== "undefined") {
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
    }
    observer?.disconnect();
  };
}

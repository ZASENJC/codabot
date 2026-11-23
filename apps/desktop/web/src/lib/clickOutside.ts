import type { DirectiveBinding, ObjectDirective } from "vue";

export type ClickOutsideTarget = Element | null | undefined;
export type ClickOutsideArg = ClickOutsideTarget | ClickOutsideTarget[];
export type ClickOutsideHandler = (upEvent: PointerEvent, downEvent: PointerEvent) => void;

type ClickOutsideEntry = {
  handler: ClickOutsideHandler;
  excludes: Element[];
};

const entries = new Map<HTMLElement, ClickOutsideEntry>();
let downEvent: PointerEvent | undefined;
let downPath: EventTarget[] = [];

function normalizeExcludes(arg: unknown): Element[] {
  if (!arg) return [];
  const list = Array.isArray(arg) ? arg : [arg];
  const result: Element[] = [];
  for (const item of list) {
    if (item instanceof Element) result.push(item);
  }
  return result;
}

function isInside(node: Element, event: PointerEvent, path: EventTarget[]): boolean {
  if (path.includes(node)) return true;
  return event.target instanceof Node && node.contains(event.target);
}

function onPointerDown(event: PointerEvent) {
  downEvent = event;
  downPath = event.composedPath();
}

function onPointerCancel() {
  downEvent = undefined;
  downPath = [];
}

function onPointerUp(upEvent: PointerEvent) {
  const startEvent = downEvent;
  const startPath = downPath;
  downEvent = undefined;
  downPath = [];
  if (!startEvent) return;
  const upPath = upEvent.composedPath();
  for (const [el, entry] of [...entries]) {
    if (!el.isConnected) continue;
    const targets = [el, ...entry.excludes];
    const hitInside = targets.some(node => isInside(node, startEvent, startPath) || isInside(node, upEvent, upPath));
    if (!hitInside) entry.handler(upEvent, startEvent);
  }
}

function attachListeners() {
  if (typeof document === "undefined") return;
  document.addEventListener("pointerdown", onPointerDown, true);
  document.addEventListener("pointerup", onPointerUp, true);
  document.addEventListener("pointercancel", onPointerCancel, true);
}

function detachListeners() {
  if (typeof document === "undefined") return;
  document.removeEventListener("pointerdown", onPointerDown, true);
  document.removeEventListener("pointerup", onPointerUp, true);
  document.removeEventListener("pointercancel", onPointerCancel, true);
  downEvent = undefined;
  downPath = [];
}

function updateEntry(el: HTMLElement, binding: DirectiveBinding<ClickOutsideHandler>) {
  if (typeof binding.value !== "function") return;
  const wasEmpty = entries.size === 0;
  entries.set(el, {
    handler: binding.value,
    excludes: normalizeExcludes(binding.arg),
  });
  if (wasEmpty) attachListeners();
}

export const vClickOutside: ObjectDirective<HTMLElement, ClickOutsideHandler> = {
  mounted(el, binding) {
    updateEntry(el, binding);
  },
  updated(el, binding) {
    updateEntry(el, binding);
  },
  unmounted(el) {
    entries.delete(el);
    if (entries.size === 0) detachListeners();
  },
};

export default vClickOutside;

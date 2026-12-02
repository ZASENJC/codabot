import { onBeforeUnmount, ref, type Ref } from "vue";
import { canPickMember, createFolder, folderOf, folders, moveToFolder, nextFolderName, pickedMembers, saveDockOrder, selectedCards } from "./botState";

// 鼠标与触控笔拖动卡牌：拖到另一张牌中间合成新分组，拖到分组或分组成员上加入它，拖到牌两侧或牌间空隙调整排列顺序，从展开的分组拖到外面即移出；
// 新建页打开时，把单个 Coda 拖到上方即加为群聊成员。拖动一张已选中的牌时，所有选中的牌一起移动。
// ACT: 触屏不做拖动（会与卡牌栏横向滑动冲突），改用长按菜单里的「移到分组」；以后需要时可加长按后拖动。
export type CardDrag = { files: string[]; folder?: string; folderCard?: string };
// apply 返回操作后要展开的分组，不涉及分组时返回 undefined。
type DropTarget = { key: string; apply(drag: CardDrag): Promise<string | undefined> };
type Press = CardDrag & { pointerId: number; x: number; y: number; card: HTMLElement; ghost?: HTMLElement; offsetX: number; offsetY: number };

const startDistance = 6;
const edge = 56;
const reorderEdgeRatio = 0.28;

// 卡牌栏只有一个，拖动状态全局一份：新建页据此提示可以把牌拖进来。
export const draggingFiles = ref<string[]>([]);
export const draggingFolderId = ref<string>();
export const dropKey = ref<string>();

export function useCardDrag({
  scroller,
  getOrderKeys,
  onDrop,
}: {
  scroller: Ref<HTMLElement | undefined>;
  getOrderKeys: () => string[];
  onDrop(drag: CardDrag, target: DropTarget): Promise<void>;
}) {
  let current: Press | undefined;
  let target: DropTarget | undefined;
  let dragged = false;

  function press(event: PointerEvent, file: string, folder?: string) {
    if (event.button !== 0 || event.ctrlKey || event.pointerType === "touch" || current) return;
    const files = selectedCards.value.includes(file) ? selectedCards.value : [file];
    current = { files, folder, pointerId: event.pointerId, x: event.clientX, y: event.clientY, card: event.currentTarget as HTMLElement, offsetX: 0, offsetY: 0 };
    bindWindowListeners();
  }

  function pressFolder(event: PointerEvent, folderId: string) {
    if (event.button !== 0 || event.ctrlKey || event.pointerType === "touch" || current) return;
    current = { files: [], folderCard: folderId, pointerId: event.pointerId, x: event.clientX, y: event.clientY, card: event.currentTarget as HTMLElement, offsetX: 0, offsetY: 0 };
    bindWindowListeners();
  }

  function bindWindowListeners() {
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", escape, true);
  }

  function lift(state: Press) {
    const rect = state.card.getBoundingClientRect();
    const ghost = state.card.cloneNode(true) as HTMLElement;
    const rootStyle = getComputedStyle(document.documentElement);
    const transitionMaskZ = rootStyle.getPropertyValue("--uiZTransitionMask").trim() || "3000";
    ghost.classList.remove("active", "dropTarget", "dropBefore", "dropAfter", "dragging", "selected");
    ghost.removeAttribute("data-drop");
    ghost.setAttribute("aria-hidden", "true");
    if (state.files.length > 1) ghost.dataset.count = String(state.files.length);
    Object.assign(ghost.style, {
      position: "fixed", left: "0", top: "0", margin: "0", zIndex: transitionMaskZ, pointerEvents: "none", transition: "none",
      width: `${rect.width}px`, height: `${rect.height}px`, borderRadius: "var(--uiRadiusMd)", boxShadow: "var(--uiSurfaceRim), var(--uiShadowDialog)",
    });
    state.offsetX = state.x - rect.left;
    state.offsetY = state.y - rect.top;
    state.ghost = ghost;
    document.body.append(ghost);
    draggingFiles.value = state.files;
    draggingFolderId.value = state.folderCard;
  }

  function move(event: PointerEvent) {
    const state = current;
    if (!state || event.pointerId !== state.pointerId) return;
    if (!state.ghost) {
      if (Math.hypot(event.clientX - state.x, event.clientY - state.y) < startDistance) return;
      lift(state);
    }
    state.ghost!.style.transform = `translate(${event.clientX - state.offsetX}px, ${event.clientY - state.offsetY}px) rotate(-4deg) scale(1.06)`;
    target = hitTest(event.clientX, event.clientY, state, scroller.value, getOrderKeys);
    dropKey.value = target?.key;
    // 拖到卡牌栏两端时继续滚动。
    const area = scroller.value?.getBoundingClientRect();
    if (area && event.clientY > area.top) {
      if (event.clientX < area.left + edge) scroller.value!.scrollLeft -= 14;
      else if (event.clientX > area.right - edge) scroller.value!.scrollLeft += 14;
    }
  }

  async function release(event: PointerEvent) {
    const state = current;
    if (!state || event.pointerId !== state.pointerId) return;
    const chosen = target;
    finish(Boolean(chosen));
    if (!state.ghost) return;
    // 松手后浏览器会补发一次 click，忽略它。
    dragged = true;
    setTimeout(() => { dragged = false; }, 0);
    if (chosen) await onDrop(state, chosen);
  }

  function cancel() { finish(false); }
  function escape(event: KeyboardEvent) {
    if (event.key !== "Escape" || !current) return;
    event.stopPropagation();
    finish(false);
  }

  function finish(dropped: boolean) {
    const ghost = current?.ghost;
    if (ghost) {
      const transform = ghost.style.transform;
      const rootStyle = getComputedStyle(document.documentElement);
      const duration = Number.parseFloat(rootStyle.getPropertyValue("--uiDurationBase")) || 0;
      const easing = rootStyle.getPropertyValue("--uiEaseStandard").trim() || "ease-out";
      ghost.animate([{ opacity: 1, transform }, { opacity: 0, transform: `${transform} scale(${dropped ? 0.5 : 0.9})` }], { duration, easing, fill: "forwards" })
        .finished.finally(() => ghost.remove());
    }
    current = undefined;
    target = undefined;
    draggingFiles.value = [];
    draggingFolderId.value = undefined;
    dropKey.value = undefined;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", release);
    window.removeEventListener("pointercancel", cancel);
    window.removeEventListener("keydown", escape, true);
  }

  onBeforeUnmount(() => finish(false));
  return { press, pressFolder, draggingFiles, draggingFolderId, dropKey, wasDragging: () => dragged };
}

function orderMovingKeys(currentKeys: string[], rawMovingKeys: string[]) {
  const visualOrder: string[] = [];
  for (const key of currentKeys) {
    if (key.startsWith("folder:")) {
      const folderId = key.slice("folder:".length);
      const folder = folders.value.find(item => item.id === folderId);
      if (folder) visualOrder.push(...folder.items);
    }
    visualOrder.push(key);
  }
  const movingSet = new Set(rawMovingKeys);
  const ordered = visualOrder.filter(key => movingSet.has(key));
  for (const key of rawMovingKeys) {
    if (!ordered.includes(key)) ordered.push(key);
  }
  return ordered;
}

function buildReorderedDock(currentKeys: string[], rawMovingKeys: string[], targetKey: string, side: "before" | "after", hasLeavingFiles: boolean) {
  const movingKeys = orderMovingKeys(currentKeys, rawMovingKeys);
  if (!movingKeys.length || movingKeys.includes(targetKey)) return undefined;
  const movingSet = new Set(movingKeys);
  const emptiedFolderKeys = new Set(
    folders.value
      .filter(folder => folder.items.length > 0 && folder.items.every(file => movingSet.has(file)))
      .map(folder => `folder:${folder.id}`),
  );
  const rest = currentKeys.filter(key => !movingSet.has(key) && !emptiedFolderKeys.has(key));
  const targetIndex = rest.indexOf(targetKey);
  if (targetIndex < 0) return undefined;
  const insertIndex = side === "before" ? targetIndex : targetIndex + 1;
  const next = [...rest.slice(0, insertIndex), ...movingKeys, ...rest.slice(insertIndex)];
  if (!hasLeavingFiles && next.length === currentKeys.length && next.every((key, index) => key === currentKeys[index])) {
    return undefined;
  }
  return next;
}

function buildReorderedFolder(folderId: string, movingFiles: string[], targetFile: string, side: "before" | "after") {
  if (!movingFiles.length || movingFiles.includes(targetFile)) return undefined;
  const folder = folders.value.find(item => item.id === folderId);
  if (!folder) return undefined;
  const currentItems = folder.items;
  const orderedMoving = currentItems.filter(file => movingFiles.includes(file));
  if (!orderedMoving.length) return undefined;
  const rest = currentItems.filter(file => !movingFiles.includes(file));
  const targetIndex = rest.indexOf(targetFile);
  if (targetIndex < 0) return undefined;
  const insertIndex = side === "before" ? targetIndex : targetIndex + 1;
  const next = [...rest.slice(0, insertIndex), ...orderedMoving, ...rest.slice(insertIndex)];
  if (next.length === currentItems.length && next.every((file, index) => file === currentItems[index])) {
    return undefined;
  }
  return next;
}

function nearestCard(cards: NodeListOf<HTMLElement>, x: number) {
  let best: { card: HTMLElement; rect: DOMRect; distance: number } | undefined;
  for (const card of cards) {
    const rect = card.getBoundingClientRect();
    const distance = x < rect.left ? rect.left - x : x > rect.right ? x - rect.right : 0;
    if (!best || distance < best.distance) best = { card, rect, distance };
  }
  return best;
}

function makeDockReorderTarget(targetKey: string, side: "before" | "after", nextOrder: string[], leavingFiles: string[]): DropTarget {
  return {
    key: `${side}:${targetKey}`,
    apply: async ({ folder }) => {
      if (leavingFiles.length) await moveToFolder(leavingFiles, null);
      await saveDockOrder({ dockOrder: nextOrder });
      return folder;
    },
  };
}

// 按指针下的卡牌判断能放到哪里：两侧与牌间空隙调整排列顺序，中间合成或加入分组。
function hitTest(x: number, y: number, drag: CardDrag, scrollerEl: HTMLElement | undefined, getOrderKeys: () => string[]): DropTarget | undefined {
  const element = document.elementFromPoint(x, y);
  if (!drag.folderCard && element?.closest("[data-member-drop]")) {
    return drag.files.some(canPickMember) ? addMembers : undefined;
  }
  const allIn = (folder: string) => drag.files.length > 0 && drag.files.every(file => folderOf(file)?.id === folder);

  // 拖动整叠分组：只在顶层卡牌栏内调整排列顺序。
  if (drag.folderCard) {
    if (!element?.closest(".botDock") || !scrollerEl) return undefined;
    const hit = nearestCard(scrollerEl.querySelectorAll<HTMLElement>(":scope > .dockTrack > .dockItem > [data-drop]"), x);
    if (!hit) return undefined;
    const targetKey = hit.card.dataset.folderCard ? `folder:${hit.card.dataset.folderCard}` : hit.card.dataset.file;
    if (!targetKey) return undefined;
    const side = x < hit.rect.left + hit.rect.width / 2 ? "before" : "after";
    const nextOrder = buildReorderedDock(getOrderKeys(), [`folder:${drag.folderCard}`], targetKey, side, false);
    return nextOrder ? makeDockReorderTarget(targetKey, side, nextOrder, []) : undefined;
  }

  // 在同一展开分组内部拖动成员：在成员之间调整顺序。可同时展开多个分组，只认成员自己所在的那一组；收起中的成员不参与命中。
  if (drag.folder && allIn(drag.folder) && element?.closest(`.folderGroup[data-folder-group="${CSS.escape(drag.folder)}"]`) && scrollerEl) {
    const hit = nearestCard(scrollerEl.querySelectorAll<HTMLElement>(`.folderMembers > li:not(.spread-leave-active) > [data-folder="${CSS.escape(drag.folder)}"]`), x);
    const targetFile = hit?.card.dataset.file;
    if (hit && targetFile) {
      const side = x < hit.rect.left + hit.rect.width / 2 ? "before" : "after";
      const nextItems = buildReorderedFolder(drag.folder, drag.files, targetFile, side);
      if (nextItems) {
        return {
          key: `${side}:member:${targetFile}`,
          apply: async () => {
            await saveDockOrder({ folderId: drag.folder, folderItems: nextItems });
            return drag.folder;
          },
        };
      }
    }
    return undefined;
  }

  const card = element?.closest<HTMLElement>("[data-drop]");
  const leavingFiles = drag.files.filter(file => Boolean(folderOf(file)));
  if (card) {
    const { file, folder, folderCard } = card.dataset;
    if (folder) {
      if (!file || drag.files.includes(file) || allIn(folder)) return undefined;
      return joinFolder(`bot:${file}`, folder);
    }
    const targetKey = folderCard ? `folder:${folderCard}` : file;
    const rect = card.getBoundingClientRect();
    if (targetKey && (x < rect.left + rect.width * reorderEdgeRatio || x > rect.right - rect.width * reorderEdgeRatio)) {
      const side = x < rect.left + rect.width / 2 ? "before" : "after";
      const nextOrder = buildReorderedDock(getOrderKeys(), drag.files, targetKey, side, leavingFiles.length > 0);
      return nextOrder ? makeDockReorderTarget(targetKey, side, nextOrder, leavingFiles) : undefined;
    }
    if (folderCard) return allIn(folderCard) ? undefined : joinFolder(`folder:${folderCard}`, folderCard);
    if (!file || drag.files.includes(file)) return undefined;
    return {
      key: `bot:${file}`,
      apply: async ({ files }) => (await createFolder(nextFolderName(), [file, ...files])).id,
    };
  }

  if (element?.closest(".botDock") && !element.closest(".folderGroup") && scrollerEl) {
    const track = scrollerEl.querySelector<HTMLElement>(":scope > .dockTrack");
    const trackRect = track?.getBoundingClientRect();
    if (trackRect && x >= trackRect.left - 24 && x <= trackRect.right + 24 && y >= trackRect.top - 16 && y <= trackRect.bottom + 16) {
      const hit = nearestCard(scrollerEl.querySelectorAll<HTMLElement>(":scope > .dockTrack > .dockItem > [data-drop]"), x);
      const targetKey = hit?.card.dataset.folderCard ? `folder:${hit.card.dataset.folderCard}` : hit?.card.dataset.file;
      if (hit && targetKey) {
        const side = x < hit.rect.left + hit.rect.width / 2 ? "before" : "after";
        const nextOrder = buildReorderedDock(getOrderKeys(), drag.files, targetKey, side, leavingFiles.length > 0);
        if (nextOrder) return makeDockReorderTarget(targetKey, side, nextOrder, leavingFiles);
      }
    }
    if (leavingFiles.length) {
      return { key: "out", apply: async ({ folder }) => { await moveToFolder(leavingFiles, null); return folder; } };
    }
  }
  return undefined;
}

// 群聊只收单个 Coda，满员后其余的不再加入。
const addMembers: DropTarget = {
  key: "members",
  apply: async ({ files }) => {
    for (const file of files) if (canPickMember(file)) pickedMembers.value = [...pickedMembers.value, file];
    return undefined;
  },
};

function joinFolder(key: string, folder: string): DropTarget {
  return { key, apply: async ({ files }) => { await moveToFolder(files, folder); return folder; } };
}

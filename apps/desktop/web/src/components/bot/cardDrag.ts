import { onBeforeUnmount, ref, type Ref } from "vue";
import { canPickMember, createFolder, folderOf, moveToFolder, nextFolderName, pickedMembers, selectedCards } from "./botState";

// 鼠标与触控笔拖动卡牌：拖到另一张牌上合成新分组，拖到分组或分组成员上加入它，从展开的分组拖到外面即移出；
// 新建页打开时，把单个 Coda 拖到上方即加为群聊成员。拖动一张已选中的牌时，所有选中的牌一起移动。
// ACT: 触屏不做拖动（会与卡牌栏横向滑动冲突），改用长按菜单里的「移到分组」；以后需要时可加长按后拖动。
export type CardDrag = { files: string[]; folder?: string };
// apply 返回操作后要展开的分组，不涉及分组时返回 undefined。
type DropTarget = { key: string; apply(drag: CardDrag): Promise<string | undefined> };
type Press = CardDrag & { pointerId: number; x: number; y: number; card: HTMLElement; ghost?: HTMLElement; offsetX: number; offsetY: number };

const startDistance = 6;
const edge = 56;

// 卡牌栏只有一个，拖动状态全局一份：新建页据此提示可以把牌拖进来。
export const draggingFiles = ref<string[]>([]);
export const dropKey = ref<string>();

export function useCardDrag({ scroller, onDrop }: { scroller: Ref<HTMLElement | undefined>; onDrop(drag: CardDrag, target: DropTarget): Promise<void> }) {
  let current: Press | undefined;
  let target: DropTarget | undefined;
  let dragged = false;

  function press(event: PointerEvent, file: string, folder?: string) {
    if (event.button !== 0 || event.ctrlKey || event.pointerType === "touch" || current) return;
    const files = selectedCards.value.includes(file) ? selectedCards.value : [file];
    current = { files, folder, pointerId: event.pointerId, x: event.clientX, y: event.clientY, card: event.currentTarget as HTMLElement, offsetX: 0, offsetY: 0 };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", release);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", escape, true);
  }

  function lift(state: Press) {
    const rect = state.card.getBoundingClientRect();
    const ghost = state.card.cloneNode(true) as HTMLElement;
    ghost.classList.remove("active", "dropTarget", "dragging", "selected");
    ghost.removeAttribute("data-drop");
    ghost.setAttribute("aria-hidden", "true");
    if (state.files.length > 1) ghost.dataset.count = String(state.files.length);
    Object.assign(ghost.style, {
      position: "fixed", left: "0", top: "0", margin: "0", zIndex: "3000", pointerEvents: "none", transition: "none",
      width: `${rect.width}px`, height: `${rect.height}px`, filter: "drop-shadow(0 16px 24px rgba(0, 0, 0, 0.18))",
    });
    state.offsetX = state.x - rect.left;
    state.offsetY = state.y - rect.top;
    state.ghost = ghost;
    document.body.append(ghost);
    draggingFiles.value = state.files;
  }

  function move(event: PointerEvent) {
    const state = current;
    if (!state || event.pointerId !== state.pointerId) return;
    if (!state.ghost) {
      if (Math.hypot(event.clientX - state.x, event.clientY - state.y) < startDistance) return;
      lift(state);
    }
    state.ghost!.style.transform = `translate(${event.clientX - state.offsetX}px, ${event.clientY - state.offsetY}px) rotate(-4deg) scale(1.06)`;
    target = hitTest(event.clientX, event.clientY, state);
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
      ghost.animate([{ opacity: 1, transform }, { opacity: 0, transform: `${transform} scale(${dropped ? 0.5 : 0.9})` }], { duration: 200, easing: "cubic-bezier(0.2, 0, 0, 1)", fill: "forwards" })
        .finished.finally(() => ghost.remove());
    }
    current = undefined;
    target = undefined;
    draggingFiles.value = [];
    dropKey.value = undefined;
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", release);
    window.removeEventListener("pointercancel", cancel);
    window.removeEventListener("keydown", escape, true);
  }

  onBeforeUnmount(() => finish(false));
  return { press, draggingFiles, dropKey, wasDragging: () => dragged };
}

// 按指针下的卡牌判断能放到哪里：被拖动的牌身上、全都已在其中的分组都不算。
function hitTest(x: number, y: number, drag: CardDrag): DropTarget | undefined {
  const element = document.elementFromPoint(x, y);
  const card = element?.closest<HTMLElement>("[data-drop]");
  const allIn = (folder: string) => drag.files.every(file => folderOf(file)?.id === folder);
  if (card) {
    const { file, folder, folderCard } = card.dataset;
    if (folderCard) return allIn(folderCard) ? undefined : joinFolder(`folder:${folderCard}`, folderCard);
    if (!file || drag.files.includes(file)) return undefined;
    if (folder) return allIn(folder) ? undefined : joinFolder(`bot:${file}`, folder);
    return {
      key: `bot:${file}`,
      apply: async ({ files }) => (await createFolder(nextFolderName(), [file, ...files])).id,
    };
  }
  if (element?.closest("[data-member-drop]")) return drag.files.some(canPickMember) ? addMembers : undefined;
  if (drag.files.some(folderOf) && element?.closest(".botDock") && !element.closest(".folderGroup")) {
    return { key: "out", apply: async ({ files, folder }) => { await moveToFolder(files, null); return folder; } };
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

import { Teleport, Transition, defineComponent, h, ref, watch, type Component, type PropType } from "vue";
import { UI } from "vue-stream-markdown";
import { acquireOverlayZIndex } from "@/lib/floating";
import { darkTheme } from "@/stores/settings";

const openLayers = new Map<symbol, number>();
const overlaySelector = ".modalDialogOverlay, .markdownModalOverlay, .imageLightbox, .el-overlay, .el-drawer";

function useOverlayEscape(
  getOpen: () => boolean,
  onClose: () => void,
) {
  const key = Symbol();
  const zIndex = ref(0);
  watch(getOpen, (open, _previous, onCleanup) => {
    if (!open) return;
    // Alert 的遮罩使用 zIndex - 1，两个层级一起分配，确保遮罩也高于父窗口。
    const backdropLayer = acquireOverlayZIndex();
    const contentLayer = acquireOverlayZIndex();
    zIndex.value = contentLayer.zIndex;
    openLayers.set(key, zIndex.value);
    let closeOnKeyup = false;
    const handleEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.isComposing || zIndex.value !== Math.max(...openLayers.values())) return;
      if (event.type === "keydown") {
        closeOnKeyup = !Array.from(document.querySelectorAll<HTMLElement>(overlaySelector))
          .some(element => element.getClientRects().length && Number(getComputedStyle(element).zIndex) > zIndex.value);
        if (!closeOnKeyup) return;
      }
      // 原组件在 keyup 关闭，自有弹窗与 Element Plus 在 keydown 关闭；同一次 Esc 只交给最上层。
      event.stopImmediatePropagation();
      if (event.type !== "keyup" || !closeOnKeyup) return;
      onClose();
    };
    window.addEventListener("keydown", handleEscape, true);
    window.addEventListener("keyup", handleEscape, true);
    onCleanup(() => {
      backdropLayer.release();
      contentLayer.release();
      openLayers.delete(key);
      window.removeEventListener("keydown", handleEscape, true);
      window.removeEventListener("keyup", handleEscape, true);
    });
  }, { immediate: true });
  return zIndex;
}

function withAlertLayer(component: Component) {
  return defineComponent({
    inheritAttrs: false,
    props: { open: Boolean, close: Function as PropType<() => void> },
    emits: ["update:open", "cancel"],
    setup(props, { attrs, emit, slots }) {
      const zIndex = useOverlayEscape(() => props.open, () => {
        if (props.close) props.close();
        else {
          emit("cancel");
          emit("update:open", false);
        }
      });
      return () => h(component, {
        ...attrs,
        open: props.open,
        close: props.close,
        zIndex: zIndex.value,
        "onUpdate:open": (value: boolean) => emit("update:open", value),
        onCancel: () => emit("cancel"),
      }, slots);
    },
  });
}

// Markdown 表格/图表展开使用居中弹窗（§11.3），不再强行全屏最大化覆盖整个应用窗口。
const markdownPopupModal = defineComponent({
  inheritAttrs: false,
  props: {
    open: Boolean,
    close: Function as PropType<() => void>,
    title: String,
    titleId: String,
    ariaLabel: String,
    modalStyle: { type: Object as PropType<Record<string, unknown>>, default: undefined },
    headerStyle: { type: Object as PropType<Record<string, unknown>>, default: undefined },
  },
  emits: ["update:open"],
  setup(props, { attrs, emit, slots }) {
    const closeModal = () => {
      if (props.close) props.close();
      else emit("update:open", false);
    };
    const zIndex = useOverlayEscape(() => props.open, closeModal);
    return () => h(Teleport, { to: "body" }, [
      h(Transition, { name: "markdownModalFade", appear: true }, {
        default: () => (props.open
          ? h("div", {
              class: ["markdownModalOverlay", "stream-markdown", darkTheme.value ? "dark" : "light"],
              style: { zIndex: zIndex.value },
              onClick: (event: MouseEvent) => {
                if (event.target === event.currentTarget) closeModal();
              },
            }, [
              h("div", {
                ...attrs,
                class: ["markdownModalPanel", attrs.class],
                "data-stream-markdown": "modal",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": props.ariaLabel || (props.titleId ? undefined : props.title) || "内容展开预览",
                "aria-labelledby": props.titleId,
                style: props.modalStyle,
              }, [
                h("header", {
                  class: "markdownModalHeader",
                  "data-stream-markdown": "modal-header",
                }, [
                  h("div", { id: props.titleId, class: "markdownModalTitle" }, slots.title ? slots.title() : (props.title || "表格预览")),
                  slots["header-center"] ? h("div", { class: "markdownModalCenter" }, slots["header-center"]()) : null,
                  h("div", { class: "markdownModalActions" }, slots.actions ? slots.actions() : []),
                ]),
                h("main", {
                  class: "markdownModalBody",
                  "data-stream-markdown": "modal-body",
                }, slots.default ? slots.default() : []),
              ]),
            ])
          : null),
      }),
    ]);
  },
});

export default { Alert: withAlertLayer(UI.Alert), Modal: markdownPopupModal };

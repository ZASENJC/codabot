<template>
  <div
    ref="canvasRef"
    class="slideCanvasRoot"
    :style="slideRootStyle"
    tabindex="0"
    @pointerdown="onBackgroundPointerDown"
    @keydown="onCanvasKeydown"
  >
    <div
      v-for="el in slide.elements"
      :key="elementKeyId(el.key)"
      class="slideElementFrame"
      :class="{
        selected: selectedIdSet.has(elementKeyId(el.key)),
        editing: editingShapeId === elementKeyId(el.key),
        protectedObj: el.kind === 'smartArt' || el.kind === 'preservedObject',
        readOnly: readOnly,
      }"
      :style="elementFrameStyle(el)"
      @pointerdown.stop="onElementPointerDown($event, el)"
      @dblclick.stop="onElementDblClick(el)"
    >
      <slideElementView
        :element="el"
        :scale="scale"
        :assetUrls="assetUrls"
        :uidPrefix="`${canvasUid}_s${slide.slideId}_`"
        :isSelected="selectedIdSet.has(elementKeyId(el.key))"
        :isEditingThis="editingShapeId === elementKeyId(el.key)"
        :activeTableCell="activeTableCellFor(el)"
        :editingTableCell="editingTableCellFor(el)"
        :editingCellDraft="editingCellDraft"
        @selectTableCell="(r, c) => onSelectTableCell(el, r, c)"
        @editTableCell="(r, c) => onStartEditTableCell(el, r, c)"
        @updateCellDraft="v => (editingCellDraft = v)"
        @commitCellEdit="commitTableCellEdit"
        @cancelCellEdit="cancelTableCellEdit"
      />

      <!-- 形状就地富文本编辑输入框（带 IME 组合态守卫） -->
      <textarea
        v-if="el.kind === 'shape' && editingShapeId === elementKeyId(el.key)"
        ref="shapeTextInputRef"
        v-model="editingShapeDraft"
        class="inlineShapeTextarea"
        :style="inlineTextEditStyle(el)"
        aria-label="编辑幻灯片文本"
        @pointerdown.stop
        @keydown="onShapeTextKeydown"
        @blur="commitShapeTextEdit"
      />

      <!-- 单选可编辑元素的 8 向缩放手柄 + 旋转手柄 -->
      <template v-if="showHandlesFor(el)">
        <div
          v-for="dir in resizeDirections"
          :key="dir"
          class="resizeHandle"
          :data-dir="dir"
          @pointerdown.stop="startResize($event, el, dir)"
        />
        <div class="rotateStem" aria-hidden="true" />
        <div
          class="rotateHandle"
          title="拖拽旋转"
          @pointerdown.stop="startRotate($event, el)"
        />
        <span v-if="rotatingAngle !== null" class="angleBadge">{{ Math.round(rotatingAngle) }}°</span>
      </template>
    </div>

    <!-- 多选框选矩形 -->
    <div v-if="marqueeBox" class="marqueeRect" :style="marqueeStyle" aria-hidden="true" />

    <!-- 智能吸附对齐辅助线 -->
    <div
      v-for="(g, gi) in snapGuides"
      :key="gi"
      class="snapGuide"
      :class="g.axis"
      :style="g.axis === 'x' ? { left: `${g.posPx}px` } : { top: `${g.posPx}px` }"
      aria-hidden="true"
    />
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, reactive, ref, useId, watch } from "vue";
import { createImeGuard } from "../core/imeGuard";
import type {
  PptElementKey,
  PptSlideElement,
  PptSlideIr,
  PptTransformEmu,
} from "../types";
import {
  backgroundToCss,
  buildUpdatedTextBody,
  elementKeyId,
  emuPerPt,
  isLightHexColor,
  sanitizeHexColor,
  textBodyPlainText,
} from "./presetCatalog";
import slideElementView from "./slideElementView.vue";

type ResizeDir = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";

const resizeDirections: ResizeDir[] = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];
const snapThresholdPx = 6;
const minSizePx = 18;

const props = withDefaults(
  defineProps<{
    slide: PptSlideIr;
    slideWidthEmu: number;
    slideHeightEmu: number;
    zoom: number;
    assetUrls: Record<string, string>;
    selectedKeys: PptElementKey[];
    activeTableCell: { key: PptElementKey; row: number; col: number } | null;
    readOnly?: boolean;
  }>(),
  {
    readOnly: false,
  },
);

const emit = defineEmits<{
  "update:selectedKeys": [keys: PptElementKey[]];
  "update:activeTableCell": [cell: { key: PptElementKey; row: number; col: number } | null];
  transformElements: [items: Array<{ key: PptElementKey; transform: PptTransformEmu }>];
  updateText: [payload: { key: PptElementKey; textBody: ReturnType<typeof buildUpdatedTextBody> }];
  updateTableCell: [
    payload: {
      key: PptElementKey;
      row: number;
      col: number;
      textBody: ReturnType<typeof buildUpdatedTextBody>;
    },
  ];
  requestDeleteSelected: [];
  pendingDraftChange: [hasDraft: boolean];
}>();

const canvasUid = useId().replace(/[^a-zA-Z0-9_-]/g, "");
const canvasRef = ref<HTMLElement | null>(null);
const shapeTextInputRef = ref<HTMLTextAreaElement | HTMLTextAreaElement[] | null>(null);

const baseWidthPx = 880;
const canvasWidthPx = computed(() => Math.round(baseWidthPx * props.zoom));
const scale = computed(() => canvasWidthPx.value / Math.max(1, props.slideWidthEmu));
const canvasHeightPx = computed(() => Math.round(props.slideHeightEmu * scale.value));

const selectedIdSet = computed(() => new Set(props.selectedKeys.map(elementKeyId)));

const slideRootStyle = computed(() => ({
  width: `${canvasWidthPx.value}px`,
  height: `${canvasHeightPx.value}px`,
  ...backgroundToCss(props.slide.background, props.assetUrls),
}));

// 拖拽 / 缩放 / 旋转期间的临时变换覆盖（松手后一次性提交 ppt.transform）
const draftTransforms = reactive<Record<string, PptTransformEmu>>({});
const snapGuides = ref<Array<{ axis: "x" | "y"; posPx: number }>>([]);
const marqueeBox = ref<{ x0: number; y0: number; x1: number; y1: number } | null>(null);
const rotatingAngle = ref<number | null>(null);

// 就地文本编辑态
const editingShapeId = ref<string | null>(null);
const editingShapeKey = ref<PptElementKey | null>(null);
const editingShapeDraft = ref("");
const shapeIme = createImeGuard();
let detachShapeIme: (() => void) | undefined;

// 表格单元格就地编辑态
const editingCellTarget = ref<{ key: PptElementKey; row: number; col: number } | null>(null);
const editingCellDraft = ref("");

let activeDragCleanup: (() => void) | null = null;

const marqueeStyle = computed(() => {
  const m = marqueeBox.value;
  if (!m) return {};
  const left = Math.min(m.x0, m.x1);
  const top = Math.min(m.y0, m.y1);
  const width = Math.abs(m.x1 - m.x0);
  const height = Math.abs(m.y1 - m.y0);
  return {
    left: `${left}px`,
    top: `${top}px`,
    width: `${width}px`,
    height: `${height}px`,
  };
});

function isElementEditableTransform(el: PptSlideElement): boolean {
  return el.kind !== "smartArt" && el.kind !== "preservedObject";
}

function showHandlesFor(el: PptSlideElement): boolean {
  if (props.readOnly) return false;
  if (props.selectedKeys.length !== 1) return false;
  if (!isElementEditableTransform(el)) return false;
  const id = elementKeyId(el.key);
  return selectedIdSet.value.has(id) && editingShapeId.value !== id;
}

function effectiveTransform(el: PptSlideElement): PptTransformEmu {
  return draftTransforms[elementKeyId(el.key)] ?? el.transform;
}

function elementFrameStyle(el: PptSlideElement): Record<string, string> {
  const t = effectiveTransform(el);
  const left = t.x * scale.value;
  const top = t.y * scale.value;
  const width = Math.max(4, t.cx * scale.value);
  const height = Math.max(4, t.cy * scale.value);
  // 外层容器仅应用旋转，flipH/flipV 交给 slideElementView 视觉层，确保文字与就地编辑器正向可读、旋转手柄始终在上方
  return {
    left: `${left.toFixed(2)}px`,
    top: `${top.toFixed(2)}px`,
    width: `${width.toFixed(2)}px`,
    height: `${height.toFixed(2)}px`,
    transform: t.rotDeg ? `rotate(${t.rotDeg}deg)` : "none",
  };
}

function inlineTextEditStyle(el: PptSlideElement): Record<string, string> {
  if (el.kind !== "shape") return {};
  const tr = el.geometry.textRect ?? { l: 0, t: 0, r: 1, b: 1 };
  const firstPara = el.textBody?.paragraphs[0];
  const firstRun = firstPara?.runs[0];
  const fontPx = Math.max(10, (firstRun?.fontSizePt ?? 16) * emuPerPt * scale.value);
  const textColor = sanitizeHexColor(firstRun?.color, "#14171D");
  const lightInk = isLightHexColor(textColor);
  return {
    left: `${(tr.l * 100).toFixed(2)}%`,
    top: `${(tr.t * 100).toFixed(2)}%`,
    width: `${Math.max(12, (tr.r - tr.l) * 100).toFixed(2)}%`,
    height: `${Math.max(12, (tr.b - tr.t) * 100).toFixed(2)}%`,
    fontSize: `${fontPx.toFixed(1)}px`,
    textAlign: firstPara?.align ?? "left",
    color: textColor,
    backgroundColor: lightInk ? "rgba(18, 22, 30, 0.88)" : "rgba(255, 255, 255, 0.92)",
    fontWeight: firstRun?.bold ? "700" : "400",
    fontStyle: firstRun?.italic ? "italic" : "normal",
  };
}

function activeTableCellFor(el: PptSlideElement): { row: number; col: number } | null {
  if (el.kind !== "table" || !props.activeTableCell) return null;
  if (elementKeyId(props.activeTableCell.key) !== elementKeyId(el.key)) return null;
  return { row: props.activeTableCell.row, col: props.activeTableCell.col };
}

function editingTableCellFor(el: PptSlideElement): { row: number; col: number } | null {
  if (el.kind !== "table" || !editingCellTarget.value) return null;
  if (elementKeyId(editingCellTarget.value.key) !== elementKeyId(el.key)) return null;
  return { row: editingCellTarget.value.row, col: editingCellTarget.value.col };
}

function clearDraftTransforms() {
  for (const k of Object.keys(draftTransforms)) {
    delete draftTransforms[k];
  }
}

function cleanupActiveDrag() {
  activeDragCleanup?.();
  activeDragCleanup = null;
  snapGuides.value = [];
  marqueeBox.value = null;
  rotatingAngle.value = null;
}

function onBackgroundPointerDown(event: PointerEvent) {
  if (event.button !== 0) return;
  cleanupActiveDrag();
  commitShapeTextEdit();
  commitTableCellEdit();
  canvasRef.value?.focus();

  if (props.readOnly) {
    emit("update:selectedKeys", []);
    emit("update:activeTableCell", null);
    return;
  }

  const rootRect = canvasRef.value?.getBoundingClientRect();
  if (!rootRect) return;
  const startX = event.clientX - rootRect.left;
  const startY = event.clientY - rootRect.top;

  emit("update:selectedKeys", []);
  emit("update:activeTableCell", null);

  let moved = false;
  const onMove = (ev: PointerEvent) => {
    const cx = Math.max(0, Math.min(canvasWidthPx.value, ev.clientX - rootRect.left));
    const cy = Math.max(0, Math.min(canvasHeightPx.value, ev.clientY - rootRect.top));
    if (!moved && Math.hypot(cx - startX, cy - startY) < 4) return;
    moved = true;
    marqueeBox.value = { x0: startX, y0: startY, x1: cx, y1: cy };
  };

  const onCancel = () => {
    cleanupActiveDrag();
  };

  const onUp = () => {
    // 先取框选矩形再清理拖拽态，避免 cleanupActiveDrag 清空 marqueeBox 导致框选恒空
    const m = marqueeBox.value;
    cleanupActiveDrag();
    if (!moved || !m) return;
    const minX = Math.min(m.x0, m.x1);
    const maxX = Math.max(m.x0, m.x1);
    const minY = Math.min(m.y0, m.y1);
    const maxY = Math.max(m.y0, m.y1);
    const hits: PptElementKey[] = [];
    for (const el of props.slide.elements) {
      const ex0 = el.transform.x * scale.value;
      const ey0 = el.transform.y * scale.value;
      const ex1 = (el.transform.x + el.transform.cx) * scale.value;
      const ey1 = (el.transform.y + el.transform.cy) * scale.value;
      if (ex1 >= minX && ex0 <= maxX && ey1 >= minY && ey0 <= maxY) {
        hits.push(el.key);
      }
    }
    emit("update:selectedKeys", hits);
  };

  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp, { once: true });
  window.addEventListener("pointercancel", onCancel, { once: true });
  window.addEventListener("blur", onCancel, { once: true });
  activeDragCleanup = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    window.removeEventListener("blur", onCancel);
  };
}

function onElementPointerDown(event: PointerEvent, el: PptSlideElement) {
  if (event.button !== 0) return;
  const id = elementKeyId(el.key);
  if (editingShapeId.value === id) return;
  if (editingCellTarget.value && elementKeyId(editingCellTarget.value.key) === id) return;
  cleanupActiveDrag();
  commitShapeTextEdit();
  if (editingCellTarget.value && elementKeyId(editingCellTarget.value.key) !== id) {
    commitTableCellEdit();
  }
  canvasRef.value?.focus();

  let nextKeys: PptElementKey[];
  if (event.shiftKey) {
    if (selectedIdSet.value.has(id)) {
      nextKeys = props.selectedKeys.filter(k => elementKeyId(k) !== id);
    } else {
      nextKeys = [...props.selectedKeys, el.key];
    }
  } else if (selectedIdSet.value.has(id)) {
    nextKeys = props.selectedKeys;
  } else {
    nextKeys = [el.key];
  }
  emit("update:selectedKeys", nextKeys);
  if (el.kind !== "table") emit("update:activeTableCell", null);

  if (props.readOnly) return;

  // 收集本次可拖拽移动的元素
  const dragKeyIds = new Set(nextKeys.map(elementKeyId));
  const dragItems = props.slide.elements
    .filter(item => dragKeyIds.has(elementKeyId(item.key)) && isElementEditableTransform(item))
    .map(item => ({ key: item.key, id: elementKeyId(item.key), orig: { ...item.transform } }));
  if (dragItems.length === 0) return;

  // 预计算吸附参考线（画布中线与兄弟元素边界/中线）
  const snapXTargets: number[] = [0, canvasWidthPx.value * 0.5, canvasWidthPx.value];
  const snapYTargets: number[] = [0, canvasHeightPx.value * 0.5, canvasHeightPx.value];
  for (const sib of props.slide.elements) {
    if (dragKeyIds.has(elementKeyId(sib.key))) continue;
    const sx = sib.transform.x * scale.value;
    const sw = sib.transform.cx * scale.value;
    const sy = sib.transform.y * scale.value;
    const sh = sib.transform.cy * scale.value;
    snapXTargets.push(sx, sx + sw * 0.5, sx + sw);
    snapYTargets.push(sy, sy + sh * 0.5, sy + sh);
  }

  // 计算整体包围盒原点以便多选也能吸附对齐
  let grpMinX = Infinity;
  let grpMaxX = -Infinity;
  let grpMinY = Infinity;
  let grpMaxY = -Infinity;
  for (const item of dragItems) {
    grpMinX = Math.min(grpMinX, item.orig.x * scale.value);
    grpMaxX = Math.max(grpMaxX, (item.orig.x + item.orig.cx) * scale.value);
    grpMinY = Math.min(grpMinY, item.orig.y * scale.value);
    grpMaxY = Math.max(grpMaxY, (item.orig.y + item.orig.cy) * scale.value);
  }

  const startClientX = event.clientX;
  const startClientY = event.clientY;
  let moved = false;

  const onMove = (ev: PointerEvent) => {
    let dxPx = ev.clientX - startClientX;
    let dyPx = ev.clientY - startClientY;
    if (!moved && Math.hypot(dxPx, dyPx) < 3) return;
    moved = true;

    const guides: Array<{ axis: "x" | "y"; posPx: number }> = [];
    if (!ev.altKey) {
      // X 轴吸附（左、中、右）
      const candX = [grpMinX + dxPx, (grpMinX + grpMaxX) * 0.5 + dxPx, grpMaxX + dxPx];
      let bestDx = snapThresholdPx + 1;
      let matchedX: number | null = null;
      for (const c of candX) {
        for (const t of snapXTargets) {
          const diff = t - c;
          if (Math.abs(diff) < Math.abs(bestDx)) {
            bestDx = diff;
            matchedX = t;
          }
        }
      }
      if (matchedX !== null && Math.abs(bestDx) <= snapThresholdPx) {
        dxPx += bestDx;
        guides.push({ axis: "x", posPx: matchedX });
      }

      // Y 轴吸附（上、中、下）
      const candY = [grpMinY + dyPx, (grpMinY + grpMaxY) * 0.5 + dyPx, grpMaxY + dyPx];
      let bestDy = snapThresholdPx + 1;
      let matchedY: number | null = null;
      for (const c of candY) {
        for (const t of snapYTargets) {
          const diff = t - c;
          if (Math.abs(diff) < Math.abs(bestDy)) {
            bestDy = diff;
            matchedY = t;
          }
        }
      }
      if (matchedY !== null && Math.abs(bestDy) <= snapThresholdPx) {
        dyPx += bestDy;
        guides.push({ axis: "y", posPx: matchedY });
      }
    }
    snapGuides.value = guides;

    const dxEmu = Math.round(dxPx / scale.value);
    const dyEmu = Math.round(dyPx / scale.value);
    for (const item of dragItems) {
      draftTransforms[item.id] = {
        ...item.orig,
        x: item.orig.x + dxEmu,
        y: item.orig.y + dyEmu,
      };
    }
  };

  const onUp = () => {
    cleanupActiveDrag();
    if (!moved) {
      clearDraftTransforms();
      return;
    }
    const updates = dragItems
      .map(item => {
        const tf = draftTransforms[item.id];
        return tf ? { key: item.key, transform: tf } : null;
      })
      .filter((u): u is { key: PptElementKey; transform: PptTransformEmu } => u !== null);
    clearDraftTransforms();
    if (updates.length > 0) emit("transformElements", updates);
  };

  const onCancel = () => {
    cleanupActiveDrag();
    clearDraftTransforms();
  };

  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp, { once: true });
  window.addEventListener("pointercancel", onCancel, { once: true });
  window.addEventListener("blur", onCancel, { once: true });
  activeDragCleanup = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    window.removeEventListener("blur", onCancel);
  };
}

function startResize(event: PointerEvent, el: PptSlideElement, dir: ResizeDir) {
  if (props.readOnly || event.button !== 0) return;
  cleanupActiveDrag();
  const id = elementKeyId(el.key);
  const orig = { ...el.transform };
  const startClientX = event.clientX;
  const startClientY = event.clientY;
  const minEmu = Math.round(minSizePx / scale.value);
  const rad = ((orig.rotDeg || 0) * Math.PI) / 180;
  const cosA = Math.cos(rad);
  const sinA = Math.sin(rad);
  let moved = false;

  const onMove = (ev: PointerEvent) => {
    const screenDxEmu = (ev.clientX - startClientX) / scale.value;
    const screenDyEmu = (ev.clientY - startClientY) / scale.value;
    if (!moved && Math.hypot(ev.clientX - startClientX, ev.clientY - startClientY) < 2) return;
    moved = true;

    // 旋转至元素局部轴（-rotDeg）计算新尺寸与局部中心偏移，再旋回世界坐标系保持对边固定不漂移
    const localDx = screenDxEmu * cosA + screenDyEmu * sinA;
    const localDy = -screenDxEmu * sinA + screenDyEmu * cosA;

    let nextCx = orig.cx;
    let nextCy = orig.cy;
    let deltaCenterLocalX = 0;
    let deltaCenterLocalY = 0;

    if (dir.includes("e")) {
      nextCx = Math.max(minEmu, Math.round(orig.cx + localDx));
      deltaCenterLocalX = (nextCx - orig.cx) * 0.5;
    } else if (dir.includes("w")) {
      nextCx = Math.max(minEmu, Math.round(orig.cx - localDx));
      deltaCenterLocalX = -(nextCx - orig.cx) * 0.5;
    }

    if (dir.includes("s")) {
      nextCy = Math.max(minEmu, Math.round(orig.cy + localDy));
      deltaCenterLocalY = (nextCy - orig.cy) * 0.5;
    } else if (dir.includes("n")) {
      nextCy = Math.max(minEmu, Math.round(orig.cy - localDy));
      deltaCenterLocalY = -(nextCy - orig.cy) * 0.5;
    }

    // 按住 Shift 保持纵横比（四角手柄）
    if (ev.shiftKey && dir.length === 2 && orig.cx > 0 && orig.cy > 0) {
      const ratio = orig.cx / orig.cy;
      nextCy = Math.max(minEmu, Math.round(nextCx / ratio));
      deltaCenterLocalY = dir.includes("n") ? -(nextCy - orig.cy) * 0.5 : (nextCy - orig.cy) * 0.5;
    }

    const origCenterX = orig.x + orig.cx * 0.5;
    const origCenterY = orig.y + orig.cy * 0.5;
    const nextCenterX = origCenterX + deltaCenterLocalX * cosA - deltaCenterLocalY * sinA;
    const nextCenterY = origCenterY + deltaCenterLocalX * sinA + deltaCenterLocalY * cosA;
    const x = Math.round(nextCenterX - nextCx * 0.5);
    const y = Math.round(nextCenterY - nextCy * 0.5);

    draftTransforms[id] = { ...orig, x, y, cx: nextCx, cy: nextCy };
  };

  const onCancel = () => {
    cleanupActiveDrag();
    clearDraftTransforms();
  };

  const onUp = () => {
    const tf = draftTransforms[id];
    cleanupActiveDrag();
    clearDraftTransforms();
    if (moved && tf) {
      emit("transformElements", [{ key: el.key, transform: tf }]);
    }
  };

  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp, { once: true });
  window.addEventListener("pointercancel", onCancel, { once: true });
  window.addEventListener("blur", onCancel, { once: true });
  activeDragCleanup = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    window.removeEventListener("blur", onCancel);
  };
}

function startRotate(event: PointerEvent, el: PptSlideElement) {
  if (props.readOnly || event.button !== 0) return;
  cleanupActiveDrag();
  const rootRect = canvasRef.value?.getBoundingClientRect();
  if (!rootRect) return;
  const id = elementKeyId(el.key);
  const orig = { ...el.transform };
  const centerX = rootRect.left + (orig.x + orig.cx * 0.5) * scale.value;
  const centerY = rootRect.top + (orig.y + orig.cy * 0.5) * scale.value;
  let moved = false;

  const onMove = (ev: PointerEvent) => {
    moved = true;
    let deg = (Math.atan2(ev.clientY - centerY, ev.clientX - centerX) * 180) / Math.PI + 90;
    deg = ((deg % 360) + 360) % 360;
    if (ev.shiftKey) {
      deg = Math.round(deg / 15) * 15;
    } else {
      deg = Math.round(deg * 10) / 10;
    }
    rotatingAngle.value = deg;
    draftTransforms[id] = { ...orig, rotDeg: deg };
  };

  const onCancel = () => {
    cleanupActiveDrag();
    clearDraftTransforms();
  };

  const onUp = () => {
    const tf = draftTransforms[id];
    cleanupActiveDrag();
    clearDraftTransforms();
    if (moved && tf) {
      emit("transformElements", [{ key: el.key, transform: tf }]);
    }
  };

  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp, { once: true });
  window.addEventListener("pointercancel", onCancel, { once: true });
  window.addEventListener("blur", onCancel, { once: true });
  activeDragCleanup = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    window.removeEventListener("blur", onCancel);
  };
}

async function onElementDblClick(el: PptSlideElement) {
  if (props.readOnly) return;
  if (el.kind !== "shape") return;
  const id = elementKeyId(el.key);
  editingShapeId.value = id;
  editingShapeKey.value = el.key;
  editingShapeDraft.value = textBodyPlainText(el.textBody);
  await nextTick();
  detachShapeIme?.();
  const raw = shapeTextInputRef.value;
  const textarea = Array.isArray(raw) ? raw[0] : raw;
  if (textarea) {
    detachShapeIme = shapeIme.attach(textarea);
    textarea.focus();
    textarea.select();
  }
}

function onShapeTextKeydown(event: KeyboardEvent) {
  if (shapeIme.shouldBlockKey(event)) return;
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    cancelShapeTextEdit();
  } else if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
    event.preventDefault();
    event.stopPropagation();
    commitShapeTextEdit();
  }
}

function cancelShapeTextEdit() {
  detachShapeIme?.();
  detachShapeIme = undefined;
  editingShapeId.value = null;
  editingShapeKey.value = null;
}

function commitShapeTextEdit() {
  const key = editingShapeKey.value;
  const id = editingShapeId.value;
  if (!key || !id) return;
  const target = props.slide.elements.find(e => elementKeyId(e.key) === id);
  const draft = editingShapeDraft.value;
  cancelShapeTextEdit();
  if (!target || target.kind !== "shape") return;
  if (draft === textBodyPlainText(target.textBody)) return;
  emit("updateText", {
    key,
    textBody: buildUpdatedTextBody(target.textBody, draft),
  });
}

function onSelectTableCell(el: PptSlideElement, row: number, col: number) {
  if (el.kind !== "table") return;
  emit("update:selectedKeys", [el.key]);
  emit("update:activeTableCell", { key: el.key, row, col });
}

function onStartEditTableCell(el: PptSlideElement, row: number, col: number) {
  if (props.readOnly || el.kind !== "table") return;
  const cell = el.rows[row]?.cells[col];
  if (!cell) return;
  editingCellTarget.value = { key: el.key, row, col };
  editingCellDraft.value = textBodyPlainText(cell.textBody);
}

function cancelTableCellEdit() {
  editingCellTarget.value = null;
  editingCellDraft.value = "";
}

function commitTableCellEdit() {
  const target = editingCellTarget.value;
  if (!target) return;
  const draft = editingCellDraft.value;
  cancelTableCellEdit();
  const el = props.slide.elements.find(e => elementKeyId(e.key) === elementKeyId(target.key));
  if (!el || el.kind !== "table") return;
  const cell = el.rows[target.row]?.cells[target.col];
  if (!cell) return;
  if (draft === textBodyPlainText(cell.textBody)) return;
  emit("updateTableCell", {
    key: target.key,
    row: target.row,
    col: target.col,
    textBody: buildUpdatedTextBody(cell.textBody, draft),
  });
}

function onCanvasKeydown(event: KeyboardEvent) {
  if (props.readOnly) return;
  if (editingShapeId.value || editingCellTarget.value) return;
  const target = event.target as HTMLElement | null;
  if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) return;

  if (event.key === "Escape") {
    emit("update:selectedKeys", []);
    emit("update:activeTableCell", null);
    return;
  }

  if ((event.key === "Delete" || event.key === "Backspace") && props.selectedKeys.length > 0) {
    event.preventDefault();
    emit("requestDeleteSelected");
    return;
  }

  const arrowStepPx = event.shiftKey ? 10 : 2;
  let dxPx = 0;
  let dyPx = 0;
  if (event.key === "ArrowLeft") dxPx = -arrowStepPx;
  else if (event.key === "ArrowRight") dxPx = arrowStepPx;
  else if (event.key === "ArrowUp") dyPx = -arrowStepPx;
  else if (event.key === "ArrowDown") dyPx = arrowStepPx;

  if ((dxPx !== 0 || dyPx !== 0) && props.selectedKeys.length > 0) {
    event.preventDefault();
    const dxEmu = Math.round(dxPx / scale.value);
    const dyEmu = Math.round(dyPx / scale.value);
    const updates: Array<{ key: PptElementKey; transform: PptTransformEmu }> = [];
    for (const el of props.slide.elements) {
      if (selectedIdSet.value.has(elementKeyId(el.key)) && isElementEditableTransform(el)) {
        updates.push({
          key: el.key,
          transform: {
            ...el.transform,
            x: el.transform.x + dxEmu,
            y: el.transform.y + dyEmu,
          },
        });
      }
    }
    if (updates.length > 0) emit("transformElements", updates);
  }
}

watch(
  () => Boolean(editingShapeId.value || editingCellTarget.value),
  hasDraft => emit("pendingDraftChange", hasDraft),
);

watch(
  () => props.slide.slideId,
  () => {
    cancelShapeTextEdit();
    cancelTableCellEdit();
    cleanupActiveDrag();
    clearDraftTransforms();
  },
);

onBeforeUnmount(() => {
  detachShapeIme?.();
  cleanupActiveDrag();
});

defineExpose({
  flushPendingEdits() {
    commitShapeTextEdit();
    commitTableCellEdit();
  },
  cancelPendingEdits() {
    cancelShapeTextEdit();
    cancelTableCellEdit();
  },
});
</script>

<style scoped lang="scss">
.slideCanvasRoot {
  position: relative;
  flex-shrink: 0;
  overflow: hidden;
  border-radius: 4px;
  border: 1px solid var(--uiBorderSubtle);
  box-shadow: var(--uiShadowFloat);
  user-select: none;
  outline: none;

  .slideElementFrame {
    position: absolute;
    box-sizing: border-box;
    cursor: move;

    &.readOnly {
      cursor: default;
    }

    &.protectedObj {
      cursor: pointer;
    }

    &:hover:not(.selected):not(.readOnly) {
      outline: 1px dashed rgba(37, 99, 235, 0.45);
    }

    &.selected {
      outline: 1.5px solid var(--uiBrand);
      z-index: 12;
    }

    &.editing {
      cursor: text;
      outline: 1.5px solid var(--uiBrand);
      z-index: 20;
    }

    .inlineShapeTextarea {
      position: absolute;
      box-sizing: border-box;
      border: none;
      outline: none;
      resize: none;
      padding: 4px 6px;
      background: rgba(255, 255, 255, 0.88);
      border-radius: 3px;
      line-height: 1.28;
      z-index: 25;
      font-family: system-ui, -apple-system, sans-serif;
    }

    .resizeHandle {
      position: absolute;
      width: 8px;
      height: 8px;
      background: #ffffff;
      border: 1.5px solid var(--uiBrand);
      border-radius: 2px;
      z-index: 30;

      &[data-dir="nw"] {
        top: -5px;
        left: -5px;
        cursor: nwse-resize;
      }
      &[data-dir="n"] {
        top: -5px;
        left: calc(50% - 4px);
        cursor: ns-resize;
      }
      &[data-dir="ne"] {
        top: -5px;
        right: -5px;
        cursor: nesw-resize;
      }
      &[data-dir="e"] {
        top: calc(50% - 4px);
        right: -5px;
        cursor: ew-resize;
      }
      &[data-dir="se"] {
        bottom: -5px;
        right: -5px;
        cursor: nwse-resize;
      }
      &[data-dir="s"] {
        bottom: -5px;
        left: calc(50% - 4px);
        cursor: ns-resize;
      }
      &[data-dir="sw"] {
        bottom: -5px;
        left: -5px;
        cursor: nesw-resize;
      }
      &[data-dir="w"] {
        top: calc(50% - 4px);
        left: -5px;
        cursor: ew-resize;
      }
    }

    .rotateStem {
      position: absolute;
      top: -20px;
      left: 50%;
      width: 1px;
      height: 16px;
      background: var(--uiBrand);
      pointer-events: none;
      z-index: 29;
    }

    .rotateHandle {
      position: absolute;
      top: -28px;
      left: calc(50% - 5px);
      width: 10px;
      height: 10px;
      border-radius: 50%;
      background: #ffffff;
      border: 1.5px solid var(--uiBrand);
      cursor: grab;
      z-index: 30;

      &:active {
        cursor: grabbing;
      }
    }

    .angleBadge {
      position: absolute;
      top: -48px;
      left: 50%;
      transform: translateX(-50%);
      padding: 1px 6px;
      border-radius: 4px;
      background: var(--uiInkFill);
      color: var(--uiTextOnInk);
      font-size: 11px;
      font-variant-numeric: tabular-nums;
      pointer-events: none;
      z-index: 35;
    }
  }

  .marqueeRect {
    position: absolute;
    border: 1px solid var(--uiBrand);
    background: var(--uiBrandTint);
    opacity: 0.55;
    pointer-events: none;
    z-index: 40;
  }

  .snapGuide {
    position: absolute;
    pointer-events: none;
    z-index: 45;
    background: var(--uiBrand);

    &.x {
      top: 0;
      bottom: 0;
      width: 1px;
    }

    &.y {
      left: 0;
      right: 0;
      height: 1px;
    }
  }
}
</style>
